//! Headless CLI modes: foreground download/resume (scripting, CI,
//! `diffract download <url>`), list, probe, and pause/delete forwarding
//! to the running GUI (or direct `downloads.json` edits when no GUI runs).

use std::io::Write;
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use crate::engine::{self, CancelFlag, EngineShared};
use crate::model::{DlStatus, DownloadItem, EngineEvent, SourceKind};
use crate::settings::{self, Settings};
use crate::{bridge, platform, util};

fn out() -> Box<dyn Write> {
    platform::attach_parent_console();
    Box::new(std::io::stdout())
}

/// Upsert an item into downloads.json (used by headless modes).
pub fn upsert(item: &DownloadItem) {
    let mut items = settings::load_downloads();
    if let Some(existing) = items.iter_mut().find(|i| i.id == item.id) {
        *existing = item.clone();
    } else {
        items.push(item.clone());
    }
    settings::save_downloads(&items);
}

fn item_from_cli_args(args: &[String], settings: &Settings) -> Option<DownloadItem> {
    let (add, positionals) = crate::parse_add_args(args, 0);
    let requests = crate::build_add_requests(&add, &positionals, settings);
    let req = requests.into_iter().next()?;
    Some(crate::add::item_from_add_request(&req, settings))
}

/// Run one item in the foreground, mirroring events to stdout and to the
/// persisted list. Exit codes: 0 completed, 2 paused (Ctrl+C), 1 failed.
fn run_foreground(item: DownloadItem) -> i32 {
    let settings = settings::load_settings();
    let shared = EngineShared::new(&settings);
    // Persist immediately so a killed (timeout/SIGKILL) foreground run can
    // be resumed later with `diffract resume <id>` from its chunk map.
    upsert(&item);
    let (ev_tx, ev_rx) = mpsc::channel::<EngineEvent>();
    let cancel = CancelFlag::new();
    let cancel_c = cancel.clone();

    let printer_item_id = item.id.clone();
    let mut last_print = Instant::now();
    let mut mirror = item.clone();
    let printer = std::thread::spawn(move || {
        let mut w = out();
        let mut last_downloaded: u64 = 0;
        let mut last_at = Instant::now();
        let mut done = false;
        while let Ok(ev) = ev_rx.recv() {
            match ev {
                EngineEvent::Progress {
                    id,
                    downloaded,
                    uploaded: _,
                    total_size,
                    chunks,
                    hls_done,
                    filename,
                    final_url,
                    supports_range,
                    ..
                } if id == printer_item_id => {
                    mirror.downloaded = downloaded;
                    if total_size > 0 {
                        mirror.total_size = total_size;
                    }
                    mirror.chunks = chunks;
                    mirror.hls_done = hls_done;
                    if !filename.is_empty() {
                        mirror.filename = filename;
                    }
                    if !final_url.is_empty() {
                        mirror.final_url = final_url;
                    }
                    mirror.supports_range = supports_range;
                    let now = Instant::now();
                    if now.duration_since(last_print) >= Duration::from_millis(400) {
                        last_print = now;
                        let dt = now.duration_since(last_at).as_secs_f64().max(0.001);
                        let speed = downloaded.saturating_sub(last_downloaded) as f64 / dt;
                        last_downloaded = downloaded;
                        last_at = now;
                        let pct = if mirror.total_size > 0 {
                            (downloaded as f64 / mirror.total_size as f64 * 100.0) as u32
                        } else {
                            0
                        };
                        let _ = writeln!(
                            w,
                            "[{}] {}%  {} / {}  {}",
                            mirror.filename,
                            pct,
                            util::format_bytes(downloaded),
                            if mirror.total_size > 0 {
                                util::format_bytes(mirror.total_size)
                            } else {
                                "?".to_string()
                            },
                            util::format_speed(speed)
                        );
                        let _ = w.flush();
                        // Persist chunk state so the run is resumable even
                        // if this process is killed mid-download.
                        upsert(&mirror);
                    }
                }
                EngineEvent::Log { id, line } if id == printer_item_id => {
                    mirror.push_log(line.clone());
                    let _ = writeln!(w, "  {line}");
                    let _ = w.flush();
                }
                EngineEvent::Finished { id } if id == printer_item_id => {
                    mirror.status = DlStatus::Completed;
                    mirror.completed_at = Some(util::now_unix());
                    mirror.downloaded = mirror.total_size;
                    done = true;
                }
                EngineEvent::Failed { id, error } if id == printer_item_id => {
                    mirror.status = DlStatus::Failed;
                    mirror.error = error.clone();
                    let _ = writeln!(w, "FAILED: {error}");
                    let _ = w.flush();
                    done = true;
                }
                EngineEvent::StatusChanged { id, status, error } if id == printer_item_id => {
                    mirror.status = status;
                    if !error.is_empty() {
                        mirror.error = error;
                    }
                }
                _ => {}
            }
            if done && ev_rx.try_recv().is_err() {
                // keep draining briefly; sender drops when dispatch returns
            }
        }
        mirror
    });

    let rt = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .worker_threads(2)
        .build()
    {
        Ok(r) => r,
        Err(e) => {
            eprintln!("runtime failed: {e}");
            return 1;
        }
    };
    let outcome = rt.block_on(async {
        let cancel_bg = cancel_c.clone();
        tokio::spawn(async move {
            let _ = tokio::signal::ctrl_c().await;
            cancel_bg.cancel();
        });
        let mut item_snapshot = item.clone();
        item_snapshot.status = DlStatus::Downloading;
        engine::run_dispatch(item_snapshot, cancel.clone(), ev_tx, shared).await
    });
    let mirrored = printer.join().unwrap_or_else(|_| item.clone());
    let mut item = mirrored;
    item.status = match outcome {
        engine::RunOutcome::Completed => DlStatus::Completed,
        engine::RunOutcome::Paused => DlStatus::Paused,
        engine::RunOutcome::Failed => DlStatus::Failed,
    };
    if item.status == DlStatus::Completed {
        item.completed_at = Some(util::now_unix());
    }
    item.resumed_count = item.resumed_count.saturating_add(1);
    upsert(&item);
    match outcome {
        engine::RunOutcome::Completed => 0,
        engine::RunOutcome::Paused => 2,
        engine::RunOutcome::Failed => 1,
    }
}

