//! Plain FTP downloader (passive mode, REST resume, retry with backoff).
//! FDM-compatible behaviour: multiple mirrors are tried in order.

use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

use crate::engine::*;
use crate::model::*;
use crate::settings::Settings;

struct FtpUrl {
    host: String,
    port: u16,
    user: String,
    pass: String,
    path: String,
}

fn parse_ftp_url(url: &str) -> Option<FtpUrl> {
    let rest = url.strip_prefix("ftp://").or_else(|| url.strip_prefix("FTP://"))?;
    let (authority, path) = match rest.find('/') {
        Some(i) => (&rest[..i], rest[i..].to_string()),
        None => (rest, "/".to_string()),
    };
    let (userinfo, hostport) = match authority.rfind('@') {
        Some(i) => (Some(&authority[..i]), &authority[i + 1..]),
        None => (None, authority),
    };
    let (user, pass) = match userinfo {
        Some(ui) => {
            let (u, p) = match ui.split_once(':') {
                Some((u, p)) => (u.to_string(), p.to_string()),
                None => (ui.to_string(), String::new()),
            };
            (crate::util::percent_decode(&u), crate::util::percent_decode(&p))
        }
        None => ("anonymous".to_string(), "diffract@".to_string()),
    };
    let (host, port) = match hostport.rsplit_once(':') {
        Some((h, p)) if p.chars().all(|c| c.is_ascii_digit()) && !p.is_empty() => {
            (h.to_string(), p.parse().unwrap_or(21))
        }
        _ => (hostport.to_string(), 21),
    };
    Some(FtpUrl {
        host,
        port,
        user,
        pass,
        path: crate::util::percent_decode(&path),
    })
}

struct FtpConn {
    stream: TcpStream,
    buf: Vec<u8>,
}

impl FtpConn {
    async fn connect(u: &FtpUrl) -> Result<Self, String> {
        let mut stream = tokio::time::timeout(
            Duration::from_secs(30),
            TcpStream::connect((u.host.as_str(), u.port)),
        )
        .await
        .map_err(|_| "FTP connect timed out".to_string())?
        .map_err(|e| format!("FTP connect failed: {e}"))?;
        let mut conn = FtpConn { stream: {
            let _ = &mut stream;
            stream
        }, buf: Vec::new() };
        conn.read_reply().await?; // greeting 220
        conn.cmd(&format!("USER {}", u.user)).await?;
        conn.cmd(&format!("PASS {}", u.pass)).await?;
        conn.cmd("TYPE I").await?;
        Ok(conn)
    }

    async fn fill(&mut self) -> Result<usize, String> {
        let mut tmp = [0u8; 8192];
        let n = tokio::time::timeout(Duration::from_secs(60), self.stream.read(&mut tmp))
            .await
            .map_err(|_| "FTP read timed out".to_string())?
            .map_err(|e| e.to_string())?;
        self.buf.extend_from_slice(&tmp[..n]);
        Ok(n)
    }

    async fn read_reply(&mut self) -> Result<(u16, String), String> {
        // Accumulate until a final `NNN ` line (handle multiline `NNN-`).
        let mut text = String::new();
        loop {
            // need a full line
            loop {
                if let Some(pos) = self.buf.iter().position(|b| *b == b'\n') {
                    let line: Vec<u8> = self.buf.drain(..=pos).collect();
                    text.push_str(&String::from_utf8_lossy(&line));
                    break;
                }
                if self.fill().await? == 0 {
                    return Err("FTP connection closed".to_string());
                }
            }
            let last_line = text.lines().last().unwrap_or("");
            if last_line.len() >= 4 {
                let code_s = &last_line[..3];
                let sep = last_line.as_bytes()[3];
                if sep == b' ' {
                    if let Ok(code) = code_s.parse::<u16>() {
                        return Ok((code, text));
                    }
                }
            }
        }
    }

    async fn cmd(&mut self, c: &str) -> Result<(u16, String), String> {
        self.stream
            .write_all(format!("{c}\r\n").as_bytes())
            .await
            .map_err(|e| e.to_string())?;
        self.read_reply().await
    }

    async fn pasv(&mut self) -> Result<(String, u16), String> {
        let (code, text) = self.cmd("PASV").await?;
        if code != 227 {
            return Err(format!("PASV refused ({code})"));
        }
        // (h1,h2,h3,h4,p1,p2)
        let start = text.find('(').ok_or("bad PASV reply")?;
        let end = text[start..].find(')').ok_or("bad PASV reply")? + start;
        let nums: Vec<u16> = text[start + 1..end]
            .split(',')
            .filter_map(|s| s.trim().parse().ok())
            .collect();
        if nums.len() != 6 {
            return Err("bad PASV reply".to_string());
        }
        let host = format!("{}.{}.{}.{}", nums[0], nums[1], nums[2], nums[3]);
        let port = nums[4] * 256 + nums[5];
        Ok((host, port))
    }
}

pub async fn run_ftp(
    mut item: DownloadItem,
    _settings: &Settings,
    cancel: &CancelFlag,
    events: &EventSender,
    shared: &Arc<EngineShared>,
) -> RunOutcome {
    use std::sync::atomic::Ordering;
    let _ = std::fs::create_dir_all(&item.folder);
    let snap = new_snapshot(&item);
    let (reporter, stop) = spawn_reporter(events.clone(), item.id.clone(), snap.clone());
    let result = run_ftp_inner(&mut item, cancel, events, shared, &snap).await;
    send_progress(events, &item.id, &snap);
    stop.store(true, Ordering::SeqCst);
    let _ = reporter.await;
    result
}

