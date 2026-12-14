//! HLS (M3U8) downloader: resolves master playlists, downloads media
//! segments concurrently into a parts directory, then concatenates.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::Duration;

use futures_util::StreamExt;

use crate::engine::parse::{HlsSegment, parse_hls_plan, pick_hls_variant, resolve};
use crate::engine::*;
use crate::model::*;
use crate::settings::Settings;

pub async fn run_hls(
    mut item: DownloadItem,
    settings: &Settings,
    cancel: &CancelFlag,
    events: &EventSender,
    shared: &Arc<EngineShared>,
) -> RunOutcome {
    let _ = std::fs::create_dir_all(&item.folder);
    let snap = new_snapshot(&item);
    let (reporter, stop) = spawn_reporter(events.clone(), item.id.clone(), snap.clone());
    let result = run_hls_inner(&mut item, settings, cancel, events, shared, &snap).await;
    send_progress(events, &item.id, &snap);
    stop.store(true, Ordering::SeqCst);
    let _ = reporter.await;
    result
}

async fn fetch_text(
    client: &reqwest::Client,
    item: &DownloadItem,
    default_ua: &str,
    url: &str,
) -> Result<String, String> {
    let resp = tokio::time::timeout(
        Duration::from_secs(60),
        apply_opts(client.get(url), item, default_ua).send(),
    )
    .await
    .map_err(|_| "Timed out fetching playlist".to_string())?
    .map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        return Err(format!("HTTP {}", resp.status().as_u16()));
    }
    resp.text().await.map_err(|e| e.to_string())
}