pub fn headless_download(args: &[String]) -> i32 {
    let settings = settings::load_settings();
    let Some(mut item) = item_from_cli_args(args, &settings) else {
        let mut w = out();
        let _ = writeln!(
            w,
            "usage: diffract download <url> [--folder DIR] [--out NAME] [--connections N] [--speed-limit RATE]"
        );
        return 1;
    };
    item.status = DlStatus::Queued;
    run_foreground(item)
}

pub fn headless_resume(args: &[String]) -> i32 {
    let target = args.first().cloned().unwrap_or_else(|| "all".to_string());
    let port = crate::bridge_port();
    // If the GUI is running it owns downloads; forward there.
    if bridge::ping(port) {
        let action = if target == "all" {
            "resume_all"
        } else {
            "resume"
        };
        let id = if target == "all" { "" } else { &target };
        if bridge::forward_command(port, action, id) {
            let mut w = out();
            let _ = writeln!(w, "Resume forwarded to the running Diffract window.");
            return 0;
        }
    }
    let items = settings::load_downloads();
    let mut selected: Vec<DownloadItem> = Vec::new();
    for it in items {
        if target == "all" {
            if !it.status.is_done() && it.status != DlStatus::Failed {
                selected.push(it);
            }
        } else if it.id == target || it.id.starts_with(&target) {
            selected.push(it);
        }
    }
    if selected.is_empty() {
        let mut w = out();
        let _ = writeln!(w, "No matching download (try `diffract list`).");
        return 1;
    }
    let mut worst = 0;
    for mut it in selected {
        it.status = DlStatus::Queued;
        let code = run_foreground(it);
        if code != 0 {
            worst = code;
        }
    }
    worst
}

pub fn forward_or_edit(args: &[String], action: &str) -> i32 {
    let target = args.first().cloned().unwrap_or_else(|| "all".to_string());
    let port = crate::bridge_port();
    if bridge::ping(port) {
        let gui_action = match (action, target.as_str()) {
            ("pause", "all") => "pause_all".to_string(),
            ("resume", "all") => "resume_all".to_string(),
            _ => action.to_string(),
        };
        let id = if target == "all" { "" } else { &target };
        if bridge::forward_command(port, &gui_action, id) {
            let mut w = out();
            let _ = writeln!(w, "Forwarded to the running Diffract window.");
            return 0;
        }
    }
    // No GUI: edit downloads.json directly.
    let mut items = settings::load_downloads();
    let mut changed = false;
    for it in items.iter_mut() {
        let matches = target == "all" || it.id == target || it.id.starts_with(&target);
        if !matches {
            continue;
        }
        match action {
            "pause" => {
                if it.status.is_active() || it.status == DlStatus::Queued {
                    it.status = DlStatus::Paused;
                    changed = true;
                }
            }
            "resume" => {
                if it.status == DlStatus::Paused || it.status == DlStatus::Failed {
                    it.status = DlStatus::Queued;
                    changed = true;
                }
            }
            "delete" => {
                changed = true;
            }
            _ => {}
        }
    }
    if action == "delete" {
        items.retain(|it| !(target == "all" || it.id == target || it.id.starts_with(&target)));
    }
    if changed {
        settings::save_downloads(&items);
    }
    let mut w = out();
    let _ = writeln!(w, "Done.");
    0
}

