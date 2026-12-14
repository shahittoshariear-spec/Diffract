//! Download engine: runs on a tokio runtime in a side thread.
//! The Iced UI talks to it through std mpsc channels (`EngineCmd` in,
//! `EngineEvent` out), drained on the UI animation tick.

pub mod ftp;
pub mod hls;
pub mod http;
pub mod parse;
pub mod torrent;
pub mod ytdlp;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::sync::mpsc as tokio_mpsc;

use crate::model::*;
use crate::settings::{Settings, load_settings};

/// Cooperative cancellation flag shared between UI commands and workers.
#[derive(Debug, Clone)]
pub struct CancelFlag(pub Arc<AtomicBool>);
impl CancelFlag {
    pub fn new() -> Self {
        CancelFlag(Arc::new(AtomicBool::new(false)))
    }
    pub fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
    pub async fn sleep_or_cancel(&self, dur: Duration) -> bool {
        // returns true if cancelled during the sleep
        let steps = 10;
        let step = dur / steps.max(1);
        for _ in 0..steps {
            if self.is_cancelled() {
                return true;
            }
            tokio::time::sleep(step).await;
        }
        self.is_cancelled()
    }
}

/// Leaky-bucket rate limiter (bytes/sec). Rate 0 = unlimited.
/// Each `acquire(n)` reserves a future slot and sleeps until it.
#[derive(Debug)]
pub struct Limiter {
    rate_bps: Mutex<f64>,
    next_slot: Mutex<Instant>,
}

impl Limiter {
    pub fn new(rate_bps: u64) -> Arc<Self> {
        Arc::new(Limiter {
            rate_bps: Mutex::new(rate_bps as f64),
            next_slot: Mutex::new(Instant::now()),
        })
    }
    pub fn set_rate(&self, rate_bps: u64) {
        *self.rate_bps.lock().unwrap() = rate_bps as f64;
    }
    pub fn rate(&self) -> f64 {
        *self.rate_bps.lock().unwrap()
    }
    pub async fn acquire(&self, n: usize) {
        // Reserve in bounded steps with a bounded horizon. The old
        // version reserved one far-future slot per call: with many
        // parallel workers each holding a whole network slice, the
        // reservations piled up minutes ahead and throttled
        // downloads sat at 0 bytes (first write delayed by roughly
        // slice/rate * workers). Now a step is only reserved when
        // its slot starts within 250ms; otherwise we re-check
        // shortly, and large amounts are paid in <=250ms steps so
        // workers interleave fairly at the configured rate.
        let mut remaining = n;
        while remaining > 0 {
            let rate = self.rate();
            if rate <= 0.0 {
                return;
            }
            let step = remaining.min((rate * 0.25).max(8192.0) as usize).max(1);
            let wait = {
                let mut next = self.next_slot.lock().unwrap();
                let now = Instant::now();
                let start = (*next).max(now);
                if start.saturating_duration_since(now) > Duration::from_millis(250) {
                    None
                } else {
                    *next = start + Duration::from_secs_f64(step as f64 / rate);
                    Some(start.saturating_duration_since(now))
                }
            };
            match wait {
                Some(w) => {
                    if w > Duration::ZERO {
                        tokio::time::sleep(w).await;
                    }
                    remaining -= step;
                }
                None => tokio::time::sleep(Duration::from_millis(20)).await,
            }
        }
    }
}

/// Shared mutable snapshot reported to the UI every 250 ms.
#[derive(Debug, Clone, Default)]
pub struct Snapshot {
    pub downloaded: u64,
    pub uploaded: u64,
    pub total_size: u64,
    pub chunks: Vec<Chunk>,
    pub hls_done: Vec<usize>,
    pub peers: usize,
    pub seeds: usize,
    pub filename: String,
    pub final_url: String,
    pub supports_range: bool,
}

pub type SharedSnapshot = Arc<Mutex<Snapshot>>;