async fn run_hls_inner(
    item: &mut DownloadItem,
    settings: &Settings,
    cancel: &CancelFlag,
    events: &EventSender,
    shared: &Arc<EngineShared>,
    snap: &SharedSnapshot,
) -> RunOutcome {
    let client = build_client(settings);
    let default_ua = settings.user_agent.clone();

    // Resolve playlist (master -> variant).
    let mut playlist_url = item.url.clone();
    let mut text = match fetch_text(&client, item, &default_ua, &playlist_url).await {
        Ok(t) => t,
        Err(e) => {
            let _ = events.send(EngineEvent::Failed {
                id: item.id.clone(),
                error: format!("Cannot fetch playlist: {e}"),
            });
            return RunOutcome::Failed;
        }
    };
    if text.contains("#EXT-X-STREAM-INF") {
        if let Some(variant) = pick_hls_variant(&text) {
            playlist_url = resolve(&variant, Some(&playlist_url));
            match fetch_text(&client, item, &default_ua, &playlist_url).await {
                Ok(t) => text = t,
                Err(e) => {
                    let _ = events.send(EngineEvent::Failed {
                        id: item.id.clone(),
                        error: format!("Cannot fetch variant playlist: {e}"),
                    });
                    return RunOutcome::Failed;
                }
            }
        }
    }
    if item.final_url.is_empty() {
        item.final_url = playlist_url.clone();
    }
    let plan = parse_hls_plan(&text, &playlist_url);
    if let Some(err) = plan.error {
        let _ = events.send(EngineEvent::Failed {
            id: item.id.clone(),
            error: err,
        });
        return RunOutcome::Failed;
    }
    let segments: Vec<HlsSegment> = plan.segments;
    if segments.is_empty() {
        let _ = events.send(EngineEvent::Failed {
            id: item.id.clone(),
            error: "Playlist contains no media segments".to_string(),
        });
        return RunOutcome::Failed;
    }
    let total_segs = segments.len();
    item.hls_total = total_segs;

    // Filename: default to <name>.ts when the guess looks like a playlist.
    let lower = item.filename.to_ascii_lowercase();
    if lower.ends_with(".m3u8") || lower == "index.m3u8" || lower == "playlist.m3u8" {
        let stem = item
            .filename
            .trim_end_matches(".m3u8")
            .trim_end_matches(".M3U8");
        let stem = if stem.is_empty() || stem.eq_ignore_ascii_case("index") {
            "stream"
        } else {
            stem
        };
        item.filename = format!("{stem}.ts");
    }

    let parts_dir: PathBuf = item.folder.join(format!("{}.dfparts", item.filename));
    let _ = std::fs::create_dir_all(&parts_dir);

    let done_set: std::sync::Arc<std::sync::Mutex<HashSet<usize>>> = std::sync::Arc::new(
        std::sync::Mutex::new(item.hls_done.iter().copied().collect()),
    );
    // Validate done entries against files on disk; recount downloaded bytes.
    let mut downloaded: u64 = 0;
    {
        let mut set = done_set.lock().unwrap();
        set.retain(|&i| {
            let p = parts_dir.join(format!("seg-{i:06}.ts"));
            match std::fs::metadata(&p) {
                Ok(m) if m.len() > 0 => {
                    downloaded += m.len();
                    true
                }
                _ => false,
            }
        });
    }
    if item.total_size == 0 {
        // Probe segment sizes concurrently (HEAD) for a sane progress bar.
        let sizes = probe_sizes(&client, item, &default_ua, &segments).await;
        let total: u64 = sizes.iter().sum();
        if total > 0 {
            item.total_size = total;
        }
    }
    {
        let mut s = snap.lock().unwrap();
        s.downloaded = downloaded;
        s.total_size = item.total_size;
        s.hls_done = done_set.lock().unwrap().iter().copied().collect();
        s.filename = item.filename.clone();
        s.final_url = item.final_url.clone();
    }

    let _ = events.send(EngineEvent::StatusChanged {
        id: item.id.clone(),
        status: DlStatus::Downloading,
        error: String::new(),
    });

    let connections = if item.connections == 0 {
        settings.max_connections
    } else {
        item.connections
    }
    .clamp(1, 16);
    let next_idx = std::sync::Arc::new(AtomicUsize::new(0));
    let counter = std::sync::Arc::new(AtomicU64::new(downloaded));
    let total_known = std::sync::Arc::new(AtomicU64::new(item.total_size));
    let failed = std::sync::Arc::new(AtomicUsize::new(0));
    let per_item_limiter = shared.down_limiter(&item.id, item.speed_limit);
    let retries = settings.retries.max(1);
    // AES-128 key cache shared by all segment workers (URI -> 16 bytes).
    let key_cache: std::sync::Arc<tokio::sync::Mutex<HashMap<String, [u8; 16]>>> =
        std::sync::Arc::new(tokio::sync::Mutex::new(HashMap::new()));

    let mut workers = Vec::new();
    for _ in 0..connections {
        let client = client.clone();
        let segments = segments.clone();
        let parts_dir = parts_dir.clone();
        let item_c = item.clone();
        let cancel = cancel.clone();
        let shared = shared.clone();
        let next_idx = next_idx.clone();
        let counter = counter.clone();
        let total_known = total_known.clone();
        let failed = failed.clone();
        let done_set = done_set.clone();
        let snap = snap.clone();
        let per_item_limiter = per_item_limiter.clone();
        let key_cache = key_cache.clone();
        let events = events.clone();
        let default_ua = default_ua.clone();
        workers.push(tokio::spawn(async move {
            loop {
                if cancel.is_cancelled() {
                    break;
                }
                let idx = next_idx.fetch_add(1, Ordering::SeqCst);
                if idx >= segments.len() {
                    break;
                }
                if done_set.lock().unwrap().contains(&idx) {
                    continue;
                }
                let ok = download_segment(
                    idx,
                    &segments[idx],
                    &key_cache,
                    &parts_dir,
                    &item_c,
                    &client,
                    &default_ua,
                    retries,
                    &cancel,
                    &shared.global_down,
                    &per_item_limiter,
                    &counter,
                    &total_known,
                    &failed,
                    &events,
                )
                .await;
                if ok {
                    done_set.lock().unwrap().insert(idx);
                    let mut s = snap.lock().unwrap();
                    s.hls_done = done_set.lock().unwrap().iter().copied().collect();
                    s.downloaded = counter.load(Ordering::SeqCst);
                    s.total_size = total_known.load(Ordering::SeqCst);
                } else if !cancel.is_cancelled() {
                    failed.fetch_add(1, Ordering::SeqCst);
                }
            }
        }));
    }
    for w in workers {
        let _ = w.await;
    }
    {
        let mut s = snap.lock().unwrap();
        s.hls_done = done_set.lock().unwrap().iter().copied().collect();
        s.downloaded = counter.load(Ordering::SeqCst);
        s.total_size = total_known.load(Ordering::SeqCst);
    }
    if cancel.is_cancelled() {
        return RunOutcome::Paused;
    }
    if failed.load(Ordering::SeqCst) > 0 {
        let _ = events.send(EngineEvent::Failed {
            id: item.id.clone(),
            error: "Some stream segments failed (resume to retry)".to_string(),
        });
        return RunOutcome::Failed;
    }

    // Concatenate segments into .part then finalize.
    let part_path = item.part_path();
    let concat_result = tokio::task::spawn_blocking({
        let parts_dir = parts_dir.clone();
        let part_path = part_path.clone();
        let total_segs = total_segs;
        move || -> Result<(), String> {
            let mut out = std::fs::OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(true)
                .open(&part_path)
                .map_err(|e| e.to_string())?;
            use std::io::Write;
            for i in 0..total_segs {
                let p = parts_dir.join(format!("seg-{i:06}.ts"));
                let bytes = std::fs::read(&p).map_err(|e| format!("missing segment {i}: {e}"))?;
                out.write_all(&bytes).map_err(|e| e.to_string())?;
            }
            out.flush().map_err(|e| e.to_string())
        }
    })
    .await;
    match concat_result {
        Ok(Ok(())) => {}
        Ok(Err(e)) => {
            let _ = events.send(EngineEvent::Failed {
                id: item.id.clone(),
                error: format!("Cannot assemble stream: {e}"),
            });
            return RunOutcome::Failed;
        }
        Err(e) => {
            let _ = events.send(EngineEvent::Failed {
                id: item.id.clone(),
                error: format!("Assemble task failed: {e}"),
            });
            return RunOutcome::Failed;
        }
    }

    if settings.verify_checksums {
        if let Err(e) = verify_checksum(&part_path, &item.checksum) {
            let _ = events.send(EngineEvent::Failed {
                id: item.id.clone(),
                error: e,
            });
            return RunOutcome::Failed;
        }
    }
    let desired = item.final_path();
    let target = unique_final_path(&desired, settings.auto_rename_conflicts);
    if target != desired {
        item.filename = target
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(&item.filename)
            .to_string();
    }
    match std::fs::rename(&part_path, &target) {
        Ok(()) => {
            let _ = std::fs::remove_dir_all(&parts_dir);
            RunOutcome::Completed
        }
        Err(e) => {
            let _ = events.send(EngineEvent::Failed {
                id: item.id.clone(),
                error: format!("Cannot move assembled file: {e}"),
            });
            RunOutcome::Failed
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn download_segment(
    idx: usize,
    segment: &HlsSegment,
    key_cache: &std::sync::Arc<tokio::sync::Mutex<HashMap<String, [u8; 16]>>>,
    parts_dir: &std::path::Path,
    item: &DownloadItem,
    client: &reqwest::Client,
    default_ua: &str,
    retries: u32,
    cancel: &CancelFlag,
    global_limiter: &Arc<Limiter>,
    per_item_limiter: &Arc<Limiter>,
    counter: &Arc<AtomicU64>,
    total_known: &Arc<AtomicU64>,
    failed: &Arc<AtomicUsize>,
    events: &EventSender,
) -> bool {
    let _ = failed;
    let seg_path = parts_dir.join(format!("seg-{idx:06}.ts"));
    let mut attempt: u32 = 0;
    loop {
        if cancel.is_cancelled() {
            return false;
        }
        let result = async {
            let resp = apply_opts(client.get(&segment.url), item, default_ua)
                .send()
                .await
                .map_err(|e| format!("{e:?}"))?;
            if !resp.status().is_success() {
                return Err(format!("HTTP {}", resp.status().as_u16()));
            }
            let clen = resp.content_length().unwrap_or(0);
            let mut byte_stream = resp.bytes_stream();
            let mut buf: Vec<u8> = Vec::with_capacity(clen as usize);
            while let Some(chunk) = byte_stream.next().await {
                if cancel.is_cancelled() {
                    return Err("cancelled".to_string());
                }
                let bytes = chunk.map_err(|e| e.to_string())?;
                global_limiter.acquire(bytes.len()).await;
                per_item_limiter.acquire(bytes.len()).await;
                buf.extend_from_slice(&bytes);
            }
            if let Some(enc) = &segment.key {
                let cached = key_cache.lock().await.get(&enc.uri).copied();
                let key_bytes = match cached {
                    Some(k) => k,
                    None => {
                        let resp = apply_opts(client.get(&enc.uri), item, default_ua)
                            .send()
                            .await
                            .map_err(|e| format!("key fetch failed: {e}"))?;
                        if !resp.status().is_success() {
                            return Err(format!("key HTTP {}", resp.status().as_u16()));
                        }
                        let bytes = resp
                            .bytes()
                            .await
                            .map_err(|e| format!("key read failed: {e}"))?;
                        if bytes.len() != 16 {
                            return Err(format!(
                                "AES-128 key must be 16 bytes (got {})",
                                bytes.len()
                            ));
                        }
                        let mut arr = [0u8; 16];
                        arr.copy_from_slice(&bytes);
                        key_cache.lock().await.insert(enc.uri.clone(), arr);
                        arr
                    }
                };
                buf = decrypt_aes128(&buf, &key_bytes, &enc.iv)
                    .map_err(|e| format!("segment {} decrypt: {e}", idx + 1))?;
            }
            Ok::<(Vec<u8>, u64), String>((buf, clen))
        }
        .await;
        match result {
            Ok((bytes, clen)) => {
                if let Err(e) = std::fs::write(&seg_path, &bytes) {
                    let _ = events.send(EngineEvent::Log {
                        id: item.id.clone(),
                        line: format!("Segment {} write failed: {e}", idx + 1),
                    });
                    return false;
                }
                counter.fetch_add(bytes.len() as u64, Ordering::SeqCst);
                if clen == 0 && bytes.len() > 0 {
                    total_known.fetch_add(bytes.len() as u64, Ordering::SeqCst);
                }
                return true;
            }
            Err(e) => {
                if e == "cancelled" {
                    return false;
                }
                attempt += 1;
                if attempt > retries {
                    let _ = events.send(EngineEvent::Log {
                        id: item.id.clone(),
                        line: format!("Segment {} failed: {e}", idx + 1),
                    });
                    return false;
                }
                if cancel
                    .sleep_or_cancel(Duration::from_secs((1 << attempt.min(4)).min(16)))
                    .await
                {
                    return false;
                }
            }
        }
    }
}

async fn probe_sizes(
    client: &reqwest::Client,
    item: &DownloadItem,
    default_ua: &str,
    segments: &[HlsSegment],
) -> Vec<u64> {
    let mut futures = futures_util::stream::FuturesUnordered::new();
    for (i, seg) in segments.iter().enumerate() {
        let client = client.clone();
        let item = item.clone();
        let default_ua = default_ua.to_string();
        let seg = seg.url.clone();
        futures.push(async move {
            let size = tokio::time::timeout(
                Duration::from_secs(15),
                apply_opts(client.head(&seg), &item, &default_ua).send(),
            )
            .await
            .ok()
            .and_then(|r| r.ok())
            .and_then(|resp| resp.content_length())
            .unwrap_or(0);
            (i, size)
        });
    }
    let mut sizes = vec![0u64; segments.len()];
    while let Some((i, size)) = futures.next().await {
        sizes[i] = size;
    }
    sizes
}

/// Decrypt an AES-128-CBC + PKCS#7 padded HLS segment.
fn decrypt_aes128(data: &[u8], key: &[u8; 16], iv: &[u8; 16]) -> Result<Vec<u8>, String> {
    use cbc::cipher::{BlockDecryptMut, KeyIvInit, block_padding::Pkcs7};
    if data.is_empty() || data.len() % 16 != 0 {
        return Err("encrypted segment size is not a multiple of 16".to_string());
    }
    type Aes128CbcDec = cbc::Decryptor<aes::Aes128>;
    let mut buf = data.to_vec();
    let len = Aes128CbcDec::new(key.into(), iv.into())
        .decrypt_padded_mut::<Pkcs7>(&mut buf)
        .map_err(|_| "AES-128-CBC decrypt failed (wrong key, IV or padding)".to_string())?
        .len();
    buf.truncate(len);
    Ok(buf)
}

#[cfg(test)]
mod tests {
    use super::decrypt_aes128;
    #[test]
    fn aes128_cbc_pkcs7_roundtrip() {
        use cbc::cipher::{BlockEncryptMut, KeyIvInit, block_padding::Pkcs7};
        type Aes128CbcEnc = cbc::Encryptor<aes::Aes128>;
        let key = [0x42u8; 16];
        let iv = [0x17u8; 16];
        let plain = b"hello encrypted hls segment payload!!";
        let mut buf = vec![0u8; plain.len() + 16];
        buf[..plain.len()].copy_from_slice(plain);
        let ct_len = Aes128CbcEnc::new(&key.into(), &iv.into())
            .encrypt_padded_mut::<Pkcs7>(&mut buf, plain.len())
            .unwrap()
            .len();
        let ct = buf[..ct_len].to_vec();
        assert_eq!(decrypt_aes128(&ct, &key, &iv).unwrap(), plain);
        assert!(decrypt_aes128(&ct[..ct.len() - 1], &key, &iv).is_err());
    }
}