pub fn cli_list(args: &[String]) -> i32 {
    let json = args.iter().any(|a| a == "--json" || a == "-j");
    let port = crate::bridge_port();
    let mut w = out();
    if bridge::ping(port) {
        if let Some(text) = bridge::fetch_downloads_json(port) {
            if json {
                let _ = writeln!(w, "{text}");
            } else {
                // Pretty-print the bridge summary array.
                match serde_json::from_str::<serde_json::Value>(&text) {
                    Ok(serde_json::Value::Array(arr)) => {
                        for d in &arr {
                            let _ = writeln!(
                                w,
                                "{}  {:<11} {:>5.1}%  {}",
                                d.get("id").and_then(|v| v.as_str()).unwrap_or(""),
                                d.get("status").and_then(|v| v.as_str()).unwrap_or(""),
                                d.get("progress").and_then(|v| v.as_f64()).unwrap_or(0.0) * 100.0,
                                d.get("name").and_then(|v| v.as_str()).unwrap_or("")
                            );
                        }
                    }
                    _ => {
                        let _ = writeln!(w, "{text}");
                    }
                }
            }
            if let Some(speed) = bridge::fetch_speed_json(port) {
                let _ = writeln!(w, "speed: {speed}");
            }
            return 0;
        }
    }
    let items = settings::load_downloads();
    if json {
        let _ = writeln!(
            w,
            "{}",
            serde_json::to_string_pretty(&items).unwrap_or_default()
        );
        return 0;
    }
    if items.is_empty() {
        let _ = writeln!(w, "No downloads yet.");
        return 0;
    }
    for it in &items {
        let pct = it.progress() * 100.0;
        let _ = writeln!(
            w,
            "{}  {:<11} {:>5.1}%  {} / {}  {}",
            &it.id[..it.id.len().min(8)],
            it.status.label(),
            pct,
            util::format_bytes(it.downloaded),
            if it.total_size > 0 {
                util::format_bytes(it.total_size)
            } else {
                "?".to_string()
            },
            it.filename
        );
    }
    0
}

pub fn cli_probe(args: &[String]) -> i32 {
    let json = args.iter().any(|a| a == "--json");
    let url = args
        .iter()
        .find(|a| !a.starts_with('-'))
        .cloned()
        .unwrap_or_default();
    let mut w = out();
    if url.is_empty() {
        let _ = writeln!(w, "usage: diffract probe <url> [--json]");
        return 1;
    }
    if url.to_ascii_lowercase().starts_with("ftp://") {
        // Minimal FTP probe via SIZE in a blocking task.
        let rt = tokio::runtime::Runtime::new().unwrap();
        let settings = settings::load_settings();
        let item = DownloadItem::new(
            url.clone(),
            PathBuf::from(&settings.default_folder),
            SourceKind::Ftp,
        );
        let _ = item;
        let _ = rt;
        let _ = writeln!(
            w,
            "FTP probe: use the GUI Add dialog (FTP SIZE is fetched when the download starts)."
        );
        return 0;
    }
    if crate::engine::parse::looks_like_magnet(&url) {
        match crate::engine::torrent::parse_magnet(&url) {
            Ok((hash, trackers, name)) => {
                if json {
                    let _ = writeln!(
                        w,
                        "{}",
                        serde_json::json!({"info_hash": hash, "trackers": trackers, "name": name})
                            .to_string()
                    );
                } else {
                    let _ = writeln!(w, "info_hash: {hash}");
                    let _ = writeln!(w, "trackers:  {}", trackers.join(", "));
                    let _ = writeln!(w, "name:      {}", name.unwrap_or_default());
                }
                return 0;
            }
            Err(e) => {
                let _ = writeln!(w, "Invalid magnet link: {e}");
                return 1;
            }
        }
    }
    let settings = settings::load_settings();
    let rt = match tokio::runtime::Runtime::new() {
        Ok(r) => r,
        Err(e) => {
            let _ = writeln!(w, "runtime failed: {e}");
            return 1;
        }
    };
    let item = DownloadItem::new(
        url.clone(),
        PathBuf::from(&settings.default_folder),
        SourceKind::Http,
    );
    let client = engine::build_client(&settings);
    let result =
        rt.block_on(async { engine::http::probe(&client, &item, &settings.user_agent).await });
    match result {
        Ok(info) => {
            if json {
                let _ = writeln!(
                    w,
                    "{}",
                    serde_json::json!({
                        "url": url,
                        "size": info.total_size,
                        "supports_range": info.supports_range,
                        "final_url": info.final_url,
                        "filename": info.filename,
                        "etag": info.etag,
                    })
                    .to_string()
                );
            } else {
                let _ = writeln!(w, "URL:            {url}");
                let _ = writeln!(w, "Size:           {} bytes", info.total_size);
                let _ = writeln!(w, "Supports range: {}", info.supports_range);
                let _ = writeln!(w, "Final URL:      {}", info.final_url);
                if let Some(f) = &info.filename {
                    let _ = writeln!(w, "Filename:       {f}");
                }
                if !info.etag.is_empty() {
                    let _ = writeln!(w, "ETag:           {}", info.etag);
                }
            }
            0
        }
        Err(e) => {
            let _ = writeln!(w, "Probe failed: {e}");
            1
        }
    }
}
