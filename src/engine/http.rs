//! Segmented HTTP(S) downloader: parallel byte-range chunks, mirror
//! failover, resume from the persisted chunk map, per-item + global
//! speed limits, checksum verification.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::Duration;

use futures_util::StreamExt;

use crate::engine::*;
use crate::model::*;
use crate::settings::Settings;
use crate::util;

#[derive(Debug, Clone)]
pub struct ProbeInfo {
    pub total_size: u64,
    pub supports_range: bool,
    pub final_url: String,
    pub filename: Option<String>,
    pub etag: String,
}

fn parse_content_range_total(v: &str) -> Option<u64> {
    // `bytes 0-0/12345` or `bytes */12345`
    let total = v.rsplit('/').next()?.trim();
    if total == "*" {
        return None;
    }
    total.parse().ok()
}

/// Probe a URL: HEAD first, fall back to a 1-byte ranged GET.
pub async fn probe(
    client: &reqwest::Client,
    item: &DownloadItem,
    default_ua: &str,
) -> Result<ProbeInfo, String> {
    let url = item.url.clone();
    // HEAD attempt
    let head_req = apply_opts(client.head(&url), item, default_ua);
    if let Ok(resp) = tokio::time::timeout(Duration::from_secs(30), head_req.send()).await {
        if let Ok(resp) = resp {
            let status = resp.status();
            if status.is_success() {
                let total = resp.content_length().unwrap_or(0);
                let accept = resp
                    .headers()
                    .get(reqwest::header::ACCEPT_RANGES)
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                let filename = resp
                    .headers()
                    .get(reqwest::header::CONTENT_DISPOSITION)
                    .and_then(|v| v.to_str().ok())
                    .and_then(util::filename_from_disposition);
                let etag = resp
                    .headers()
                    .get(reqwest::header::ETAG)
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("")
                    .to_string();
                let final_url = resp.url().to_string();
                if total > 0 {
                    return Ok(ProbeInfo {
                        total_size: total,
                        supports_range: accept.contains("bytes") || total > 0,
                        final_url,
                        filename,
                        etag,
                    });
                }
                // HEAD answered without a length (chunked origin): fall
                // through to the ranged-GET probe for a Content-Range total.
                let _ = (final_url, filename, etag);
            }
        }
    }
    // Ranged GET probe
    let req = apply_opts(
        client.get(&url).header(reqwest::header::RANGE, "bytes=0-0"),
        item,
        default_ua,
    );
    let resp = tokio::time::timeout(Duration::from_secs(30), req.send())
        .await
        .map_err(|_| "Probe timed out".to_string())?
        .map_err(|e| format!("Probe failed: {e}"))?;
    if !resp.status().is_success() && resp.status().as_u16() != 206 {
        return Err(format!("Server returned HTTP {}", resp.status().as_u16()));
    }
    let supports_range = resp.status().as_u16() == 206;
    let mut total = resp.content_length().unwrap_or(0);
    if let Some(cr) = resp
        .headers()
        .get(reqwest::header::CONTENT_RANGE)
        .and_then(|v| v.to_str().ok())
    {
        if let Some(t) = parse_content_range_total(cr) {
            total = t;
        }
    }
    let filename = resp
        .headers()
        .get(reqwest::header::CONTENT_DISPOSITION)
        .and_then(|v| v.to_str().ok())
        .and_then(util::filename_from_disposition);
    let final_url = resp.url().to_string();
    Ok(ProbeInfo {
        total_size: total,
        supports_range,
        final_url,
        filename,
        etag: String::new(),
    })
}

fn build_chunks(total: u64, chunk_size: u64) -> Vec<Chunk> {
    let mut chunks = Vec::new();
    let mut start = 0u64;
    while start < total {
        let end = (start + chunk_size).min(total);
        chunks.push(Chunk {
            start,
            end,
            done: 0,
            complete: false,
        });
        start = end;
    }
    if chunks.is_empty() {
        chunks.push(Chunk {
            start: 0,
            end: 0,
            done: 0,
            complete: true,
        });
    }
    chunks
}

