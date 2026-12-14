//! Localhost bridge server (127.0.0.1 only):
//! - browser-extension capture (`POST /capture`, `POST /add`)
//! - single-instance forwarding (`GET /add?url=…` from a second launch)
//! - scripting (`GET /downloads`, `GET /speed`, `POST /command`)
//! Also provides the synchronous client helpers the CLI uses to talk to a
//! running GUI instance.

use std::io::{Read, Write};
use std::net::TcpStream as StdTcpStream;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

#[derive(Debug, Clone, Default)]
pub struct AddRequest {
    pub url: String,
    pub filename: String,
    pub folder: String,
    pub category: String,
    pub tags: Vec<String>,
    pub comment: String,
    pub mirrors: Vec<String>,
    pub auto_start: bool,
    pub connections: usize,
    pub speed_limit: u64,
    pub priority: i32,
    pub username: String,
    pub password: String,
    pub user_agent: String,
    pub referer: String,
    pub cookies: String,
    pub extra_headers: String,
    pub checksum: Option<(String, String)>,
    /// Full magnet URI when adding a torrent by magnet link.
    pub magnet: String,
    /// Local .torrent file path (CLI / second-instance forwarding).
    pub torrent_file: String,
    /// Size hint in bytes when the source knows it (browser extension
    /// `fileSize`); 0 = unknown. Used by capture-rule size gates.
    pub size: u64,
    /// True when the user explicitly asked for this download
    /// (extension context menu, CLI, dialog): capture rules route it
    /// but never filter it out.
    pub explicit: bool,
    /// Origin tag: "browser", "clipboard", "cli", "gui", "" = unknown.
    pub source: String,
    /// Force yt-dlp extraction (CLI --yt-dlp / bridge ytDlp:true).
    pub force_ytdlp: bool,
}

#[derive(Debug, Clone)]
pub enum BridgeEvent {
    Add(AddRequest),
    Command { action: String, id: String },
    Raise,
}

#[derive(Debug, Clone, Default)]
pub struct DownloadSummary {
    pub id: String,
    pub name: String,
    pub status: String,
    pub progress: f64,
    pub speed_bps: f64,
    pub size: u64,
    pub downloaded: u64,
}

#[derive(Debug, Clone, Default)]
pub struct BridgeShared {
    pub downloads: Vec<DownloadSummary>,
    pub down_bps: f64,
    pub up_bps: f64,
    pub active: usize,
    /// Capture settings published by the GUI (see
    /// `App::update_tray_and_bridge`) so `/capture` can apply
    /// website/size/storage rules before answering the extension:
    /// the browser download is only cancelled when we say captured.
    pub capture_enabled: bool,
    pub capture_rules: Vec<crate::settings::CaptureRule>,
}

pub type SharedBridge = Arc<Mutex<BridgeShared>>;

fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

fn summaries_json(shared: &BridgeShared) -> String {
    let mut items = String::from("[");
    for (i, d) in shared.downloads.iter().enumerate() {
        if i > 0 {
            items.push(',');
        }
        items.push_str(&format!(
            "{{\"id\":\"{}\",\"name\":\"{}\",\"status\":\"{}\",\"progress\":{:.4},\"speed_bps\":{:.0},\"size\":{},\"downloaded\":{}}}",
            json_escape(&d.id),
            json_escape(&d.name),
            json_escape(&d.status),
            d.progress,
            d.speed_bps,
            d.size,
            d.downloaded
        ));
    }
    items.push(']');
    items
}

fn opt_str(v: &serde_json::Value, key: &str) -> String {
    v.get(key)
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string()
}

fn opt_str_list(v: &serde_json::Value, key: &str) -> Vec<String> {
    match v.get(key) {
        Some(serde_json::Value::Array(a)) => a
            .iter()
            .filter_map(|x| x.as_str().map(|s| s.to_string()))
            .collect(),
        Some(serde_json::Value::String(s)) => s
            .split(',')
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty())
            .collect(),
        _ => Vec::new(),
    }
}