async fn run_ftp_inner(
    item: &mut DownloadItem,
    cancel: &CancelFlag,
    events: &EventSender,
    shared: &Arc<EngineShared>,
    snap: &SharedSnapshot,
) -> RunOutcome {
    let part_path = item.part_path();
    let per_item_limiter = shared.down_limiter(&item.id, item.speed_limit);
    let urls = item.all_urls();
    let _ = events.send(EngineEvent::StatusChanged {
        id: item.id.clone(),
        status: DlStatus::Downloading,
        error: String::new(),
    });

    let mut attempt: u32 = 0;
    loop {
        if cancel.is_cancelled() {
            return RunOutcome::Paused;
        }
        let url_str = urls[(attempt as usize) % urls.len().max(1)].clone();
        let Some(u) = parse_ftp_url(&url_str) else {
            let _ = events.send(EngineEvent::Failed {
                id: item.id.clone(),
                error: "Invalid FTP URL".to_string(),
            });
            return RunOutcome::Failed;
        };
        match try_download(item, &u, cancel, events, shared, snap, &per_item_limiter, &part_path).await
        {
            Ok(TryOutcome::Done) => {
                // rename .part -> final
                let desired = item.final_path();
                let target = unique_final_path(&desired, true);
                if target != desired {
                    item.filename = target
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or(&item.filename)
                        .to_string();
                }
                match std::fs::rename(&part_path, &target) {
                    Ok(()) => return RunOutcome::Completed,
                    Err(e) => {
                        let _ = events.send(EngineEvent::Failed {
                            id: item.id.clone(),
                            error: format!("Cannot move finished file: {e}"),
                        });
                        return RunOutcome::Failed;
                    }
                }
            }
            Ok(TryOutcome::Paused) => return RunOutcome::Paused,
            Err(e) => {
                attempt += 1;
                if attempt > 5 {
                    let _ = events.send(EngineEvent::Failed {
                        id: item.id.clone(),
                        error: e,
                    });
                    return RunOutcome::Failed;
                }
                let _ = events.send(EngineEvent::Log {
                    id: item.id.clone(),
                    line: format!("FTP retry {attempt}: {e}"),
                });
                if cancel
                    .sleep_or_cancel(Duration::from_secs((1 << attempt.min(4)).min(16)))
                    .await
                {
                    return RunOutcome::Paused;
                }
            }
        }
    }
}

enum TryOutcome {
    Done,
    Paused,
}

async fn try_download(
    item: &mut DownloadItem,
    u: &FtpUrl,
    cancel: &CancelFlag,
    events: &EventSender,
    shared: &Arc<EngineShared>,
    snap: &SharedSnapshot,
    per_item_limiter: &Arc<Limiter>,
    part_path: &std::path::Path,
) -> Result<TryOutcome, String> {
    let mut ctl = FtpConn::connect(u).await?;

    // SIZE (best effort)
    if item.total_size == 0 {
        let (code, text) = ctl.cmd(&format!("SIZE {}", u.path)).await?;
        if code == 213 {
            if let Some(n) = text.split_whitespace().nth(1).and_then(|s| s.parse::<u64>().ok()) {
                item.total_size = n;
                snap.lock().unwrap().total_size = n;
            }
        }
    }

    let existing = std::fs::metadata(part_path).map(|m| m.len()).unwrap_or(0);
    let mut offset = existing;
    if existing > 0 {
        let (code, _) = ctl.cmd(&format!("REST {existing}")).await?;
        if code != 350 {
            offset = 0;
        }
    }

    let (host, port) = ctl.pasv().await?;
    let mut data = tokio::time::timeout(
        Duration::from_secs(30),
        TcpStream::connect((host.as_str(), port)),
    )
    .await
    .map_err(|_| "FTP data connect timed out".to_string())?
    .map_err(|e| format!("FTP data connect failed: {e}"))?;
    let (code, _) = ctl.cmd(&format!("RETR {}", u.path)).await?;
    if code != 150 && code != 125 {
        return Err(format!("RETR refused ({code})"));
    }
    let file = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .open(part_path)
        .map_err(|e| e.to_string())?;
    if offset == 0 {
        let _ = file.set_len(0);
    }
    let file = std::sync::Arc::new(file);

    let mut buf = vec![0u8; 256 * 1024];
    loop {
        if cancel.is_cancelled() {
            let _ = ctl.cmd("ABOR").await;
            return Ok(TryOutcome::Paused);
        }
        let n = data.read(&mut buf).await.map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        shared.global_down.acquire(n).await;
        per_item_limiter.acquire(n).await;
        write_all_at(&file, offset, &buf[..n]).map_err(|e| e.to_string())?;
        offset += n as u64;
        {
            let mut s = snap.lock().unwrap();
            s.downloaded = offset;
            s.supports_range = true;
            s.chunks = vec![Chunk {
                start: 0,
                end: if item.total_size > 0 { item.total_size } else { offset },
                done: offset,
                complete: item.total_size > 0 && offset >= item.total_size,
            }];
        }
        let _ = events;
    }
    let _ = ctl.read_reply().await; // 226
    let _ = ctl.cmd("QUIT").await;
    if item.total_size == 0 {
        item.total_size = offset;
        snap.lock().unwrap().total_size = offset;
    }
    if item.total_size > 0 && offset < item.total_size {
        return Err("FTP stream ended early".to_string());
    }
    Ok(TryOutcome::Done)
}