fn chunks_match_plan(chunks: &[Chunk], total: u64) -> bool {
    if chunks.is_empty() || total == 0 {
        return false;
    }
    let first = &chunks[0];
    if first.start != 0 {
        return false;
    }
    let mut expect = 0u64;
    for c in chunks {
        if c.start != expect || c.end <= c.start && !(chunks.len() == 1 && total == 0) {
            return false;
        }
        expect = c.end;
    }
    expect == total
}

/// Adopt a server-suggested filename only when the current one is clearly
/// auto-guessed (avoids clobbering an explicit user name on resume).
fn adopt_filename(item: &DownloadItem, suggested: &Option<String>) -> String {
    if let Some(name) = suggested {
        let guessed = util::guess_filename(&item.url);
        let is_generic = item.filename == "download"
            || item.filename == guessed
            || item.filename == "index.html"
            || item.filename == "index.htm";
        let part_exists = item.part_path().exists();
        if is_generic && !part_exists {
            return name.clone();
        }
    }
    item.filename.clone()
}

pub async fn run_http(
    mut item: DownloadItem,
    settings: &Settings,
    cancel: &CancelFlag,
    events: &EventSender,
    shared: &Arc<EngineShared>,
) -> RunOutcome {
    let snap = new_snapshot(&item);
    let (reporter, stop) = spawn_reporter(events.clone(), item.id.clone(), snap.clone());
    let result = run_http_inner(&mut item, settings, cancel, events, shared, &snap).await;
    // Final snapshot so the UI persists exact chunk state for resume.
    send_progress(events, &item.id, &snap);
    stop.store(true, Ordering::SeqCst);
    let _ = reporter.await;
    result
}

async fn run_http_inner(
    item: &mut DownloadItem,
    settings: &Settings,
    cancel: &CancelFlag,
    events: &EventSender,
    shared: &Arc<EngineShared>,
    snap: &SharedSnapshot,
) -> RunOutcome {
    let _ = std::fs::create_dir_all(&item.folder);
    let client = build_client(settings);
    let default_ua = settings.user_agent.clone();
    let retries = settings.retries.max(1);

    // ---- probe (skipped when resuming with a known chunk plan) ----
    let have_plan = chunks_match_plan(&item.chunks, item.total_size) && item.total_size > 0;
    if !have_plan {
        match probe(&client, item, &default_ua).await {
            Ok(info) => {
                item.total_size = info.total_size;
                item.supports_range = info.supports_range;
                item.final_url = info.final_url.clone();
                item.filename = adopt_filename(item, &info.filename);
                {
                    let mut s = snap.lock().unwrap();
                    s.total_size = info.total_size;
                    s.filename = item.filename.clone();
                    s.final_url = info.final_url;
                    s.supports_range = info.supports_range;
                }
                let _ = events.send(EngineEvent::Log {
                    id: item.id.clone(),
                    line: format!(
                        "Probed: {} bytes{}",
                        info.total_size,
                        if info.supports_range {
                            ", range supported"
                        } else {
                            ", no range"
                        }
                    ),
                });
                let _ = info.etag;
            }
            Err(e) => {
                // Probe failure is fatal only when we have nothing to resume from.
                if item.downloaded == 0 && item.chunks.is_empty() {
                    let _ = events.send(EngineEvent::Log {
                        id: item.id.clone(),
                        line: format!("Probe failed: {e}"),
                    });
                    let _ = events.send(EngineEvent::Failed {
                        id: item.id.clone(),
                        error: e,
                    });
                    return RunOutcome::Failed;
                }
            }
        }
    }
    if cancel.is_cancelled() {
        return RunOutcome::Paused;
    }

    let _ = events.send(EngineEvent::StatusChanged {
        id: item.id.clone(),
        status: DlStatus::Downloading,
        error: String::new(),
    });

    let part_path = item.part_path();
    let total = item.total_size;
    let use_range = item.supports_range && total > 0;

    if use_range {
        run_range_mode(
            item,
            settings,
            cancel,
            events,
            shared,
            snap,
            &client,
            &default_ua,
            retries,
        )
        .await
    } else {
        let part_len = std::fs::metadata(&part_path).map(|m| m.len()).unwrap_or(0);
        run_stream_mode(
            item,
            settings,
            cancel,
            events,
            shared,
            snap,
            &client,
            &default_ua,
            retries,
            part_len,
        )
        .await
    }
}