fn add_from_json(body: &serde_json::Value) -> AddRequest {
    // Browser extensions often nest fields under "download".
    let nested = body
        .get("download")
        .cloned()
        .unwrap_or(serde_json::Value::Null);
    let pick = |key: &str| -> serde_json::Value {
        if body.get(key).is_some() {
            body.get(key).cloned().unwrap()
        } else {
            nested.get(key).cloned().unwrap_or(serde_json::Value::Null)
        }
    };
    let get_s = |key: &str| pick(key).as_str().unwrap_or("").to_string();
    let get_u = |key: &str| -> u64 {
        let v = pick(key);
        v.as_u64()
            .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
            .unwrap_or(0)
    };
    let mut req = AddRequest {
        url: get_s("url"),
        filename: get_s("filename"),
        folder: get_s("folder").if_empty(get_s("path")),
        category: get_s("category"),
        tags: {
            let t = opt_str_list(&pick("tags").clone(), "");
            // opt_str_list above expects an object; handle arrays directly:
            let _ = t;
            match pick("tags") {
                serde_json::Value::Array(a) => a
                    .iter()
                    .filter_map(|x| x.as_str().map(|s| s.to_string()))
                    .collect(),
                serde_json::Value::String(s) => s
                    .split(',')
                    .map(|t| t.trim().to_string())
                    .filter(|t| !t.is_empty())
                    .collect(),
                _ => Vec::new(),
            }
        },
        comment: get_s("comment"),
        mirrors: match pick("mirrors") {
            serde_json::Value::Array(a) => a
                .iter()
                .filter_map(|x| x.as_str().map(|s| s.to_string()))
                .collect(),
            _ => Vec::new(),
        },
        auto_start: pick("autoStart")
            .as_bool()
            .or_else(|| pick("auto_start").as_bool())
            .unwrap_or(true),
        connections: get_u("connections") as usize,
        speed_limit: get_u("speedLimitBPS")
            .max(get_u("speed_limit"))
            .max(get_u("speedLimit")),
        priority: pick("priority").as_i64().unwrap_or(0) as i32,
        username: {
            let u = get_s("username");
            if !u.is_empty() { u } else { get_s("user") }
        },
        password: get_s("password"),
        user_agent: {
            let u = get_s("userAgent");
            if !u.is_empty() {
                u
            } else {
                get_s("user_agent")
            }
        },
        referer: get_s("referer"),
        cookies: get_s("cookies").if_empty(get_s("cookie")),
        extra_headers: get_s("headers")
            .if_empty(get_s("extraHeaders"))
            .if_empty(get_s("extra_headers")),
        checksum: None,
        magnet: get_s("magnet"),
        torrent_file: get_s("torrentFile").if_empty(get_s("torrent_file")),
        size: get_u("size").max(get_u("fileSize")).max(get_u("totalSize")),
        explicit: pick("explicit").as_bool().unwrap_or(false),
        source: get_s("source"),
        force_ytdlp: pick("ytDlp").as_bool().or_else(|| pick("forceYtdlp").as_bool()).or_else(|| pick("siteVideo").as_bool()).unwrap_or(false),
    };
    if let Some(algo) = ["checksumAlgo", "checksum_algo"].iter().find_map(|k| {
        nested
            .get(*k)
            .or_else(|| body.get(*k))
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
    }) {
        let val = ["checksum", "checksumValue", "checksum_value"]
            .iter()
            .find_map(|k| {
                nested
                    .get(*k)
                    .or_else(|| body.get(*k))
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
            })
            .unwrap_or("");
        if !val.is_empty() {
            req.checksum = Some((algo.to_string(), val.to_string()));
        }
    }
    if req.url.is_empty() && !req.magnet.is_empty() {
        req.url = req.magnet.clone();
    }
    req
}

trait IfEmpty {
    fn if_empty(self, alt: String) -> String;
}
impl IfEmpty for String {
    fn if_empty(self, alt: String) -> String {
        if self.is_empty() { alt } else { self }
    }
}

fn add_from_query(q: &serde_json::Value) -> AddRequest {
    // q is a synthetic object built from the query string.
    add_from_json(q)
}

async fn respond(stream: &mut tokio::net::TcpStream, status: &str, payload: String) {
    let resp = format!(
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nAccess-Control-Allow-Origin: *\r\nAccess-Control-Allow-Methods: GET, POST, OPTIONS\r\nAccess-Control-Allow-Headers: Content-Type\r\nConnection: close\r\n\r\n{}",
        payload.len(),
        payload
    );
    let _ = stream.write_all(resp.as_bytes()).await;
    let _ = stream.shutdown().await;
}

