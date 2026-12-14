//! Site-video downloader via yt-dlp (YouTube, Vimeo, Twitch, …).
//!
//! Diffract runs `yt-dlp.exe` as a subprocess with a machine-readable
//! progress template, mirrors its byte counters into the shared
//! snapshot (so the UI, tray, limits reporting and persistence all
//! behave exactly like the native engines), and resumes naturally:
//! pausing kills the process and re-running the same command lets
//! yt-dlp continue its `.part` file.

use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;

use crate::engine::*;
use crate::model::*;
use crate::settings::Settings;

const PROGRESS_PREFIX: &str = "DIFFRACT_PROGRESS|";
const FINAL_PREFIX: &str = "DIFFRACT_FINAL|";

/// Parse one `DIFFRACT_PROGRESS|status|downloaded|total|estimate`
/// line into (downloaded, total). `NA`/empty fields yield 0.
fn parse_progress_line(line: &str) -> Option<(u64, u64)> {
    let rest = line.trim().strip_prefix(PROGRESS_PREFIX)?;
    let mut it = rest.split('|');
    let _status = it.next()?;
    let downloaded = it.next().and_then(parse_count).unwrap_or(0);
    let total = it
        .next()
        .and_then(parse_count).unwrap_or(0)
        .max(it.next().and_then(parse_count).unwrap_or(0));
    Some((downloaded, total))
}

fn parse_count(s: &str) -> Option<u64> {
    let s = s.trim();
    if s.is_empty() || s == "NA" || s == "None" {
        return None;
    }
    // Counts are integers, but be forgiving about float formatting.
    s.parse::<u64>()
        .ok()
        .or_else(|| s.parse::<f64>().ok().map(|f| f.max(0.0) as u64))
}

fn parse_final_line(line: &str) -> Option<PathBuf> {
    let rest = line.trim().strip_prefix(FINAL_PREFIX)?;
    let rest = rest.trim();
    if rest.is_empty() {
        None
    } else {
        Some(PathBuf::from(rest))
    }
}

/// Write the item's `Cookie:` header as a Netscape cookies.txt for
/// yt-dlp's `--cookies` option. Returns the temp path (caller deletes).
fn write_cookie_file(item: &DownloadItem) -> Option<PathBuf> {
    let header = item.opts.cookies.trim();
    if header.is_empty() {
        return None;
    }
    let host = crate::util::url_host(&item.url).unwrap_or_else(|| "example.com".to_string());
    let mut out = String::from("# Netscape HTTP Cookie File\n");
    for pair in header.split(';') {
        let pair = pair.trim();
        if let Some((k, v)) = pair.split_once('=') {
            let expires = (crate::util::now_unix() + 365 * 24 * 3600).max(0);
            out.push_str(&format!(
                ".{host}\tTRUE\t/\tFALSE\t{expires}\t{}\t{}\n",
                k.trim(),
                v.trim()
            ));
        }
    }
    let dir = crate::settings::torrents_dir();
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join(format!(".ytdlp-cookies-{}.txt", item.id));
    std::fs::write(&path, out).ok()?;
    Some(path)
}

pub async fn run_ytdlp(
    mut item: DownloadItem,
    settings: &Settings,
    cancel: &CancelFlag,
    events: &EventSender,
    _shared: &Arc<EngineShared>,
) -> RunOutcome {
    let _ = std::fs::create_dir_all(&item.folder);
    let snap = new_snapshot(&item);
    let (reporter, stop) = spawn_reporter(events.clone(), item.id.clone(), snap.clone());
    let result = run_inner(&mut item, settings, cancel, events, &snap).await;
    send_progress(events, &item.id, &snap);
    stop.store(true, Ordering::SeqCst);
    let _ = reporter.await;
    result
}