#[allow(clippy::too_many_arguments)]
async fn run_range_mode(
    item: &mut DownloadItem,
    settings: &Settings,
    cancel: &CancelFlag,
    events: &EventSender,
    shared: &Arc<EngineShared>,
    snap: &SharedSnapshot,
    client: &reqwest::Client,
    default_ua: &str,
    retries: u32,
) -> RunOutcome {
    let total = item.total_size;
    let part_path = item.part_path();

    // Chunk plan (reuse on resume when it still tiles the file exactly).
    let mut chunk_size = (settings.chunk_size_mb.max(1)) << 20;
    chunk_size = chunk_size.clamp(256 << 10, 32 << 20);
    chunk_size = chunk_size.max(total.div_ceil(4096).max(1));
    let chunks: Arc<std::sync::Mutex<Vec<Chunk>>> = if chunks_match_plan(&item.chunks, total) {
        Arc::new(std::sync::Mutex::new(item.chunks.clone()))
    } else {
        Arc::new(std::sync::Mutex::new(build_chunks(total, chunk_size)))
    };
    {
        // Normalize residual state: a chunk whose .part bytes were never
        // written (crash) is healed by re-download; done ≤ len enforced.
        let mut cs = chunks.lock().unwrap();
        for c in cs.iter_mut() {
            c.done = c.done.min(c.len());
            if c.done >= c.len() && c.len() > 0 {
                c.complete = true;
            }
        }
        let downloaded: u64 = cs
            .iter()
            .map(|c| if c.complete { c.len() } else { c.done })
            .sum();
        let mut s = snap.lock().unwrap();
        s.downloaded = downloaded;
        s.total_size = total;
        s.chunks = cs.clone();
    }

    // Preallocate the .part file.
    {
        let need_len = std::fs::metadata(&part_path).map(|m| m.len()).unwrap_or(0);
        if need_len != total {
            match std::fs::OpenOptions::new()
                .create(true)
                .write(true)
                .open(&part_path)
            {
                Ok(f) => {
                    let _ = f.set_len(total);
                }
                Err(e) => {
                    let _ = events.send(EngineEvent::Failed {
                        id: item.id.clone(),
                        error: format!("Cannot create destination file: {e}"),
                    });
                    return RunOutcome::Failed;
                }
            }
        }
    }
    let file = match std::fs::OpenOptions::new().write(true).open(&part_path) {
        Ok(f) => Arc::new(f),
        Err(e) => {
            let _ = events.send(EngineEvent::Failed {
                id: item.id.clone(),
                error: format!("Cannot open .part file: {e}"),
            });
            return RunOutcome::Failed;
        }
    };

    let connections = if item.connections == 0 {
        settings.max_connections
    } else {
        item.connections
    }
    .clamp(1, 32);
    let urls = item.all_urls();
    let per_item_limiter = shared.down_limiter(&item.id, item.speed_limit);
    let next_idx = Arc::new(AtomicUsize::new(0));
    // Start workers after the first incomplete chunk.
    {
        let cs = chunks.lock().unwrap();
        let first = cs.iter().position(|c| !c.complete).unwrap_or(cs.len());
        next_idx.store(first, Ordering::SeqCst);
    }
    let downloaded_counter = Arc::new(AtomicU64::new({
        let s = snap.lock().unwrap();
        s.downloaded
    }));
    let failed_chunks = Arc::new(AtomicUsize::new(0));

    let n_workers = connections.min(chunks.lock().unwrap().len().max(1));
    let mut workers = Vec::new();
    for worker_no in 0..n_workers {
        let chunks = chunks.clone();
        let next_idx = next_idx.clone();
        let file = file.clone();
        let client = client.clone();
        let urls = urls.clone();
        let item_snapshot = item.clone();
        let snap = snap.clone();
        let cancel = cancel.clone();
        let shared = shared.clone();
        let per_item_limiter = per_item_limiter.clone();
        let counter = downloaded_counter.clone();
        let failed = failed_chunks.clone();
        let events = events.clone();
        let default_ua = default_ua.to_string();
        workers.push(tokio::spawn(async move {
            let _ = worker_no;
            loop {
                if cancel.is_cancelled() {
                    break;
                }
                let idx = next_idx.fetch_add(1, Ordering::SeqCst);
                let (c_start, c_end, c_done, _complete) = {
                    let cs = chunks.lock().unwrap();
                    match cs.get(idx) {
                        Some(c) => (c.start, c.end, c.done, c.complete),
                        None => break,
                    }
                };
                if _complete {
                    continue;
                }
                let ok = download_chunk(
                    idx,
                    c_start,
                    c_end,
                    c_done,
                    &item_snapshot,
                    &urls,
                    &client,
                    &default_ua,
                    retries,
                    &file,
                    &chunks,
                    &snap,
                    &counter,
                    &cancel,
                    &shared.global_down,
                    &per_item_limiter,
                    &failed,
                    &events,
                )
                .await;
                if !ok && !cancel.is_cancelled() {
                    failed.fetch_add(1, Ordering::SeqCst);
                }
            }
        }));
    }
    for w in workers {
        let _ = w.await;
    }

    // Persist final chunk state into the snapshot.
    {
        let cs = chunks.lock().unwrap();
        let mut s = snap.lock().unwrap();
        s.chunks = cs.clone();
        s.downloaded = downloaded_counter.load(Ordering::SeqCst);
    }
    if cancel.is_cancelled() {
        return RunOutcome::Paused;
    }
    if failed_chunks.load(Ordering::SeqCst) > 0 {
        let _ = events.send(EngineEvent::Failed {
            id: item.id.clone(),
            error: "Some segments failed after retries (resume to continue)".to_string(),
        });
        return RunOutcome::Failed;
    }

    finalize(item, events, settings).await
}