/// Best-effort size probe for capture-rule size gates when the
/// browser has not reported a size yet. HEAD first, then a 1-byte
/// ranged GET. Any failure yields 0 ("unknown"), which the size
/// gate treats as a pass so a download is never lost to a slow probe.
async fn probe_size(req: &AddRequest) -> u64 {
    let url = if req.url.is_empty() {
        &req.magnet
    } else {
        &req.url
    };
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return 0;
    }
    let client = match reqwest::Client::builder()
        .timeout(Duration::from_secs(4))
        .redirect(reqwest::redirect::Policy::limited(5))
        .build()
    {
        Ok(c) => c,
        Err(_) => return 0,
    };
    let mut head = client.head(url);
    if !req.cookies.trim().is_empty() {
        head = head.header(reqwest::header::COOKIE, req.cookies.trim());
    }
    if !req.referer.trim().is_empty() {
        head = head.header(reqwest::header::REFERER, req.referer.trim());
    }
    if let Ok(resp) = head.send().await {
        if let Some(n) = resp.content_length() {
            if n > 0 {
                return n;
            }
        }
    }
    let mut get = client.get(url);
    if !req.cookies.trim().is_empty() {
        get = get.header(reqwest::header::COOKIE, req.cookies.trim());
    }
    if let Ok(resp) = get.header(reqwest::header::RANGE, "bytes=0-0").send().await {
        if let Some(cr) = resp.headers().get(reqwest::header::CONTENT_RANGE) {
            if let Ok(s) = cr.to_str() {
                if let Some(total) = s.rsplit('/').next() {
                    if let Ok(n) = total.trim().parse::<u64>() {
                        return n;
                    }
                }
            }
        }
        if let Some(n) = resp.content_length() {
            // A full 200 answer: length is the size (body is dropped).
            if resp.status().is_success() {
                return n;
            }
        }
    }
    0
}

fn rules_json(shared: &BridgeShared) -> String {
    let mut out = String::from("{\"capture_enabled\":");
    out.push_str(if shared.capture_enabled {
        "true"
    } else {
        "false"
    });
    out.push_str(",\"rules\":[");
    for (i, r) in shared.capture_rules.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push_str(&format!(
            "{{\"enabled\":{},\"name\":\"{}\",\"site\":\"{}\",\"min_size_mb\":{},\"max_size_mb\":{},\"extensions\":\"{}\",\"folder\":\"{}\",\"category\":\"{}\"}}",
            r.enabled,
            json_escape(&r.label()),
            json_escape(&r.site),
            r.min_size_mb,
            r.max_size_mb,
            json_escape(&r.extensions),
            json_escape(&r.folder),
            json_escape(&r.category)
        ));
    }
    out.push_str("]}");
    out
}