pub fn new_snapshot(item: &DownloadItem) -> SharedSnapshot {
    Arc::new(Mutex::new(Snapshot {
        downloaded: item.downloaded,
        uploaded: item.uploaded,
        total_size: item.total_size,
        chunks: item.chunks.clone(),
        hls_done: item.hls_done.clone(),
        peers: 0,
        seeds: 0,
        filename: item.filename.clone(),
        final_url: item.final_url.clone(),
        supports_range: item.supports_range,
    }))
}

pub type EventSender = std::sync::mpsc::Sender<EngineEvent>;

/// Spawn the periodic Progress reporter. Returns a stop flag holder.
pub fn spawn_reporter(
    events: EventSender,
    id: String,
    snap: SharedSnapshot,
) -> (tokio::task::JoinHandle<()>, Arc<AtomicBool>) {
    let stop = Arc::new(AtomicBool::new(false));
    let stop2 = stop.clone();
    let handle = tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_millis(250)).await;
            if stop2.load(Ordering::SeqCst) {
                break;
            }
            send_progress(&events, &id, &snap);
        }
    });
    (handle, stop)
}

pub fn send_progress(events: &EventSender, id: &str, snap: &SharedSnapshot) {
    let (
        downloaded,
        uploaded,
        total_size,
        chunks,
        hls_done,
        peers,
        seeds,
        filename,
        final_url,
        supports_range,
    ) = {
        let s = snap.lock().unwrap();
        (
            s.downloaded,
            s.uploaded,
            s.total_size,
            s.chunks.clone(),
            s.hls_done.clone(),
            s.peers,
            s.seeds,
            s.filename.clone(),
            s.final_url.clone(),
            s.supports_range,
        )
    };
    let _ = events.send(EngineEvent::Progress {
        id: id.to_string(),
        downloaded,
        uploaded,
        total_size,
        chunks,
        hls_done,
        peers,
        seeds,
        filename,
        final_url,
        supports_range,
    });
}

pub fn build_client(settings: &Settings) -> reqwest::Client {
    let mut b = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(30))
        .redirect(reqwest::redirect::Policy::limited(10))
        .danger_accept_invalid_certs(settings.ignore_tls_errors);
    if settings.proxy_enabled && !settings.proxy_url.trim().is_empty() {
        if let Ok(proxy) = reqwest::Proxy::all(settings.proxy_url.trim()) {
            b = b.proxy(proxy);
        }
    }
    b.build().unwrap_or_else(|_| reqwest::Client::new())
}

/// Apply per-item request options to a request builder.
pub fn apply_opts(
    req: reqwest::RequestBuilder,
    item: &DownloadItem,
    default_ua: &str,
) -> reqwest::RequestBuilder {
    let mut req = req;
    let ua = if !item.opts.user_agent.trim().is_empty() {
        item.opts.user_agent.trim().to_string()
    } else if !default_ua.trim().is_empty() {
        default_ua.trim().to_string()
    } else {
        "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0 Safari/537.36 Diffract/1.0".to_string()
    };
    req = req.header(reqwest::header::USER_AGENT, ua);
    if !item.opts.referer.trim().is_empty() {
        req = req.header(reqwest::header::REFERER, item.opts.referer.trim());
    }
    if !item.opts.cookies.trim().is_empty() {
        req = req.header(reqwest::header::COOKIE, item.opts.cookies.trim());
    }
    for (k, v) in item.opts.header_lines() {
        if let (Ok(name), Ok(val)) = (
            reqwest::header::HeaderName::from_bytes(k.as_bytes()),
            reqwest::header::HeaderValue::from_str(&v),
        ) {
            req = req.header(name, val);
        }
    }
    if !item.opts.username.is_empty() {
        req = req.basic_auth(&item.opts.username, Some(&item.opts.password));
    }
    req
}

/// Positional write-all (safe for shared handles across workers).
pub fn write_all_at(file: &std::fs::File, offset: u64, mut buf: &[u8]) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::FileExt;
        let mut off = offset;
        while !buf.is_empty() {
            let n = file.seek_write(buf, off)?;
            if n == 0 {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::WriteZero,
                    "seek_write wrote 0 bytes",
                ));
            }
            off += n as u64;
            buf = &buf[n..];
        }
        Ok(())
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::FileExt;
        file.write_all_at(buf, offset)
    }
    #[cfg(not(any(windows, unix)))]
    {
        let _ = (file, offset, buf);
        Ok(())
    }
}