#[allow(clippy::too_many_arguments)]
async fn download_chunk(
    idx: usize,
    c_start: u64,
    c_end: u64,
    mut done: u64,
    item: &DownloadItem,
    urls: &[String],
    client: &reqwest::Client,
    default_ua: &str,
    retries: u32,
    file: &Arc<std::fs::File>,
    chunks: &Arc<std::sync::Mutex<Vec<Chunk>>>,
    snap: &SharedSnapshot,
    counter: &Arc<AtomicU64>,
    cancel: &CancelFlag,
    global_limiter: &Arc<Limiter>,
    per_item_limiter: &Arc<Limiter>,
    failed: &Arc<AtomicUsize>,
    events: &EventSender,
) -> bool {
    let _ = failed;
    let chunk_len = c_end - c_start;
    let mut attempt: u32 = 0;
    loop {
        if cancel.is_cancelled() {
            return false;
        }
        if done >= chunk_len {
            mark_chunk(chunks, snap, idx, done, true);
            return true;
        }
        let url = &urls[(attempt as usize) % urls.len().max(1)];
        let range_start = c_start + done;
        let range_hdr = format!("bytes={range_start}-{}", c_end - 1);
        let req = apply_opts(
            client.get(url).header(reqwest::header::RANGE, range_hdr),
            item,
            default_ua,
        );
        let resp = req.send().await;
        let mut resp = match resp {
            Ok(r) => r,
            Err(e) => {
                attempt += 1;
                if attempt > retries {
                    let _ = events.send(EngineEvent::Log {
                        id: item.id.clone(),
                        line: format!("Segment {} failed: {e}", idx + 1),
                    });
                    return false;
                }
                if attempt == 1 {
                    let _ = events.send(EngineEvent::Log {
                        id: item.id.clone(),
                        line: format!("Segment {} retrying ({e})", idx + 1),
                    });
                }
                if cancel.sleep_or_cancel(backoff(attempt)).await {
                    return false;
                }
                continue;
            }
        };
        let status = resp.status().as_u16();
        if status != 206 && status != 200 {
            attempt += 1;
            if attempt > retries {
                let _ = events.send(EngineEvent::Log {
                    id: item.id.clone(),
                    line: format!("Segment {} HTTP {status}", idx + 1),
                });
                return false;
            }
            if cancel.sleep_or_cancel(backoff(attempt)).await {
                return false;
            }
            continue;
        }
        if status == 200 && done > 0 {
            // Server ignored Range mid-chunk: restart this chunk from 0.
            counter.fetch_sub(done, Ordering::SeqCst);
            done = 0;
            mark_chunk(chunks, snap, idx, 0, false);
        }
        // Stream exactly (chunk_len - done) bytes, even if the server sent
        // the whole file (status 200), stopping at the chunk boundary.
        let mut stream_error: Option<String> = None;
        while done < chunk_len {
            if cancel.is_cancelled() {
                mark_chunk(chunks, snap, idx, done, false);
                return false;
            }
            match resp.chunk().await {
                Ok(Some(bytes)) => {
                    let want = ((chunk_len - done) as usize).min(bytes.len());
                    let slice = &bytes[..want];
                    // Pay-and-write in 32KiB steps so throttled
                    // downloads make steady visible progress instead
                    // of waiting for a whole network slice's worth
                    // of rate-limit debt before the first byte lands.
                    let mut off = 0usize;
                    let mut failed = false;
                    while off < slice.len() {
                        if cancel.is_cancelled() {
                            mark_chunk(chunks, snap, idx, done, false);
                            return false;
                        }
                        let step = &slice[off..((off + 32 * 1024).min(slice.len()))];
                        global_limiter.acquire(step.len()).await;
                        per_item_limiter.acquire(step.len()).await;
                        if let Err(e) = write_all_at(file, c_start + done, step) {
                            stream_error = Some(format!("write failed: {e}"));
                            failed = true;
                            break;
                        }
                        done += step.len() as u64;
                        counter.fetch_add(step.len() as u64, Ordering::SeqCst);
                        mark_chunk(chunks, snap, idx, done, done >= chunk_len);
                        off += step.len();
                    }
                    if failed {
                        break;
                    }
                }
                Ok(None) => break,
                Err(e) => {
                    stream_error = Some(e.to_string());
                    break;
                }
            }
        }
        if done >= chunk_len {
            return true;
        }
        // Short read / stream error: retry the remainder.
        if let Some(e) = stream_error {
            let _ = events.send(EngineEvent::Log {
                id: item.id.clone(),
                line: format!("Segment {} interrupted ({e}), resuming", idx + 1),
            });
        }
        attempt += 1;
        if attempt > retries {
            return false;
        }
        if cancel.sleep_or_cancel(backoff(attempt)).await {
            return false;
        }
    }
}