async fn handle_conn(
    mut stream: tokio::net::TcpStream,
    tx: std::sync::mpsc::Sender<BridgeEvent>,
    shared: SharedBridge,
) {
    // Read headers (cap 64 KiB), then content-length body (cap 1 MiB).
    let mut buf: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 4096];
    let mut header_end: Option<usize> = None;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while header_end.is_none() {
        match tokio::time::timeout_at(deadline, stream.read(&mut chunk)).await {
            Ok(Ok(0)) | Ok(Ok(_)) if buf.len() > 64 * 1024 => break,
            Ok(Ok(n)) => {
                buf.extend_from_slice(&chunk[..n]);
                if let Some(pos) = find_subslice(&buf, b"\r\n\r\n") {
                    header_end = Some(pos + 4);
                }
            }
            _ => break,
        }
        if buf.len() > 64 * 1024 {
            break;
        }
    }
    let Some(hend) = header_end else {
        return;
    };
    let head = String::from_utf8_lossy(&buf[..hend]).into_owned();
    let mut lines = head.lines();
    let request_line = lines.next().unwrap_or("").to_string();
    let mut content_length: usize = 0;
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            if k.trim().eq_ignore_ascii_case("content-length") {
                content_length = v.trim().parse().unwrap_or(0);
            }
        }
    }
    content_length = content_length.min(1024 * 1024);
    let mut body: Vec<u8> = buf.split_off(hend);
    while body.len() < content_length {
        match tokio::time::timeout(Duration::from_secs(5), stream.read(&mut chunk)).await {
            Ok(Ok(0)) => break,
            Ok(Ok(n)) => body.extend_from_slice(&chunk[..n]),
            _ => break,
        }
    }
    let body_text = String::from_utf8_lossy(&body[..content_length.min(body.len())]).into_owned();

    let parts: Vec<&str> = request_line.split_whitespace().collect();
    let method = parts.first().copied().unwrap_or("GET");
    let target = parts.get(1).copied().unwrap_or("/");
    let (path, query) = match target.split_once('?') {
        Some((p, q)) => (p.to_string(), q.to_string()),
        None => (target.to_string(), String::new()),
    };

    if method == "OPTIONS" {
        respond(&mut stream, "204 No Content", String::new()).await;
        return;
    }

    match (method, path.as_str()) {
        ("GET", "/ping") => {
            respond(
                &mut stream,
                "200 OK",
                format!(
                    "{{\"app\":\"Diffract\",\"version\":\"{}\",\"pid\":{}}}",
                    env!("CARGO_PKG_VERSION"),
                    std::process::id()
                ),
            )
            .await;
        }
        ("GET", "/rules") => {
            let text = {
                let s = shared.lock().unwrap();
                rules_json(&s)
            };
            respond(&mut stream, "200 OK", text).await;
        }
        ("GET", "/downloads") => {
            let text = {
                let s = shared.lock().unwrap();
                summaries_json(&s)
            };
            respond(&mut stream, "200 OK", text).await;
        }
        ("GET", "/speed") => {
            let text = {
                let s = shared.lock().unwrap();
                format!(
                    "{{\"down_bps\":{:.0},\"up_bps\":{:.0},\"active\":{}}}",
                    s.down_bps, s.up_bps, s.active
                )
            };
            respond(&mut stream, "200 OK", text).await;
        }
        ("GET", "/add") => {
            let mut obj = serde_json::Map::new();
            for pair in query.split('&') {
                if pair.is_empty() {
                    continue;
                }
                let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
                let key = crate::util::percent_decode(&k.replace('+', " "));
                let val = crate::util::percent_decode(&v.replace('+', " "));
                obj.insert(key, serde_json::Value::String(val));
            }
            let qv = serde_json::Value::Object(obj);
            let req = add_from_query(&qv);
            if req.url.is_empty() && req.magnet.is_empty() && req.torrent_file.is_empty() {
                let _ = tx.send(BridgeEvent::Raise);
                respond(
                    &mut stream,
                    "200 OK",
                    "{\"ok\":true,\"action\":\"raise\"}".to_string(),
                )
                .await;
            } else {
                let _ = tx.send(BridgeEvent::Add(req));
                respond(&mut stream, "200 OK", "{\"ok\":true}".to_string()).await;
            }
        }
        ("POST", "/add") | ("POST", "/capture") => {
            let parsed: Result<serde_json::Value, _> = serde_json::from_str(&body_text);
            match parsed {
                Ok(v) => {
                    let req = add_from_json(&v);
                    if req.url.is_empty() && req.magnet.is_empty() && req.torrent_file.is_empty() {
                        respond(
                            &mut stream,
                            "400 Bad Request",
                            "{\"error\":\"missing url\"}".to_string(),
                        )
                        .await;
                    } else {
                        // Capture-style `filename` may be absent: guess it.
                        let mut req = req;
                        if req.filename.is_empty() {
                            req.filename = crate::util::guess_filename(if req.url.is_empty() {
                                &req.magnet
                            } else {
                                &req.url
                            });
                        }
                        let is_capture = path == "/capture";
                        if is_capture && req.source.is_empty() {
                            req.source = "browser".to_string();
                        }
                        // Capture rules (website + size + type) gate
                        // *automatic* browser captures only. Explicit
                        // adds (context menu / CLI / dialog) are always
                        // accepted and merely routed by a matching rule.
                        let (cap_enabled, rules) = {
                            let s = shared.lock().unwrap();
                            (s.capture_enabled, s.capture_rules.clone())
                        };
                        let rules_active = is_capture && cap_enabled && !rules.is_empty();
                        let mut size = req.size;
                        if rules_active && size == 0 && !req.explicit {
                            let needs_probe = rules.iter().any(|r| {
                                r.enabled
                                    && r.site_matches(&req.url)
                                    && r.ext_matches(&req.filename)
                                    && (r.min_size_mb > 0.0 || r.max_size_mb > 0.0)
                            });
                            if needs_probe {
                                size = probe_size(&req).await;
                            }
                        }
                        let matched = rules
                            .iter()
                            .find(|r| r.matches(&req.url, &req.filename, size))
                            .cloned();
                        if rules_active && !req.explicit && matched.is_none() {
                            // Not ours: tell the extension NOT to cancel
                            // the browser's own download.
                            respond(&mut stream, "200 OK", "{\"ok\":true,\"captured\":false,\"reason\":\"no capture rule matched\"}".to_string()).await;
                        } else {
                            let rule_label = matched.as_ref().map(|r| r.label());
                            if let Some(rule) = &matched {
                                rule.apply_to(&mut req);
                            }
                            let _ = tx.send(BridgeEvent::Add(req));
                            let payload = match &rule_label {
                                Some(l) => format!(
                                    "{{\"ok\":true,\"captured\":true,\"rule\":\"{}\"}}",
                                    json_escape(l)
                                ),
                                None => "{\"ok\":true,\"captured\":true}".to_string(),
                            };
                            respond(&mut stream, "200 OK", payload).await;
                        }
                    }
                }
                Err(e) => {
                    respond(
                        &mut stream,
                        "400 Bad Request",
                        format!("{{\"error\":\"{}\"}}", json_escape(&e.to_string())),
                    )
                    .await;
                }
            }
        }
        ("POST", "/command") => {
            let parsed: Result<serde_json::Value, _> = serde_json::from_str(&body_text);
            match parsed {
                Ok(v) => {
                    let _ = tx.send(BridgeEvent::Command {
                        action: opt_str(&v, "action"),
                        id: opt_str(&v, "id"),
                    });
                    respond(&mut stream, "200 OK", "{\"ok\":true}".to_string()).await;
                }
                Err(e) => {
                    respond(
                        &mut stream,
                        "400 Bad Request",
                        format!("{{\"error\":\"{}\"}}", json_escape(&e.to_string())),
                    )
                    .await;
                }
            }
        }
        _ => {
            respond(
                &mut stream,
                "404 Not Found",
                "{\"error\":\"not found\"}".to_string(),
            )
            .await;
        }
    }
}