/// Positional read filling as much of `buf` as possible; returns bytes read.
pub fn read_exact_at(file: &std::fs::File, buf: &mut [u8], offset: u64) -> usize {
    let mut done = 0usize;
    #[cfg(windows)]
    {
        use std::os::windows::fs::FileExt;
        while done < buf.len() {
            match file.seek_read(&mut buf[done..], offset + done as u64) {
                Ok(0) => break,
                Ok(n) => done += n,
                Err(_) => break,
            }
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::FileExt;
        while done < buf.len() {
            match file.read_at(&mut buf[done..], offset + done as u64) {
                Ok(0) => break,
                Ok(n) => done += n,
                Err(_) => break,
            }
        }
    }
    #[cfg(not(any(windows, unix)))]
    {
        let _ = (file, buf, offset);
    }
    done
}

/// Resolve a completion target honoring the auto-rename-conflicts setting.
pub fn unique_final_path(final_path: &Path, auto_rename: bool) -> PathBuf {
    if !final_path.exists() || !auto_rename {
        return final_path.to_path_buf();
    }
    let parent = final_path.parent().unwrap_or(Path::new("."));
    let stem = final_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("download")
        .to_string();
    let ext = final_path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_string();
    for i in 1..10_000u32 {
        let name = if ext.is_empty() {
            format!("{stem} ({i})")
        } else {
            format!("{stem} ({i}).{ext}")
        };
        let cand = parent.join(name);
        if !cand.exists() {
            return cand;
        }
    }
    final_path.to_path_buf()
}

pub fn hash_file(path: &Path, algo: &str) -> Result<String, String> {
    use std::io::Read;
    let mut f = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut buf = vec![0u8; 1 << 20];
    match algo.to_ascii_lowercase().as_str() {
        "md5" => {
            use md5::{Digest, Md5};
            let mut h = Md5::new();
            loop {
                let n = f.read(&mut buf).map_err(|e| e.to_string())?;
                if n == 0 {
                    break;
                }
                h.update(&buf[..n]);
            }
            Ok(format!("{:x}", h.finalize()))
        }
        "sha1" => {
            use sha1::{Digest, Sha1};
            let mut h = Sha1::new();
            loop {
                let n = f.read(&mut buf).map_err(|e| e.to_string())?;
                if n == 0 {
                    break;
                }
                h.update(&buf[..n]);
            }
            Ok(format!("{:x}", h.finalize()))
        }
        _ => {
            use sha2::{Digest, Sha256};
            let mut h = Sha256::new();
            loop {
                let n = f.read(&mut buf).map_err(|e| e.to_string())?;
                if n == 0 {
                    break;
                }
                h.update(&buf[..n]);
            }
            Ok(format!("{:x}", h.finalize()))
        }
    }
}

pub fn verify_checksum(path: &Path, checksum: &Option<(String, String)>) -> Result<(), String> {
    if let Some((algo, expected)) = checksum {
        let expected = expected.trim().to_ascii_lowercase();
        if expected.is_empty() {
            return Ok(());
        }
        let got = hash_file(path, algo)?;
        if got != expected {
            return Err(format!(
                "Checksum mismatch ({algo}): expected {expected}, got {got}"
            ));
        }
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunOutcome {
    Completed,
    Paused,
    Failed,
}

/// Shared engine state (limiters + concurrency gate).
#[derive(Debug)]
pub struct EngineShared {
    pub global_down: Arc<Limiter>,
    pub global_up: Arc<Limiter>,
    simultaneous: Mutex<usize>,
    /// Live per-item limiters (id → (down, up)) so the UI can change a
    /// running download's speed limit without restarting it.
    live_limiters: Mutex<std::collections::HashMap<String, (Arc<Limiter>, Arc<Limiter>)>>,
    /// Live torrent modes (id → atomic mode) for context-menu
    /// Upload-only / Download-only toggles without restarting.
    torrent_modes: Mutex<std::collections::HashMap<String, Arc<std::sync::atomic::AtomicU8>>>,
}

impl EngineShared {
    pub fn new(settings: &Settings) -> Arc<Self> {
        let n = settings.simultaneous_downloads.max(1);
        Arc::new(EngineShared {
            global_down: Limiter::new(settings.global_speed_limit),
            global_up: Limiter::new(settings.global_upload_limit),
            simultaneous: Mutex::new(n),
            live_limiters: Mutex::new(std::collections::HashMap::new()),
            torrent_modes: Mutex::new(std::collections::HashMap::new()),
        })
    }
    pub fn set_simultaneous(&self, n: usize) {
        *self.simultaneous.lock().unwrap() = n.max(1);
    }
    pub fn simultaneous(&self) -> usize {
        *self.simultaneous.lock().unwrap()
    }
    /// Get-or-create the live down limiter for an item (hot-swappable rate).
    pub fn down_limiter(&self, id: &str, rate_bps: u64) -> Arc<Limiter> {
        let mut map = self.live_limiters.lock().unwrap();
        map.entry(id.to_string())
            .or_insert_with(|| (Limiter::new(rate_bps), Limiter::new(0)))
            .0
            .clone()
    }
    pub fn up_limiter(&self, id: &str, rate_bps: u64) -> Arc<Limiter> {
        let mut map = self.live_limiters.lock().unwrap();
        map.entry(id.to_string())
            .or_insert_with(|| (Limiter::new(0), Limiter::new(rate_bps)))
            .1
            .clone()
    }
    pub fn set_item_limits(&self, id: &str, down_bps: u64, up_bps: u64) {
        let map = self.live_limiters.lock().unwrap();
        if let Some((d, u)) = map.get(id) {
            d.set_rate(down_bps);
            u.set_rate(up_bps);
        }
    }
    pub fn unregister_item(&self, id: &str) {
        self.live_limiters.lock().unwrap().remove(id);
    }
    /// Register (or fetch) the live torrent-mode cell for an item.
    pub fn torrent_mode_cell(&self, id: &str, initial: u8) -> Arc<std::sync::atomic::AtomicU8> {
        let mut map = self.torrent_modes.lock().unwrap();
        map.entry(id.to_string())
            .or_insert_with(|| Arc::new(std::sync::atomic::AtomicU8::new(initial)))
            .clone()
    }
    pub fn set_torrent_mode(&self, id: &str, mode: u8) {
        if let Some(cell) = self.torrent_modes.lock().unwrap().get(id) {
            cell.store(mode.min(2), Ordering::SeqCst);
        }
    }
    pub fn unregister_torrent_mode(&self, id: &str) {
        self.torrent_modes.lock().unwrap().remove(id);
    }
}

struct ActiveTask {
    cancel: CancelFlag,
    #[allow(dead_code)]
    handle: tokio::task::JoinHandle<()>,
}

/// The engine loop task. Owns the command receiver and dispatches downloads.
pub async fn run_engine_loop(
    mut cmd_rx: tokio_mpsc::Receiver<EngineCmd>,
    events: EventSender,
    shared: Arc<EngineShared>,
) {
    let mut pending: Vec<DownloadItem> = Vec::new();
    let mut active: HashMap<String, ActiveTask> = HashMap::new();

    loop {
        // Reap finished tasks (non-blocking sweep each iteration).
        let finished_ids: Vec<String> = active
            .iter()
            .filter(|(_, t)| t.handle.is_finished())
            .map(|(id, _)| id.clone())
            .collect();
        for id in &finished_ids {
            active.remove(id);
        }
        if !finished_ids.is_empty() {
            pump(&mut pending, &mut active, &events, &shared);
        }

        let cmd = tokio::select! {
            maybe = cmd_rx.recv() => match maybe {
                Some(c) => c,
                None => break,
            },
            _ = tokio::time::sleep(Duration::from_millis(200)) => continue,
        };

        match cmd {
            EngineCmd::Start { item } => {
                if active.contains_key(&item.id) || pending.iter().any(|p| p.id == item.id) {
                    continue;
                }
                pending.push(item);
                pump(&mut pending, &mut active, &events, &shared);
            }
            EngineCmd::Pause { id } => {
                pending.retain(|p| p.id != id);
                if let Some(t) = active.get(&id) {
                    t.cancel.cancel();
                }
                let _ = events.send(EngineEvent::StatusChanged {
                    id: id.clone(),
                    status: DlStatus::Paused,
                    error: String::new(),
                });
            }
            EngineCmd::Cancel { id } => {
                pending.retain(|p| p.id != id);
                if let Some(t) = active.get(&id) {
                    t.cancel.cancel();
                }
            }
            EngineCmd::SetItemLimits {
                id,
                down_bps,
                up_bps,
            } => {
                shared.set_item_limits(&id, down_bps, up_bps);
            }
            EngineCmd::SetTorrentMode { id, mode } => {
                shared.set_torrent_mode(&id, mode);
            }
        }
        pump(&mut pending, &mut active, &events, &shared);
    }
    for (_, t) in active.iter() {
        t.cancel.cancel();
    }
    for (_, t) in active {
        let _ = t.handle.await;
    }
}

fn pump(
    pending: &mut Vec<DownloadItem>,
    active: &mut HashMap<String, ActiveTask>,
    events: &EventSender,
    shared: &Arc<EngineShared>,
) {
    let max = shared.simultaneous();
    while active.len() < max && !pending.is_empty() {
        // Highest priority first, then oldest.
        pending.sort_by(|a, b| {
            b.priority
                .cmp(&a.priority)
                .then_with(|| a.added_at.cmp(&b.added_at))
        });
        let item = pending.remove(0);
        let cancel = CancelFlag::new();
        let task = spawn_download(item, cancel.clone(), events.clone(), shared.clone());
        active.insert(
            task.0,
            ActiveTask {
                cancel,
                handle: task.1,
            },
        );
    }
}

fn spawn_download(
    item: DownloadItem,
    cancel: CancelFlag,
    events: EventSender,
    shared: Arc<EngineShared>,
) -> (String, tokio::task::JoinHandle<()>) {
    let id = item.id.clone();
    let handle = tokio::spawn(async move {
        let _ = run_dispatch(item, cancel, events, shared).await;
    });
    (id, handle)
}

/// Run one download to completion/pause/failure and emit terminal events.
/// Used both by the queue loop and by the headless CLI.
pub async fn run_dispatch(
    item: DownloadItem,
    cancel: CancelFlag,
    events: EventSender,
    shared: Arc<EngineShared>,
) -> RunOutcome {
    let id = item.id.clone();
    let settings = load_settings();
    let _ = events.send(EngineEvent::StatusChanged {
        id: id.clone(),
        status: match item.kind {
            SourceKind::Torrent | SourceKind::Magnet => DlStatus::Checking,
            _ => DlStatus::Probing,
        },
        error: String::new(),
    });
    let outcome = match item.kind {
        SourceKind::Http => {
            http::run_http(item.clone(), &settings, &cancel, &events, &shared).await
        }
        SourceKind::Ftp => ftp::run_ftp(item.clone(), &settings, &cancel, &events, &shared).await,
        SourceKind::Hls => hls::run_hls(item.clone(), &settings, &cancel, &events, &shared).await,
        SourceKind::Torrent | SourceKind::Magnet => {
            torrent::run_torrent(item.clone(), &settings, &cancel, &events, &shared).await
        }
        SourceKind::YtDlp => {
            ytdlp::run_ytdlp(item.clone(), &settings, &cancel, &events, &shared).await
        }
    };
    match outcome {
        RunOutcome::Completed => {
            shared.unregister_item(&id);
            let _ = events.send(EngineEvent::Finished { id: id.clone() });
        }
        RunOutcome::Failed => {
            let _ = events.send(EngineEvent::StatusChanged {
                id: id.clone(),
                status: DlStatus::Failed,
                error: "Download failed (see log)".to_string(),
            });
        }
        RunOutcome::Paused => {
            let _ = events.send(EngineEvent::StatusChanged {
                id: id.clone(),
                status: DlStatus::Paused,
                error: String::new(),
            });
        }
    }
    outcome
}