fn mark_chunk(
    chunks: &Arc<std::sync::Mutex<Vec<Chunk>>>,
    snap: &SharedSnapshot,
    idx: usize,
    done: u64,
    complete: bool,
) {
    // Refresh the snapshot mirror so the 250ms reporter publishes
    // live progress. Previously only the chunk list was mirrored
    // and `snap.downloaded` stayed at its initial value for the
    // whole download: the UI showed 0% / 0 B/s until completion,
    // then jumped straight to 100%.
    let (this, total) = {
        let mut cs = chunks.lock().unwrap();
        if let Some(c) = cs.get_mut(idx) {
            c.done = done.min(c.len());
            c.complete = complete;
        }
        let this = cs.get(idx).cloned();
        let total: u64 = cs
            .iter()
            .map(|c| {
                if c.complete {
                    c.len()
                } else {
                    c.done.min(c.len())
                }
            })
            .sum();
        (this, total)
    };
    let mut s = snap.lock().unwrap();
    s.downloaded = total;
    if let Some(c) = this {
        if s.chunks.len() > idx {
            s.chunks[idx] = c;
        }
    }
}

fn backoff(attempt: u32) -> Duration {
    let secs = (1u64 << attempt.min(4)).min(16);
    Duration::from_secs(secs)
}

#[allow(clippy::too_many_arguments)]
async fn run_stream_mode(
    item: &mut DownloadItem,
    settings: &Settings,
    cancel: &CancelFlag,
    events: &EventSender,
    shared: &Arc<EngineShared>,
    snap: &SharedSnapshot,
    client: &reqwest::Client,
    default_ua: &str,
    retries: u32,
    _part_len: u64,
) -> RunOutcome {
    let part_path = item.part_path();
    let per_item_limiter = shared.down_limiter(&item.id, item.speed_limit);
    let urls = item.all_urls();

    let mut attempt: u32 = 0;
    loop {
        if cancel.is_cancelled() {
            return RunOutcome::Paused;
        }
        let existing = std::fs::metadata(&part_path).map(|m| m.len()).unwrap_or(0);
        let url = &urls[(attempt as usize) % urls.len().max(1)];
        let mut req = apply_opts(client.get(url), item, default_ua);
        if existing > 0 && item.supports_range {
            req = req.header(reqwest::header::RANGE, format!("bytes={existing}-"));
        }
        let resp = req.send().await;
        let resp = match resp {
            Ok(r) => r,
            Err(e) => {
                attempt += 1;
                if attempt > retries {
                    let _ = events.send(EngineEvent::Failed {
                        id: item.id.clone(),
                        error: format!("Connection failed: {e}"),
                    });
                    return RunOutcome::Failed;
                }
                if cancel.sleep_or_cancel(backoff(attempt)).await {
                    return RunOutcome::Paused;
                }
                continue;
            }
        };
        let status = resp.status().as_u16();
        if !(200..300).contains(&status) {
            attempt += 1;
            if attempt > retries {
                let _ = events.send(EngineEvent::Failed {
                    id: item.id.clone(),
                    error: format!("HTTP {status}"),
                });
                return RunOutcome::Failed;
            }
            if cancel.sleep_or_cancel(backoff(attempt)).await {
                return RunOutcome::Paused;
            }
            continue;
        }
        let mut offset = existing;
        if status == 200 && existing > 0 {
            offset = 0; // server ignored Range: restart the file
        }
        // Learn total from Content-Length when unknown.
        if item.total_size == 0 {
            if let Some(cl) = resp.content_length() {
                let t = if status == 206 { existing + cl } else { cl };
                item.total_size = t;
                snap.lock().unwrap().total_size = t;
            }
        }
        if status == 206 {
            item.supports_range = true;
        }
        {
            let f = std::fs::OpenOptions::new()
                .create(true)
                .write(true)
                .open(&part_path);
            if let Err(e) = f {
                let _ = events.send(EngineEvent::Failed {
                    id: item.id.clone(),
                    error: format!("Cannot open .part: {e}"),
                });
                return RunOutcome::Failed;
            }
            let f = f.unwrap();
            if offset == 0 {
                let _ = f.set_len(0);
            }
            let file = Arc::new(f);
            let mut write_err: Option<String> = None;
            let mut byte_stream = resp.bytes_stream();
            while let Some(chunk) = byte_stream.next().await {
                if cancel.is_cancelled() {
                    break;
                }
                match chunk {
                    Ok(bytes) => {
                        // 32KiB pay-and-write steps (see segmented path).
                        let mut off = 0usize;
                        let mut failed = false;
                        while off < bytes.len() {
                            if cancel.is_cancelled() {
                                failed = true;
                                break;
                            }
                            let step = &bytes[off..((off + 32 * 1024).min(bytes.len()))];
                            shared.global_down.acquire(step.len()).await;
                            per_item_limiter.acquire(step.len()).await;
                            if let Err(e) = write_all_at(&file, offset, step) {
                                write_err = Some(e.to_string());
                                failed = true;
                                break;
                            }
                            offset += step.len() as u64;
                            off += step.len();
                            let mut s = snap.lock().unwrap();
                            s.downloaded = offset;
                            s.chunks = vec![Chunk {
                                start: 0,
                                end: if item.total_size > 0 {
                                    item.total_size
                                } else {
                                    offset
                                },
                                done: offset,
                                complete: item.total_size > 0 && offset >= item.total_size,
                            }];
                        }
                        if failed {
                            break;
                        }
                    }
                    Err(e) => {
                        write_err = Some(e.to_string());
                        break;
                    }
                }
            }
            if let Some(e) = write_err {
                attempt += 1;
                if attempt > retries {
                    let _ = events.send(EngineEvent::Failed {
                        id: item.id.clone(),
                        error: format!("Download interrupted: {e}"),
                    });
                    return RunOutcome::Failed;
                }
                if cancel.sleep_or_cancel(backoff(attempt)).await {
                    return RunOutcome::Paused;
                }
                continue;
            }
        }
        if cancel.is_cancelled() {
            return RunOutcome::Paused;
        }
        // Complete? When the total is unknown, stream end = complete.
        if item.total_size == 0 || offset >= item.total_size {
            if item.total_size == 0 {
                item.total_size = offset;
                snap.lock().unwrap().total_size = offset;
            }
            return finalize(item, events, settings).await;
        }
        // Short stream: retry remainder.
        attempt += 1;
        if attempt > retries {
            let _ = events.send(EngineEvent::Failed {
                id: item.id.clone(),
                error: "Server closed the connection early".to_string(),
            });
            return RunOutcome::Failed;
        }
        if cancel.sleep_or_cancel(backoff(attempt)).await {
            return RunOutcome::Paused;
        }
    }
}