async fn run_inner(
    item: &mut DownloadItem,
    settings: &Settings,
    cancel: &CancelFlag,
    events: &EventSender,
    snap: &SharedSnapshot,
) -> RunOutcome {
    let exe = match crate::platform::find_yt_dlp() {
        Some(p) => p,
        None => {
            let _ = events.send(EngineEvent::Failed {
                id: item.id.clone(),
                error: "yt-dlp.exe not found. Install yt-dlp (https://github.com/yt-dlp/yt-dlp) or set DIFFRACT_YTDLP to its path.".to_string(),
            });
            return RunOutcome::Failed;
        }
    };
    let _ = events.send(EngineEvent::StatusChanged {
        id: item.id.clone(),
        status: DlStatus::Downloading,
        error: String::new(),
    });
    let _ = events.send(EngineEvent::Log {
        id: item.id.clone(),
        line: format!("yt-dlp: {}", exe.display()),
    });

    // Output template: keep the user's chosen stem, let yt-dlp pick
    // the extension (mp4/webm/m4a…). Resuming reuses the same path.
    let stem = Path::new(&item.filename)
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("video")
        .to_string();
    let out_template = item.folder.join(format!("{stem}.%(ext)s"));

    let mut cmd = Command::new(&exe);
    cmd.arg("--no-playlist")
        .arg("--newline")
        .arg("--no-warnings")
        .arg("--progress-template")
        .arg(format!("{PROGRESS_PREFIX}%(progress.status)s|%(progress.downloaded_bytes)s|%(progress.total_bytes)s|%(progress.total_bytes_estimate)s"))
        .arg("--print")
        .arg(format!("after_move:{FINAL_PREFIX}%(filepath)s"))
        .arg("--output")
        .arg(out_template.to_string_lossy().into_owned());
    if item.speed_limit > 0 {
        cmd.arg("--rate-limit").arg(item.speed_limit.to_string());
    } else if settings.global_speed_limit > 0 {
        cmd.arg("--rate-limit")
            .arg(settings.global_speed_limit.to_string());
    }
    if !item.opts.user_agent.trim().is_empty() {
        cmd.arg("--user-agent").arg(item.opts.user_agent.trim());
    } else if !settings.user_agent.trim().is_empty() {
        cmd.arg("--user-agent").arg(settings.user_agent.trim());
    }
    if !item.opts.referer.trim().is_empty() {
        cmd.arg("--referer").arg(item.opts.referer.trim());
    }
    if settings.proxy_enabled && !settings.proxy_url.trim().is_empty() {
        cmd.arg("--proxy").arg(settings.proxy_url.trim());
    }
    let cookie_path = write_cookie_file(item);
    if let Some(p) = &cookie_path {
        cmd.arg("--cookies").arg(p.to_string_lossy().into_owned());
    }
    cmd.arg("--").arg(&item.url);
    cmd.stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            let _ = events.send(EngineEvent::Failed {
                id: item.id.clone(),
                error: format!("Failed to start yt-dlp: {e}"),
            });
            return RunOutcome::Failed;
        }
    };
    let stdout = child.stdout.take().expect("stdout piped");
    let stderr = child.stderr.take().expect("stderr piped");

    // Drain stderr into a channel so errors can be reported and the
    // pipe never blocks the child.
    let (err_tx, mut err_rx) = tokio::sync::mpsc::channel::<String>(64);
    tokio::spawn(async move {
        let mut lines = BufReader::new(stderr).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            if err_tx.send(line).await.is_err() {
                break;
            }
        }
    });

    let mut out_lines = BufReader::new(stdout).lines();
    let mut final_path: Option<PathBuf> = None;
    let mut last_err: Vec<String> = Vec::new();
    let mut cancelled = false;

    loop {
        tokio::select! {
            line = out_lines.next_line() => {
                match line {
                    Ok(Some(line)) => {
                        let trimmed = line.trim();
                        if trimmed.starts_with(PROGRESS_PREFIX) {
                            if let Some((dl, total)) = parse_progress_line(trimmed) {
                                let mut s = snap.lock().unwrap();
                                if dl > 0 { s.downloaded = dl; }
                                if total > 0 { s.total_size = total; }
                                drop(s);
                                send_progress(events, &item.id, snap);
                            }
                        } else if trimmed.starts_with(FINAL_PREFIX) {
                            if let Some(p) = parse_final_line(trimmed) {
                                final_path = Some(p.clone());
                                if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
                                    snap.lock().unwrap().filename = name.to_string();
                                }
                                send_progress(events, &item.id, snap);
                            }
                        } else if !trimmed.is_empty() {
                            let _ = events.send(EngineEvent::Log {
                                id: item.id.clone(),
                                line: trimmed.chars().take(300).collect(),
                            });
                        }
                        if cancel.is_cancelled() {
                            cancelled = true;
                            let _ = child.kill().await;
                            break;
                        }
                    }
                    Ok(None) | Err(_) => break,
                }
            }
            maybe_err = err_rx.recv() => {
                if let Some(e) = maybe_err {
                    last_err.push(e);
                    if last_err.len() > 8 { last_err.remove(0); }
                }
            }
            _ = tokio::time::sleep(Duration::from_millis(250)) => {
                if cancel.is_cancelled() {
                    cancelled = true;
                    let _ = child.kill().await;
                    break;
                }
            }
        }
    }
    let status = child.wait().await;
    if let Some(p) = &cookie_path {
        let _ = std::fs::remove_file(p);
    }
    if cancelled || cancel.is_cancelled() {
        return RunOutcome::Paused;
    }
    let ok = matches!(status, Ok(s) if s.success());
    if !ok {
        let detail = if last_err.is_empty() {
            format!("yt-dlp exited with {:?}", status.ok())
        } else {
            last_err.join(" | ")
        };
        let _ = events.send(EngineEvent::Failed {
            id: item.id.clone(),
            error: format!("yt-dlp failed: {detail}"),
        });
        return RunOutcome::Failed;
    }
    // Resolve the final file (template print, else newest stem match).
    let resolved = final_path
        .filter(|p| p.exists())
        .or_else(|| newest_stem_file(&item.folder, &stem));
    if let Some(p) = resolved {
        if let Ok(meta) = std::fs::metadata(&p) {
            let mut s = snap.lock().unwrap();
            s.downloaded = meta.len();
            s.total_size = meta.len();
            if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
                s.filename = name.to_string();
            }
        }
        let _ = events.send(EngineEvent::Log {
            id: item.id.clone(),
            line: format!("Saved to {}", p.display()),
        });
    }
    RunOutcome::Completed
}