fn find_subslice(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

pub async fn run_bridge(port: u16, tx: std::sync::mpsc::Sender<BridgeEvent>, shared: SharedBridge) {
    let listener = match TcpListener::bind(("127.0.0.1", port)).await {
        Ok(l) => l,
        Err(e) => {
            crate::settings::append_debug_log(&format!("bridge bind failed on {port}: {e}"));
            return;
        }
    };
    loop {
        match listener.accept().await {
            Ok((stream, _)) => {
                let tx = tx.clone();
                let shared = shared.clone();
                tokio::spawn(async move {
                    handle_conn(stream, tx, shared).await;
                });
            }
            Err(_) => tokio::time::sleep(Duration::from_millis(200)).await,
        }
    }
}

// ------------------------------------------------------------------- client

fn http_request(port: u16, request: &str) -> Option<String> {
    let mut stream = StdTcpStream::connect(("127.0.0.1", port)).ok()?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(3)));
    stream.write_all(request.as_bytes()).ok()?;
    let mut out = String::new();
    let mut buf = [0u8; 8192];
    loop {
        match stream.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                out.push_str(&String::from_utf8_lossy(&buf[..n]));
                if out.len() > 4 * 1024 * 1024 {
                    break;
                }
            }
            Err(_) => break,
        }
    }
    // Strip headers.
    let body = out.split("\r\n\r\n").nth(1).unwrap_or("").to_string();
    Some(body)
}

pub fn ping(port: u16) -> bool {
    if port == 0 {
        return false;
    }
    http_request(
        port,
        "GET /ping HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n",
    )
    .map(|b| b.contains("\"app\":\"Diffract\""))
    .unwrap_or(false)
}

fn q(s: &str) -> String {
    percent_encoding::utf8_percent_encode(s, percent_encoding::NON_ALPHANUMERIC).to_string()
}

pub fn forward_add(port: u16, req: &AddRequest) -> bool {
    let mut query = format!(
        "url={}&filename={}&folder={}&category={}&tags={}&connections={}&speed_limit={}&priority={}",
        q(&req.url),
        q(&req.filename),
        q(&req.folder),
        q(&req.category),
        q(&req.tags.join(",")),
        req.connections,
        req.speed_limit,
        req.priority
    );
    if !req.magnet.is_empty() {
        query.push_str(&format!("&magnet={}", q(&req.magnet)));
    }
    if !req.torrent_file.is_empty() {
        query.push_str(&format!("&torrent_file={}", q(&req.torrent_file)));
    }
    if req.auto_start {
        query.push_str("&autoStart=true");
    }
    let request =
        format!("GET /add?{query} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n");
    http_request(port, &request).is_some()
}

pub fn forward_raise(port: u16) -> bool {
    http_request(
        port,
        "GET /add HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n",
    )
    .is_some()
}

pub fn forward_command(port: u16, action: &str, id: &str) -> bool {
    let body = serde_json::json!({"action": action, "id": id}).to_string();
    let request = format!(
        "POST /command HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        body.len(),
        body
    );
    http_request(port, &request)
        .map(|b| b.contains("\"ok\":true"))
        .unwrap_or(false)
}

pub fn fetch_downloads_json(port: u16) -> Option<String> {
    http_request(
        port,
        "GET /downloads HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n",
    )
    .filter(|b| b.trim_start().starts_with('['))
}

pub fn fetch_speed_json(port: u16) -> Option<String> {
    http_request(
        port,
        "GET /speed HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n",
    )
    .filter(|b| b.trim_start().starts_with('{'))
}