/// Verify checksum (when set) and atomically rename .part -> final file.
async fn finalize(
    item: &mut DownloadItem,
    events: &EventSender,
    settings: &Settings,
) -> RunOutcome {
    let part_path = item.part_path();
    if settings.verify_checksums {
        let part_clone = part_path.clone();
        let checksum = item.checksum.clone();
        let verified =
            tokio::task::spawn_blocking(move || verify_checksum(&part_clone, &checksum)).await;
        match verified {
            Ok(Ok(())) => {}
            Ok(Err(e)) => {
                let _ = events.send(EngineEvent::Log {
                    id: item.id.clone(),
                    line: e.clone(),
                });
                let _ = events.send(EngineEvent::Failed {
                    id: item.id.clone(),
                    error: e,
                });
                return RunOutcome::Failed;
            }
            Err(e) => {
                let _ = events.send(EngineEvent::Failed {
                    id: item.id.clone(),
                    error: format!("Checksum task failed: {e}"),
                });
                return RunOutcome::Failed;
            }
        }
    }
    let desired = item.final_path();
    let target: PathBuf = unique_final_path(&desired, settings.auto_rename_conflicts);
    if target != desired {
        item.filename = target
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(&item.filename)
            .to_string();
    }
    match std::fs::rename(&part_path, &target) {
        Ok(()) => {
            let _ = events.send(EngineEvent::Log {
                id: item.id.clone(),
                line: format!("Saved to {}", target.display()),
            });
            RunOutcome::Completed
        }
        Err(e) => {
            // Cross-device or locked target: try copy+remove.
            match std::fs::copy(&part_path, &target) {
                Ok(_) => {
                    let _ = std::fs::remove_file(&part_path);
                    RunOutcome::Completed
                }
                Err(_) => {
                    let _ = events.send(EngineEvent::Failed {
                        id: item.id.clone(),
                        error: format!("Cannot move finished file into place: {e}"),
                    });
                    RunOutcome::Failed
                }
            }
        }
    }
}