fn newest_stem_file(folder: &Path, stem: &str) -> Option<PathBuf> {
    let mut best: Option<(std::time::SystemTime, PathBuf)> = None;
    let rd = std::fs::read_dir(folder).ok()?;
    for entry in rd.flatten() {
        let p = entry.path();
        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if name.ends_with(".part") || name.starts_with(".ytdlp") {
            continue;
        }
        let file_stem = Path::new(name)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("");
        if file_stem != stem {
            continue;
        }
        let modified = entry.metadata().and_then(|m| m.modified()).ok()?;
        if best.as_ref().map(|(t, _)| modified > *t).unwrap_or(true) {
            best = Some((modified, p));
        }
    }
    best.map(|(_, p)| p)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn progress_parsing() {
        let (dl, tot) = parse_progress_line("DIFFRACT_PROGRESS|downloading|1024|4096|NA").unwrap();
        assert_eq!((dl, tot), (1024, 4096));
        let (dl, tot) = parse_progress_line("DIFFRACT_PROGRESS|downloading|2048|NA|8192").unwrap();
        assert_eq!((dl, tot), (2048, 8192));
        assert!(parse_progress_line("junk").is_none());
        assert_eq!(
            parse_final_line("DIFFRACT_FINAL| quelque part\\\\v.mp4")
                .map(|p| p.to_string_lossy().into_owned()),
            Some("quelque part\\\\v.mp4".to_string())
        );
    }
}
