//! BitTorrent engine (BEP 3 + BEP 9 magnet metadata + HTTP/UDP trackers).
//! Leeching and seeding over outgoing + incoming peer connections.
//! Not implemented yet: DHT (BEP 5), LSD, PEX, uTP, protocol encryption.
//! See the parity matrix in README.md.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use sha1::{Digest, Sha1};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::{TcpListener, TcpStream};

use crate::engine::*;
use crate::model::*;
use crate::settings::Settings;
use crate::util;

// ---------------------------------------------------------------- bencode

#[derive(Debug, Clone, PartialEq)]
pub enum BValue {
    Int(i64),
    Bytes(Vec<u8>),
    List(Vec<BValue>),
    Dict(BTreeMap<Vec<u8>, BValue>),
}

pub fn bdecode(data: &[u8], pos: &mut usize) -> Result<BValue, String> {
    if *pos >= data.len() {
        return Err("unexpected end of bencode".into());
    }
    match data[*pos] {
        b'i' => {
            let start = *pos + 1;
            let end = data[start..]
                .iter()
                .position(|b| *b == b'e')
                .map(|i| start + i)
                .ok_or("unterminated integer")?;
            let s = std::str::from_utf8(&data[start..end]).map_err(|_| "bad integer")?;
            let v: i64 = s.parse().map_err(|_| "bad integer")?;
            *pos = end + 1;
            Ok(BValue::Int(v))
        }
        b'l' => {
            *pos += 1;
            let mut items = Vec::new();
            loop {
                if *pos >= data.len() {
                    return Err("unterminated list".into());
                }
                if data[*pos] == b'e' {
                    *pos += 1;
                    break;
                }
                items.push(bdecode(data, pos)?);
            }
            Ok(BValue::List(items))
        }
        b'd' => {
            *pos += 1;
            let mut map = BTreeMap::new();
            loop {
                if *pos >= data.len() {
                    return Err("unterminated dict".into());
                }
                if data[*pos] == b'e' {
                    *pos += 1;
                    break;
                }
                let key = match bdecode(data, pos)? {
                    BValue::Bytes(b) => b,
                    _ => return Err("dict key not a string".into()),
                };
                let val = bdecode(data, pos)?;
                map.insert(key, val);
            }
            Ok(BValue::Dict(map))
        }
        b'0'..=b'9' => {
            let start = *pos;
            let colon = data[start..]
                .iter()
                .position(|b| *b == b':')
                .map(|i| start + i)
                .ok_or("missing string length colon")?;
            let len: usize = std::str::from_utf8(&data[start..colon])
                .map_err(|_| "bad string length")?
                .parse()
                .map_err(|_| "bad string length")?;
            let sstart = colon + 1;
            let send = sstart.checked_add(len).ok_or("string too long")?;
            if send > data.len() {
                return Err("string overruns input".into());
            }
            let v = data[sstart..send].to_vec();
            *pos = send;
            Ok(BValue::Bytes(v))
        }
        _ => Err("invalid bencode leading byte".into()),
    }
}

pub fn bencode(v: &BValue, out: &mut Vec<u8>) {
    match v {
        BValue::Int(i) => {
            out.push(b'i');
            out.extend_from_slice(i.to_string().as_bytes());
            out.push(b'e');
        }
        BValue::Bytes(b) => {
            out.extend_from_slice(b.len().to_string().as_bytes());
            out.push(b':');
            out.extend_from_slice(b);
        }
        BValue::List(items) => {
            out.push(b'l');
            for it in items {
                bencode(it, out);
            }
            out.push(b'e');
        }
        BValue::Dict(map) => {
            out.push(b'd');
            for (k, val) in map {
                bencode(&BValue::Bytes(k.clone()), out);
                bencode(val, out);
            }
            out.push(b'e');
        }
    }
}

impl BValue {
    pub fn get(&self, key: &[u8]) -> Option<&BValue> {
        match self {
            BValue::Dict(m) => m.get(key),
            _ => None,
        }
    }
    pub fn as_bytes(&self) -> Option<&[u8]> {
        match self {
            BValue::Bytes(b) => Some(b),
            _ => None,
        }
    }
    pub fn as_str(&self) -> Option<String> {
        self.as_bytes()
            .map(|b| String::from_utf8_lossy(b).into_owned())
    }
    pub fn as_int(&self) -> Option<i64> {
        match self {
            BValue::Int(i) => Some(*i),
            _ => None,
        }
    }
}

// ---------------------------------------------------------------- metadata

#[derive(Debug, Clone)]
pub struct TFile {
    pub rel_path: PathBuf,
    pub length: u64,
    pub offset: u64,
    pub selected: bool,
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct TorrentMeta {
    pub name: String,
    pub piece_len: u64,
    pub pieces: Vec<[u8; 20]>,
    pub files: Vec<TFile>,
    pub total: u64,
    pub trackers: Vec<String>,
    pub private: bool,
    pub info_hash: String, // hex
    pub single_file: bool,
}

pub(crate) fn meta_from_info(
    root: &BValue,
    info: &BValue,
    info_hash_hex: &str,
) -> Result<TorrentMeta, String> {
    let name = info
        .get(b"name")
        .and_then(|v| v.as_str())
        .unwrap_or_else(|| "torrent".to_string());
    let piece_len = info
        .get(b"piece length")
        .and_then(|v| v.as_int())
        .ok_or("torrent missing piece length")? as u64;
    if piece_len == 0 {
        return Err("torrent piece length is zero".into());
    }
    let pieces_raw = info
        .get(b"pieces")
        .and_then(|v| v.as_bytes())
        .ok_or("torrent missing pieces")?
        .to_vec();
    let mut pieces = Vec::new();
    for ch in pieces_raw.chunks_exact(20) {
        let mut arr = [0u8; 20];
        arr.copy_from_slice(ch);
        pieces.push(arr);
    }
    let mut files: Vec<TFile> = Vec::new();
    let single_file = info.get(b"files").is_none();
    if single_file {
        let length = info.get(b"length").and_then(|v| v.as_int()).unwrap_or(0) as u64;
        files.push(TFile {
            rel_path: PathBuf::from(util::sanitize_filename(&name)),
            length,
            offset: 0,
            selected: true,
        });
    } else if let Some(BValue::List(list)) = info.get(b"files") {
        let mut offset = 0u64;
        for f in list {
            let length = f.get(b"length").and_then(|v| v.as_int()).unwrap_or(0) as u64;
            let mut rel = PathBuf::new();
            if let Some(BValue::List(parts)) = f.get(b"path") {
                for p in parts {
                    if let Some(s) = p.as_str() {
                        for comp in s.split(['/', '\\']) {
                            let c = comp.trim();
                            if !c.is_empty() && c != "." && c != ".." {
                                rel.push(util::sanitize_filename(c));
                            }
                        }
                    }
                }
            }
            if rel.as_os_str().is_empty() {
                rel.push("unnamed");
            }
            files.push(TFile {
                rel_path: rel,
                length,
                offset,
                selected: true,
            });
            offset += length;
        }
    }
    if files.is_empty() {
        return Err("torrent has no files".into());
    }
    let total: u64 = files.iter().map(|f| f.length).sum();
    // Trackers: announce + announce-list tiers.
    let mut trackers: Vec<String> = Vec::new();
    if let Some(a) = root.get(b"announce").and_then(|v| v.as_str()) {
        if !a.is_empty() {
            trackers.push(a);
        }
    }
    if let Some(BValue::List(tiers)) = root.get(b"announce-list") {
        for tier in tiers {
            match tier {
                BValue::List(urls) => {
                    for u in urls {
                        if let Some(s) = u.as_str() {
                            if !trackers.contains(&s) {
                                trackers.push(s);
                            }
                        }
                    }
                }
                BValue::Bytes(_) => {
                    if let Some(s) = tier.as_str() {
                        if !trackers.contains(&s) {
                            trackers.push(s);
                        }
                    }
                }
                _ => {}
            }
        }
    }
    let private = info.get(b"private").and_then(|v| v.as_int()).unwrap_or(0) == 1;
    Ok(TorrentMeta {
        name: util::sanitize_filename(&name),
        piece_len,
        pieces,
        files,
        total,
        trackers,
        private,
        info_hash: info_hash_hex.to_string(),
        single_file,
    })
}

pub fn parse_torrent_bytes(data: &[u8]) -> Result<(TorrentMeta, String), String> {
    let mut pos = 0usize;
    let root = bdecode(data, &mut pos)?;
    let info = root
        .get(b"info")
        .ok_or("torrent missing info dict")?
        .clone();
    let mut raw = Vec::new();
    bencode(&info, &mut raw);
    let hash = Sha1::digest(&raw);
    let hex: String = hash.iter().map(|b| format!("{b:02x}")).collect();
    let meta = meta_from_info(&root, &info, &hex)?;
    Ok((meta, hex))
}

/// Parse a magnet URI into (info_hash_hex, trackers, display_name).
pub fn parse_magnet(uri: &str) -> Result<(String, Vec<String>, Option<String>), String> {
    let qpos = uri.find('?').ok_or("magnet URI missing query")?;
    let query = &uri[qpos + 1..];
    let mut hash: Option<String> = None;
    let mut trackers = Vec::new();
    let mut name: Option<String> = None;
    for pair in query.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        let v = util::percent_decode(&v.replace('+', " "));
        match k.to_ascii_lowercase().as_str() {
            "xt" => {
                if let Some(h) = v.to_ascii_lowercase().strip_prefix("urn:btih:") {
                    hash = Some(h.to_string());
                }
            }
            "tr" => {
                if !v.is_empty() {
                    trackers.push(v);
                }
            }
            "dn" => name = Some(v),
            _ => {}
        }
    }
    let hash = hash.ok_or("magnet URI has no btih info hash")?;
    let hex = normalize_info_hash(&hash)?;
    Ok((hex, trackers, name))
}

pub fn normalize_info_hash(h: &str) -> Result<String, String> {
    let h = h.trim().to_ascii_lowercase();
    if h.len() == 40 && h.chars().all(|c| c.is_ascii_hexdigit()) {
        return Ok(h);
    }
    if h.len() == 32 {
        // base32 (RFC 4648, no padding)
        if let Some(bytes) = base32_decode(&h.to_ascii_uppercase()) {
            if bytes.len() == 20 {
                return Ok(bytes.iter().map(|b| format!("{b:02x}")).collect());
            }
        }
    }
    Err(format!("unsupported info hash format: {h}"))
}

fn base32_decode(s: &str) -> Option<Vec<u8>> {
    let mut vals = Vec::new();
    for c in s.chars() {
        let v = match c {
            'A'..='Z' => c as u8 - b'A',
            '2'..='7' => c as u8 - b'2' + 26,
            '=' => break,
            _ => return None,
        };
        vals.push(v);
    }
    let mut out = Vec::new();
    let mut buffer: u32 = 0;
    let mut bits: u32 = 0;
    for v in vals {
        buffer = (buffer << 5) | v as u32;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push((buffer >> bits) as u8 & 0xff);
        }
    }
    Some(out)
}

pub fn hex_to_bytes(hex: &str) -> Option<Vec<u8>> {
    if hex.len() % 2 != 0 {
        return None;
    }
    let mut out = Vec::with_capacity(hex.len() / 2);
    let b = hex.as_bytes();
    let mut i = 0;
    while i < b.len() {
        let hi = char::from(b[i]).to_digit(16)? as u8;
        let lo = char::from(b[i + 1]).to_digit(16)? as u8;
        out.push((hi << 4) | lo);
        i += 2;
    }
    Some(out)
}

/// Result of resolving torrent metadata in the Add dialog (file or magnet).
#[derive(Debug, Clone)]
pub struct TorrentParseOut {
    pub meta: TorrentMeta,
    pub info_bytes: Option<Vec<u8>>,
    pub hash: String,
}

fn hex_to_bytes_display(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub(crate) fn make_peer_id_pub() -> [u8; 20] {
    make_peer_id()
}

fn make_peer_id() -> [u8; 20] {
    let mut id = [0u8; 20];
    id[..8].copy_from_slice(b"-DF0001-");
    let t = util::now_ms();
    let pid = std::process::id() as u64;
    let digits = format!("{:012}", (t ^ pid.wrapping_mul(7919)) % 1_000_000_000_000);
    id[8..].copy_from_slice(&digits.as_bytes()[..12.min(digits.len())]);
    id
}

// ---------------------------------------------------------------- trackers

fn percent_encode_bytes(bytes: &[u8]) -> String {
    let mut out = String::new();
    for b in bytes {
        let c = *b as char;
        if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '~') {
            out.push(c);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

async fn http_announce(
    client: &reqwest::Client,
    tracker: &str,
    info_hash: &[u8],
    peer_id: &[u8; 20],
    port: u16,
    downloaded: u64,
    left: u64,
    uploaded: u64,
    event: &str,
) -> Result<(Vec<SocketAddr>, u64), String> {
    let sep = if tracker.contains('?') { '&' } else { '?' };
    let url = format!(
        "{tracker}{sep}info_hash={}&peer_id={}&port={port}&uploaded={uploaded}&downloaded={downloaded}&left={left}&compact=1&event={event}",
        percent_encode_bytes(info_hash),
        percent_encode_bytes(peer_id)
    );
    let resp = client
        .get(&url)
        .timeout(Duration::from_secs(20))
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        return Err(format!("tracker HTTP {}", resp.status().as_u16()));
    }
    let bytes = resp.bytes().await.map_err(|e| e.to_string())?;
    let mut pos = 0usize;
    let root = bdecode(&bytes, &mut pos)?;
    if let Some(f) = root.get(b"failure reason").and_then(|v| v.as_str()) {
        return Err(format!("tracker: {f}"));
    }
    let interval = root
        .get(b"interval")
        .and_then(|v| v.as_int())
        .unwrap_or(1800) as u64;
    let mut peers = Vec::new();
    if let Some(raw) = root.get(b"peers").and_then(|v| v.as_bytes()) {
        for ch in raw.chunks_exact(6) {
            let ip = format!("{}.{}.{}.{}", ch[0], ch[1], ch[2], ch[3]);
            let p = u16::from_be_bytes([ch[4], ch[5]]);
            peers.push(SocketAddr::from((
                ip.parse::<std::net::IpAddr>()
                    .unwrap_or(std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST)),
                p,
            )));
        }
    } else if let Some(BValue::List(list)) = root.get(b"peers") {
        for p in list {
            if let (Some(ip), Some(port)) = (
                p.get(b"ip").and_then(|v| v.as_str()),
                p.get(b"port").and_then(|v| v.as_int()),
            ) {
                if let Ok(addr) = format!("{ip}:{port}").parse::<SocketAddr>() {
                    peers.push(addr);
                }
            }
        }
    }
    Ok((peers, interval.max(30)))
}

async fn udp_announce(
    tracker_host: &str,
    tracker_port: u16,
    info_hash: &[u8],
    peer_id: &[u8; 20],
    port: u16,
    downloaded: u64,
    left: u64,
    uploaded: u64,
) -> Result<(Vec<SocketAddr>, u64), String> {
    use tokio::net::UdpSocket;
    let socket = UdpSocket::bind("0.0.0.0:0")
        .await
        .map_err(|e| e.to_string())?;
    socket
        .connect((tracker_host, tracker_port))
        .await
        .map_err(|e| e.to_string())?;
    let trans: u32 = (util::now_ms() & 0xffff_ffff) as u32 ^ std::process::id();
    // connect
    let mut req = Vec::with_capacity(16);
    req.extend_from_slice(&0x41727101980u64.to_be_bytes());
    req.extend_from_slice(&0u32.to_be_bytes());
    req.extend_from_slice(&trans.to_be_bytes());
    socket.send(&req).await.map_err(|e| e.to_string())?;
    let mut buf = [0u8; 2048];
    let n = tokio::time::timeout(Duration::from_secs(15), socket.recv(&mut buf))
        .await
        .map_err(|_| "UDP tracker connect timed out".to_string())?
        .map_err(|e| e.to_string())?;
    if n < 16 {
        return Err("short UDP tracker reply".into());
    }
    let conn_id = &buf[8..16];
    // announce
    let mut req = Vec::with_capacity(98);
    req.extend_from_slice(conn_id);
    req.extend_from_slice(&1u32.to_be_bytes());
    req.extend_from_slice(&trans.wrapping_add(1).to_be_bytes());
    req.extend_from_slice(info_hash);
    req.extend_from_slice(peer_id);
    req.extend_from_slice(&downloaded.to_be_bytes());
    req.extend_from_slice(&left.to_be_bytes());
    req.extend_from_slice(&uploaded.to_be_bytes());
    req.extend_from_slice(&0u32.to_be_bytes()); // event none
    req.extend_from_slice(&0u32.to_be_bytes()); // ip
    req.extend_from_slice(&trans.to_be_bytes()); // key
    req.extend_from_slice(&(-1i32).to_be_bytes()); // numwant
    req.extend_from_slice(&port.to_be_bytes());
    socket.send(&req).await.map_err(|e| e.to_string())?;
    let n = tokio::time::timeout(Duration::from_secs(15), socket.recv(&mut buf))
        .await
        .map_err(|_| "UDP tracker announce timed out".to_string())?
        .map_err(|e| e.to_string())?;
    if n < 20 {
        return Err("short UDP announce reply".into());
    }
    let interval = u32::from_be_bytes([buf[8], buf[9], buf[10], buf[11]]) as u64;
    let mut peers = Vec::new();
    for ch in buf[20..n].chunks_exact(6) {
        let ip: std::net::IpAddr = format!("{}.{}.{}.{}", ch[0], ch[1], ch[2], ch[3])
            .parse()
            .unwrap_or(std::net::Ipv4Addr::LOCALHOST.into());
        let p = u16::from_be_bytes([ch[4], ch[5]]);
        peers.push(SocketAddr::from((ip, p)));
    }
    Ok((peers, interval.max(30)))
}

pub(crate) async fn announce_once(
    client: &reqwest::Client,
    tracker: &str,
    info_hash: &[u8],
    peer_id: &[u8; 20],
    port: u16,
    downloaded: u64,
    left: u64,
    uploaded: u64,
    event: &str,
) -> Result<(Vec<SocketAddr>, u64), String> {
    if let Some(rest) = tracker.strip_prefix("udp://") {
        let (host, p) = match rest.rsplit_once(':') {
            Some((h, p)) => (
                h.trim_end_matches('/').to_string(),
                p.trim_end_matches('/').parse::<u16>().unwrap_or(6969),
            ),
            None => (rest.trim_end_matches('/').to_string(), 6969),
        };
        return udp_announce(
            &host, p, info_hash, peer_id, port, downloaded, left, uploaded,
        )
        .await;
    }
    http_announce(
        client, tracker, info_hash, peer_id, port, downloaded, left, uploaded, event,
    )
    .await
}

// ---------------------------------------------------------------- shared state

#[allow(dead_code)]
struct Shared {
    meta: TorrentMeta,
    root_dir: PathBuf,
    files: Vec<Arc<std::fs::File>>,
    have: std::sync::Mutex<Vec<bool>>,
    block_done: std::sync::Mutex<Vec<Vec<bool>>>,
    in_flight: std::sync::Mutex<HashMap<(usize, usize), Instant>>,
    avail: std::sync::Mutex<Vec<u32>>,
    needed: Vec<bool>,
    selected_ranges: Vec<(u64, u64)>,
    downloaded_payload: AtomicU64,
    uploaded: AtomicU64,
    cancel: CancelFlag,
    global_down: Arc<Limiter>,
    global_up: Arc<Limiter>,
    per_down: Arc<Limiter>,
    per_up: Arc<Limiter>,
    /// Live transfer mode (TORRENT_MODE_*), shared with the UI via
    /// EngineShared so context-menu toggles apply without restart.
    mode: Arc<std::sync::atomic::AtomicU8>,
    blocks_per_piece: usize,
}

impl Shared {
    fn piece_len_of(&self, piece: usize) -> u64 {
        let start = piece as u64 * self.meta.piece_len;
        (self.meta.piece_len).min(self.meta.total.saturating_sub(start))
    }
    fn block_len(&self, piece: usize, begin: usize) -> usize {
        let plen = self.piece_len_of(piece) as usize;
        plen.saturating_sub(begin).min(16 * 1024)
    }
    fn selected_bytes_in_piece(&self, piece: usize) -> u64 {
        let pstart = piece as u64 * self.meta.piece_len;
        let pend = pstart + self.piece_len_of(piece);
        let mut total = 0u64;
        for (s, e) in &self.selected_ranges {
            let lo = (*s).max(pstart);
            let hi = (*e).min(pend);
            if hi > lo {
                total += hi - lo;
            }
        }
        total
    }
    fn verified_downloaded(&self) -> u64 {
        let have = self.have.lock().unwrap();
        let mut total = 0u64;
        for (i, h) in have.iter().enumerate() {
            if *h && self.needed[i] {
                total += self.selected_bytes_in_piece(i);
            }
        }
        total
    }
    fn all_needed_have(&self) -> bool {
        let have = self.have.lock().unwrap();
        (0..have.len()).all(|i| !self.needed[i] || have[i])
    }
    fn write_at_global(&self, global: u64, data: &[u8]) -> Result<(), String> {
        let mut offset = global;
        let mut rest = data;
        while !rest.is_empty() {
            let fidx = self
                .meta
                .files
                .iter()
                .position(|f| offset >= f.offset && offset < f.offset + f.length)
                .ok_or("write outside torrent files")?;
            let f = &self.meta.files[fidx];
            let within = offset - f.offset;
            let seg = ((f.length - within) as usize).min(rest.len());
            write_all_at(&self.files[fidx], within, &rest[..seg]).map_err(|e| e.to_string())?;
            offset += seg as u64;
            rest = &rest[seg..];
        }
        Ok(())
    }
    fn read_at_global(&self, global: u64, len: usize) -> Vec<u8> {
        let mut out = vec![0u8; len];
        let mut offset = global;
        let mut written = 0usize;
        while written < len {
            let Some(fidx) = self
                .meta
                .files
                .iter()
                .position(|f| offset >= f.offset && offset < f.offset + f.length)
            else {
                break;
            };
            let f = &self.meta.files[fidx];
            let within = offset - f.offset;
            let seg = ((f.length - within) as usize).min(len - written);
            let n = read_exact_at(&self.files[fidx], &mut out[written..written + seg], within);
            let _ = n;
            offset += seg as u64;
            written += seg;
        }
        out
    }
}

fn prepare_files(
    meta: &TorrentMeta,
    root_dir: &Path,
    selected: &[usize],
) -> Result<Vec<Arc<std::fs::File>>, String> {
    let mut handles = Vec::new();
    for (idx, f) in meta.files.iter().enumerate() {
        let path = root_dir.join(&f.rel_path);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let is_selected = selected.is_empty() || selected.contains(&idx);
        let file = std::fs::OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .open(&path)
            .map_err(|e| format!("cannot create {}: {e}", path.display()))?;
        if is_selected {
            file.set_len(f.length).map_err(|e| e.to_string())?;
        } else {
            // Placeholder so the folder layout matches the torrent.
            let _ = file.set_len(0);
        }
        handles.push(Arc::new(file));
    }
    Ok(handles)
}

fn verify_existing(shared: &Shared) {
    let npieces = shared.meta.pieces.len();
    for piece in 0..npieces {
        if !shared.needed[piece] {
            continue;
        }
        let plen = shared.piece_len_of(piece) as usize;
        if plen == 0 {
            continue;
        }
        let data = shared.read_at_global(piece as u64 * shared.meta.piece_len, plen);
        // Zero-filled gap regions (unselected parts of boundary pieces)
        // cannot hash-match; those pieces are handled in-session.
        let spans_unselected = {
            let pstart = piece as u64 * shared.meta.piece_len;
            let pend = pstart + plen as u64;
            !shared
                .selected_ranges
                .iter()
                .any(|(s, e)| *s <= pstart && *e >= pend)
        };
        if spans_unselected {
            continue;
        }
        let hash = Sha1::digest(&data);
        if hash.as_slice() == shared.meta.pieces[piece] {
            let mut have = shared.have.lock().unwrap();
            have[piece] = true;
            let mut bd = shared.block_done.lock().unwrap();
            for b in bd[piece].iter_mut() {
                *b = true;
            }
        }
    }
}

// ---------------------------------------------------------------- peer wire

const BT_PSTR: &[u8; 19] = b"BitTorrent protocol";

fn handshake_bytes(info_hash: &[u8], peer_id: &[u8; 20], ext: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(68);
    out.push(19u8);
    out.extend_from_slice(BT_PSTR);
    let mut reserved = [0u8; 8];
    if ext {
        reserved[5] = 0x10;
    }
    out.extend_from_slice(&reserved);
    out.extend_from_slice(info_hash);
    out.extend_from_slice(peer_id);
    out
}

async fn read_handshake(reader: &mut OwnedReadHalf) -> Result<(Vec<u8>, Vec<u8>, [u8; 8]), String> {
    let mut first = [0u8; 1];
    reader
        .read_exact(&mut first)
        .await
        .map_err(|e| e.to_string())?;
    if first[0] != 19 {
        return Err("bad handshake".into());
    }
    let mut rest = [0u8; 67];
    reader
        .read_exact(&mut rest)
        .await
        .map_err(|e| e.to_string())?;
    if &rest[..19] != BT_PSTR {
        return Err("bad protocol string".into());
    }
    let reserved: [u8; 8] = rest[19..27].try_into().unwrap();
    Ok((rest[27..47].to_vec(), rest[47..67].to_vec(), reserved))
}

async fn send_msg(
    writer: &mut OwnedWriteHalf,
    id: Option<u8>,
    payload: &[u8],
) -> Result<(), String> {
    let len = 1 + payload.len();
    let mut frame = Vec::with_capacity(4 + len);
    frame.extend_from_slice(&(len as u32).to_be_bytes());
    frame.push(id.unwrap_or(0));
    frame.extend_from_slice(payload);
    writer.write_all(&frame).await.map_err(|e| e.to_string())
}

async fn send_keepalive(writer: &mut OwnedWriteHalf) -> Result<(), String> {
    writer
        .write_all(&0u32.to_be_bytes())
        .await
        .map_err(|e| e.to_string())
}

#[allow(dead_code)]
enum PeerMsg {
    KeepAlive,
    Choke,
    Unchoke,
    Interested,
    NotInterested,
    Have(u32),
    Bitfield(Vec<u8>),
    Request {
        index: u32,
        begin: u32,
        length: u32,
    },
    Piece {
        index: u32,
        begin: u32,
        data: Vec<u8>,
    },
    Cancel {
        index: u32,
        begin: u32,
        length: u32,
    },
    Extended {
        ext_id: u8,
        payload: Vec<u8>,
    },
    Unknown(u8),
}

async fn read_msg(reader: &mut OwnedReadHalf) -> Result<PeerMsg, String> {
    let mut lenbuf = [0u8; 4];
    reader
        .read_exact(&mut lenbuf)
        .await
        .map_err(|e| e.to_string())?;
    let len = u32::from_be_bytes(lenbuf) as usize;
    if len == 0 {
        return Ok(PeerMsg::KeepAlive);
    }
    if len > 2 * 1024 * 1024 {
        return Err("oversized peer message".into());
    }
    let mut body = vec![0u8; len];
    reader
        .read_exact(&mut body)
        .await
        .map_err(|e| e.to_string())?;
    let id = body[0];
    let payload = &body[1..];
    Ok(match id {
        0 => PeerMsg::Choke,
        1 => PeerMsg::Unchoke,
        2 => PeerMsg::Interested,
        3 => PeerMsg::NotInterested,
        4 => {
            if payload.len() < 4 {
                return Err("short have".into());
            }
            PeerMsg::Have(u32::from_be_bytes([
                payload[0], payload[1], payload[2], payload[3],
            ]))
        }
        5 => PeerMsg::Bitfield(payload.to_vec()),
        6 => {
            if payload.len() < 12 {
                return Err("short request".into());
            }
            PeerMsg::Request {
                index: u32::from_be_bytes([payload[0], payload[1], payload[2], payload[3]]),
                begin: u32::from_be_bytes([payload[4], payload[5], payload[6], payload[7]]),
                length: u32::from_be_bytes([payload[8], payload[9], payload[10], payload[11]]),
            }
        }
        7 => {
            if payload.len() < 8 {
                return Err("short piece".into());
            }
            PeerMsg::Piece {
                index: u32::from_be_bytes([payload[0], payload[1], payload[2], payload[3]]),
                begin: u32::from_be_bytes([payload[4], payload[5], payload[6], payload[7]]),
                data: payload[8..].to_vec(),
            }
        }
        8 => {
            if payload.len() < 12 {
                return Err("short cancel".into());
            }
            PeerMsg::Cancel {
                index: u32::from_be_bytes([payload[0], payload[1], payload[2], payload[3]]),
                begin: u32::from_be_bytes([payload[4], payload[5], payload[6], payload[7]]),
                length: u32::from_be_bytes([payload[8], payload[9], payload[10], payload[11]]),
            }
        }
        20 => {
            if payload.is_empty() {
                return Err("short extended".into());
            }
            PeerMsg::Extended {
                ext_id: payload[0],
                payload: payload[1..].to_vec(),
            }
        }
        other => PeerMsg::Unknown(other),
    })
}

fn extended_handshake_payload() -> Vec<u8> {
    let dict = BValue::Dict(BTreeMap::from([(
        b"m".to_vec(),
        BValue::Dict(BTreeMap::from([(b"ut_metadata".to_vec(), BValue::Int(1))])),
    )]));
    let mut out = vec![0u8]; // ext id 0 = handshake
    let mut enc = Vec::new();
    bencode(&dict, &mut enc);
    out.extend_from_slice(&enc);
    out
}

// Metadata fetch (BEP 9) from a single peer. Returns the raw info dict bytes.
pub(crate) async fn fetch_metadata(
    addr: SocketAddr,
    info_hash: &[u8],
    peer_id: &[u8; 20],
    cancel: &CancelFlag,
) -> Option<Vec<u8>> {
    let dbg = std::env::var_os("DIFFRACT_BT_DEBUG").is_some();
    macro_rules! btlog {
        ($($a:tt)*) => { if dbg { eprintln!("[bt-meta] {}", format!($($a)*)); } };
    }
    btlog!("connecting to {addr}");
    let stream = tokio::time::timeout(Duration::from_secs(15), TcpStream::connect(addr))
        .await
        .ok()?
        .ok()?;
    let (mut reader, mut writer) = stream.into_split();
    writer
        .write_all(&handshake_bytes(info_hash, peer_id, true))
        .await
        .ok()?;
    let hs = tokio::time::timeout(Duration::from_secs(15), read_handshake(&mut reader)).await;
    let (_their_hash, _their_id, their_reserved) = match hs {
        Ok(Ok(v)) => v,
        _ => return None,
    };
    if their_reserved[5] & 0x10 == 0 {
        btlog!("peer {addr} has no extension bit (reserved={their_reserved:?})");
        return None; // peer has no extensions
    }
    btlog!("handshake ok with {addr}; sending extended handshake");
    // Send our extended handshake, then read theirs.
    send_msg(&mut writer, Some(20), &extended_handshake_payload())
        .await
        .ok()?;
    let mut their_meta_id: Option<i64> = None;
    let mut metadata_size: Option<usize> = None;
    let deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline {
        if cancel.is_cancelled() {
            return None;
        }
        let msg = tokio::time::timeout(Duration::from_secs(5), read_msg(&mut reader))
            .await
            .ok()?
            .ok()?;
        if let PeerMsg::Extended { ext_id: 0, payload } = msg {
            let mut pos = 0usize;
            if let Ok(v) = bdecode(&payload, &mut pos) {
                if let Some(m) = v.get(b"m") {
                    their_meta_id = m.get(b"ut_metadata").and_then(|x| x.as_int());
                }
                metadata_size = v
                    .get(b"metadata_size")
                    .and_then(|x| x.as_int())
                    .map(|i| i as usize);
            }
            break;
        }
    }
    let meta_id = their_meta_id?;
    let total = metadata_size?;
    btlog!("peer ext handshake: ut_metadata id={meta_id} metadata_size={total}");
    if total == 0 || total > 10 * 1024 * 1024 {
        return None;
    }
    let nblocks = total.div_ceil(16 * 1024);
    let mut assembled = vec![0u8; total];
    let mut have_blocks: HashSet<usize> = HashSet::new();
    // Request all blocks (metadata is small).
    for piece in 0..nblocks {
        let req = BValue::Dict(BTreeMap::from([
            (b"msg_type".to_vec(), BValue::Int(0)),
            (b"piece".to_vec(), BValue::Int(piece as i64)),
        ]));
        let mut enc = vec![meta_id as u8];
        let mut body = Vec::new();
        bencode(&req, &mut body);
        enc.extend_from_slice(&body);
        send_msg(&mut writer, Some(20), &enc).await.ok()?;
    }
    let deadline = Instant::now() + Duration::from_secs(60);
    while Instant::now() < deadline && have_blocks.len() < nblocks {
        if cancel.is_cancelled() {
            return None;
        }
        let msg = tokio::time::timeout(Duration::from_secs(10), read_msg(&mut reader))
            .await
            .ok()?
            .ok()?;
        if let PeerMsg::Extended { payload, .. } = msg {
            let mut pos = 0usize;
            let Ok(dict) = bdecode(&payload, &mut pos) else {
                continue;
            };
            let msg_type = dict.get(b"msg_type").and_then(|v| v.as_int()).unwrap_or(-1);
            let piece = dict.get(b"piece").and_then(|v| v.as_int()).unwrap_or(-1);
            if msg_type == 1 && piece >= 0 {
                let data = &payload[pos..];
                let off = piece as usize * 16 * 1024;
                if off + data.len() <= assembled.len() {
                    assembled[off..off + data.len()].copy_from_slice(data);
                    have_blocks.insert(piece as usize);
                }
            } else if msg_type == 2 {
                return None; // reject
            }
        }
    }
    if have_blocks.len() < nblocks {
        btlog!(
            "only {}/{} metadata blocks received",
            have_blocks.len(),
            nblocks
        );
        return None;
    }
    // Verify against info hash.
    let hash = Sha1::digest(&assembled);
    btlog!(
        "assembled {total} bytes, sha1={} expected={}",
        hex_to_bytes_display(&hash),
        hex_to_bytes_display(info_hash)
    );
    if hash.as_slice() == info_hash {
        Some(assembled)
    } else {
        None
    }
}

// ---------------------------------------------------------------- runner

pub async fn run_torrent(
    mut item: DownloadItem,
    settings: &Settings,
    cancel: &CancelFlag,
    events: &EventSender,
    shared_eng: &Arc<EngineShared>,
) -> RunOutcome {
    let _ = std::fs::create_dir_all(&item.folder);
    let snap = new_snapshot(&item);
    let (reporter, stop) = spawn_reporter(events.clone(), item.id.clone(), snap.clone());
    let result = run_torrent_inner(&mut item, settings, cancel, events, shared_eng, &snap).await;
    shared_eng.unregister_torrent_mode(&item.id);
    // Final snapshot: verified bytes become the persisted `downloaded`.
    {
        let mut s = snap.lock().unwrap();
        s.downloaded = s.downloaded.min(s.total_size.max(s.downloaded));
    }
    send_progress(events, &item.id, &snap);
    stop.store(true, Ordering::SeqCst);
    let _ = reporter.await;
    result
}

async fn run_torrent_inner(
    item: &mut DownloadItem,
    settings: &Settings,
    cancel: &CancelFlag,
    events: &EventSender,
    shared_eng: &Arc<EngineShared>,
    snap: &SharedSnapshot,
) -> RunOutcome {
    if !settings.bt_enabled {
        let _ = events.send(EngineEvent::Failed {
            id: item.id.clone(),
            error: "BitTorrent is disabled in Settings".to_string(),
        });
        return RunOutcome::Failed;
    }
    let peer_id = make_peer_id();
    let client = build_client(settings);

    // ---- obtain meta ----
    let mut meta: TorrentMeta;
    let mut magnet_trackers: Vec<String> = Vec::new();
    if item.kind == SourceKind::Magnet || item.magnet.starts_with("magnet:") {
        let (hex, trackers, _dn) = match parse_magnet(&item.magnet) {
            Ok(v) => v,
            Err(e) => {
                let _ = events.send(EngineEvent::Failed {
                    id: item.id.clone(),
                    error: e,
                });
                return RunOutcome::Failed;
            }
        };
        item.info_hash = hex.clone();
        magnet_trackers = trackers.clone();
        let ih_bytes = hex_to_bytes(&hex).unwrap_or_default();
        // Collect peers from trackers.
        let mut candidates: Vec<SocketAddr> = Vec::new();
        for tr in &trackers {
            if let Ok((peers, _)) = announce_once(
                &client,
                tr,
                &ih_bytes,
                &peer_id,
                settings.bt_listen_port,
                0,
                1,
                0,
                "started",
            )
            .await
            {
                for p in peers {
                    if !candidates.contains(&p) {
                        candidates.push(p);
                    }
                }
            }
            if cancel.is_cancelled() {
                return RunOutcome::Paused;
            }
        }
        if candidates.is_empty() {
            let _ = events.send(EngineEvent::Failed {
                id: item.id.clone(),
                error: "No peers found for magnet metadata (trackers unreachable)".to_string(),
            });
            return RunOutcome::Failed;
        }
        let _ = events.send(EngineEvent::Log {
            id: item.id.clone(),
            line: format!("Fetching metadata from {} peers…", candidates.len()),
        });
        // Try peers in parallel batches; first valid metadata wins.
        let mut found: Option<Vec<u8>> = None;
        let mut idx = 0;
        while idx < candidates.len() && found.is_none() {
            if cancel.is_cancelled() {
                return RunOutcome::Paused;
            }
            let batch: Vec<SocketAddr> = candidates[idx..(idx + 6).min(candidates.len())].to_vec();
            idx += batch.len();
            let mut set = futures_util::stream::FuturesUnordered::new();
            for addr in batch {
                let ih = ih_bytes.clone();
                let pid = peer_id;
                let cancel_c = cancel.clone();
                set.push(async move { fetch_metadata(addr, &ih, &pid, &cancel_c).await });
            }
            use futures_util::StreamExt;
            while let Some(res) = set.next().await {
                if res.is_some() {
                    found = res;
                    break;
                }
            }
        }
        let Some(info_bytes) = found else {
            let _ = events.send(EngineEvent::Failed {
                id: item.id.clone(),
                error: "Could not fetch torrent metadata from any peer (DHT is not available yet; trackers must return peers)".to_string(),
            });
            return RunOutcome::Failed;
        };
        let mut pos = 0usize;
        let info_val = match bdecode(&info_bytes, &mut pos) {
            Ok(v) => v,
            Err(e) => {
                let _ = events.send(EngineEvent::Failed {
                    id: item.id.clone(),
                    error: e,
                });
                return RunOutcome::Failed;
            }
        };
        let root_like = BValue::Dict(BTreeMap::from([(
            b"announce-list".to_vec(),
            BValue::List(
                trackers
                    .iter()
                    .map(|t| BValue::List(vec![BValue::Bytes(t.as_bytes().to_vec())]))
                    .collect(),
            ),
        )]));
        meta = match meta_from_info(&root_like, &info_val, &hex) {
            Ok(m) => m,
            Err(e) => {
                let _ = events.send(EngineEvent::Failed {
                    id: item.id.clone(),
                    error: e,
                });
                return RunOutcome::Failed;
            }
        };
        if let Some(dn) = _dn {
            if meta.name == "torrent" {
                meta.name = util::sanitize_filename(&dn);
            }
        }
        item.filename = meta.name.clone();
    } else {
        // .torrent file
        let path = if !item.torrent_file.is_empty() {
            PathBuf::from(&item.torrent_file)
        } else if !item.url.is_empty() && Path::new(&item.url).exists() {
            PathBuf::from(&item.url)
        } else {
            PathBuf::new()
        };
        let data = match std::fs::read(&path) {
            Ok(d) => d,
            Err(e) => {
                let _ = events.send(EngineEvent::Failed {
                    id: item.id.clone(),
                    error: format!("Cannot read .torrent file: {e}"),
                });
                return RunOutcome::Failed;
            }
        };
        match parse_torrent_bytes(&data) {
            Ok((m, hex)) => {
                meta = m;
                item.info_hash = hex;
            }
            Err(e) => {
                let _ = events.send(EngineEvent::Failed {
                    id: item.id.clone(),
                    error: e,
                });
                return RunOutcome::Failed;
            }
        }
        item.filename = meta.name.clone();
    }

    // Apply file selection + root dir.
    let selected: Vec<usize> = item.selected_files.clone();
    for (i, f) in meta.files.iter_mut().enumerate() {
        f.selected = selected.is_empty() || selected.contains(&i);
    }
    let root_dir = if meta.single_file {
        item.folder.clone()
    } else {
        item.folder.join(&meta.name)
    };
    let selected_ranges: Vec<(u64, u64)> = meta
        .files
        .iter()
        .filter(|f| f.selected)
        .map(|f| (f.offset, f.offset + f.length))
        .collect();
    let selected_total: u64 = meta
        .files
        .iter()
        .filter(|f| f.selected)
        .map(|f| f.length)
        .sum();
    item.total_size = selected_total;
    {
        let mut s = snap.lock().unwrap();
        s.total_size = selected_total;
        s.filename = meta.name.clone();
    }

    let files = match prepare_files(&meta, &root_dir, &selected) {
        Ok(f) => f,
        Err(e) => {
            let _ = events.send(EngineEvent::Failed {
                id: item.id.clone(),
                error: e,
            });
            return RunOutcome::Failed;
        }
    };

    let npieces = meta.pieces.len();
    let blocks_per_piece = (meta.piece_len.div_ceil(16 * 1024)) as usize;
    let needed: Vec<bool> = (0..npieces)
        .map(|p| {
            let pstart = p as u64 * meta.piece_len;
            let pend = pstart + meta.piece_len.min(meta.total.saturating_sub(pstart));
            selected_ranges
                .iter()
                .any(|(s, e)| *s < pend && *e > pstart)
        })
        .collect();

    let shared = Arc::new(Shared {
        meta: meta.clone(),
        root_dir: root_dir.clone(),
        files,
        have: std::sync::Mutex::new(vec![false; npieces]),
        block_done: std::sync::Mutex::new(vec![vec![false; blocks_per_piece]; npieces]),
        in_flight: std::sync::Mutex::new(HashMap::new()),
        avail: std::sync::Mutex::new(vec![0; npieces]),
        needed,
        selected_ranges,
        downloaded_payload: AtomicU64::new(0),
        uploaded: AtomicU64::new(0),
        cancel: cancel.clone(),
        global_down: shared_eng.global_down.clone(),
        global_up: shared_eng.global_up.clone(),
        per_down: shared_eng.down_limiter(&item.id, item.speed_limit),
        per_up: shared_eng.up_limiter(&item.id, item.upload_limit),
        mode: shared_eng.torrent_mode_cell(&item.id, item.torrent_mode),
        blocks_per_piece,
    });

    // Hash-check existing data.
    let shared_verify = shared.clone();
    let _ = tokio::task::spawn_blocking(move || verify_existing(&shared_verify)).await;
    {
        let vd = shared.verified_downloaded();
        item.downloaded = vd;
        let mut s = snap.lock().unwrap();
        s.downloaded = vd;
    }
    let _ = events.send(EngineEvent::Log {
        id: item.id.clone(),
        line: format!(
            "{} pieces, {} selected files, already verified {}",
            npieces,
            meta.files.iter().filter(|f| f.selected).count(),
            util::format_bytes(shared.verified_downloaded())
        ),
    });

    if cancel.is_cancelled() {
        return RunOutcome::Paused;
    }

    let ih_bytes = hex_to_bytes(&meta.info_hash).unwrap_or_default();
    let known_peers: Arc<std::sync::Mutex<HashSet<SocketAddr>>> =
        Arc::new(std::sync::Mutex::new(HashSet::new()));
    for t in magnet_trackers.iter().chain(meta.trackers.iter()) {
        let _ = t;
    }

    // Tracker announce loop.
    let tracker_task = {
        let client = client.clone();
        let known = known_peers.clone();
        let shared = shared.clone();
        let peer_id = peer_id;
        let ih = ih_bytes.clone();
        let trackers: Vec<String> = {
            let mut v = magnet_trackers.clone();
            for t in &meta.trackers {
                if !v.contains(t) {
                    v.push(t.clone());
                }
            }
            v
        };
        let item_id = item.id.clone();
        let events_t = events.clone();
        let listen_port = settings.bt_listen_port;
        tokio::spawn(async move {
            let mut first = true;
            let mut interval_secs: u64 = 1800;
            loop {
                if shared.cancel.is_cancelled() {
                    break;
                }
                let have_all = shared.all_needed_have();
                let uploaded = shared.uploaded.load(Ordering::SeqCst);
                let downloaded = shared.downloaded_payload.load(Ordering::SeqCst);
                let left: u64 = if have_all {
                    0
                } else {
                    shared
                        .meta
                        .total
                        .saturating_sub(shared.verified_downloaded() + downloaded)
                };
                let event = if first { "started" } else { "none" };
                for tr in &trackers {
                    if let Ok((peers, iv)) = announce_once(
                        &client,
                        tr,
                        &ih,
                        &peer_id,
                        listen_port,
                        downloaded,
                        left,
                        uploaded,
                        event,
                    )
                    .await
                    {
                        let mut set = known.lock().unwrap();
                        for p in peers {
                            set.insert(p);
                        }
                        interval_secs = iv;
                    }
                }
                first = false;
                let _ = &item_id;
                let _ = &events_t;
                let wait = (interval_secs / 2).max(30);
                let mut slept = 0u64;
                while slept < wait {
                    if shared.cancel.is_cancelled() {
                        return;
                    }
                    tokio::time::sleep(Duration::from_secs(5)).await;
                    slept += 5;
                }
            }
        })
    };

    // Incoming peer listener.
    let listener_task = {
        let shared = shared.clone();
        let peer_id = peer_id;
        let ih = ih_bytes.clone();
        let max_peers = settings.bt_max_peers.max(1);
        let listen_port = settings.bt_listen_port;
        let active_count = Arc::new(AtomicUsize::new(0));
        let events_l = events.clone();
        let item_id = item.id.clone();
        tokio::spawn(async move {
            let listener = match TcpListener::bind(("0.0.0.0", listen_port)).await {
                Ok(l) => l,
                Err(_) => return,
            };
            loop {
                if shared.cancel.is_cancelled() {
                    break;
                }
                match tokio::time::timeout(Duration::from_secs(2), listener.accept()).await {
                    Ok(Ok((stream, addr))) => {
                        if active_count.load(Ordering::SeqCst) >= max_peers {
                            continue;
                        }
                        let shared = shared.clone();
                        let ih = ih.clone();
                        let counter = active_count.clone();
                        let events_c = events_l.clone();
                        let item_id = item_id.clone();
                        tokio::spawn(async move {
                            counter.fetch_add(1, Ordering::SeqCst);
                            session(stream, addr, ih, peer_id, shared, false, events_c, item_id)
                                .await;
                            counter.fetch_sub(1, Ordering::SeqCst);
                        });
                    }
                    Ok(Err(_)) => tokio::time::sleep(Duration::from_millis(200)).await,
                    Err(_) => {}
                }
            }
        })
    };

    // Outgoing connection manager.
    let manager_task = {
        let known = known_peers.clone();
        let shared = shared.clone();
        let peer_id = peer_id;
        let ih = ih_bytes.clone();
        let max_peers = settings.bt_max_peers.max(1);
        let events_m = events.clone();
        let item_id = item.id.clone();
        tokio::spawn(async move {
            let mut active: HashSet<SocketAddr> = HashSet::new();
            let mut handles: HashMap<SocketAddr, tokio::task::JoinHandle<()>> = HashMap::new();
            loop {
                if shared.cancel.is_cancelled() {
                    break;
                }
                // reap
                let done: Vec<SocketAddr> = handles
                    .iter()
                    .filter(|(_, h)| h.is_finished())
                    .map(|(a, _)| *a)
                    .collect();
                for a in done {
                    handles.remove(&a);
                    active.remove(&a);
                }
                if active.len() < max_peers {
                    let candidates: Vec<SocketAddr> = {
                        let set = known.lock().unwrap();
                        set.iter()
                            .copied()
                            .filter(|a| !active.contains(a))
                            .take(max_peers - active.len())
                            .collect()
                    };
                    for addr in candidates {
                        active.insert(addr);
                        let shared = shared.clone();
                        let ih = ih.clone();
                        let events_c = events_m.clone();
                        let item_id = item_id.clone();
                        let h = tokio::spawn(async move {
                            match tokio::time::timeout(
                                Duration::from_secs(10),
                                TcpStream::connect(addr),
                            )
                            .await
                            {
                                Ok(Ok(stream)) => {
                                    session(
                                        stream, addr, ih, peer_id, shared, true, events_c, item_id,
                                    )
                                    .await;
                                }
                                _ => {}
                            }
                        });
                        handles.insert(addr, h);
                    }
                }
                tokio::time::sleep(Duration::from_secs(2)).await;
            }
            for (_, h) in handles {
                let _ = h.await;
            }
        })
    };

    let _ = events.send(EngineEvent::StatusChanged {
        id: item.id.clone(),
        status: if shared.all_needed_have()
            && shared.mode.load(Ordering::SeqCst) == TORRENT_MODE_DOWNLOAD_ONLY
        {
            DlStatus::Completed
        } else if shared.all_needed_have() {
            DlStatus::Seeding
        } else {
            DlStatus::Downloading
        },
        error: String::new(),
    });

    // Main supervision loop: snap updates, seed limits.
    let seed_started = Instant::now();
    let mut announced_seeding = shared.all_needed_have();
    loop {
        if cancel.is_cancelled() {
            break;
        }
        let vd = shared.verified_downloaded();
        let uploaded = shared.uploaded.load(Ordering::SeqCst);
        {
            let mut s = snap.lock().unwrap();
            s.downloaded = vd;
            s.uploaded = uploaded;
            s.total_size = selected_total;
            s.peers = known_peers.lock().unwrap().len().min(999);
            let have = shared.have.lock().unwrap();
            let seeds = have.iter().filter(|h| **h).count();
            s.seeds = seeds;
        }
        let complete = shared.all_needed_have();
        // Download-only: finish instead of seeding once complete.
        if complete && shared.mode.load(Ordering::SeqCst) == TORRENT_MODE_DOWNLOAD_ONLY {
            cancel.cancel();
            break;
        }
        if complete && !announced_seeding {
            announced_seeding = true;
            let _ = events.send(EngineEvent::StatusChanged {
                id: item.id.clone(),
                status: DlStatus::Seeding,
                error: String::new(),
            });
            cancel_seed_logger(events, &item.id, "Download complete — seeding");
        }
        if complete {
            let ratio = if selected_total > 0 {
                uploaded as f64 / selected_total as f64
            } else {
                0.0
            };
            let time_hit = settings.bt_seed_minutes > 0
                && seed_started.elapsed().as_secs() >= settings.bt_seed_minutes * 60;
            let ratio_hit = settings.bt_seed_ratio > 0.0 && ratio >= settings.bt_seed_ratio;
            if time_hit || ratio_hit {
                cancel.cancel();
                break;
            }
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }

    let was_cancelled = cancel.is_cancelled();
    let complete = shared.all_needed_have();
    tracker_task.abort();
    listener_task.abort();
    let _ = manager_task.await;

    // Final counts into snapshot/item for persistence.
    {
        let mut s = snap.lock().unwrap();
        s.downloaded = shared.verified_downloaded();
        s.uploaded = shared.uploaded.load(Ordering::SeqCst);
        s.total_size = selected_total;
    }
    item.downloaded = shared.verified_downloaded();
    item.uploaded = shared.uploaded.load(Ordering::SeqCst);
    // Flush files.
    for f in &shared.files {
        let _ = f.sync_all();
    }

    if was_cancelled && !complete {
        RunOutcome::Paused
    } else if complete {
        // If we cancelled because of seed limits, that's still Completed.
        RunOutcome::Completed
    } else {
        RunOutcome::Paused
    }
}

fn cancel_seed_logger(events: &EventSender, id: &str, line: &str) {
    let _ = events.send(EngineEvent::Log {
        id: id.to_string(),
        line: line.to_string(),
    });
}

// ---------------------------------------------------------------- session

#[allow(clippy::too_many_arguments)]
async fn session(
    stream: TcpStream,
    addr: SocketAddr,
    info_hash: Vec<u8>,
    peer_id: [u8; 20],
    shared: Arc<Shared>,
    we_initiate: bool,
    events: EventSender,
    item_id: String,
) {
    let (mut reader, mut writer) = stream.into_split();
    // Handshake.
    if we_initiate {
        if writer
            .write_all(&handshake_bytes(&info_hash, &peer_id, true))
            .await
            .is_err()
        {
            return;
        }
        let Ok((their_hash, _tid, _res)) =
            tokio::time::timeout(Duration::from_secs(10), read_handshake(&mut reader))
                .await
                .unwrap_or(Err("timeout".into()))
        else {
            return;
        };
        if their_hash != info_hash {
            return;
        }
    } else {
        let Ok((their_hash, _tid, _res)) =
            tokio::time::timeout(Duration::from_secs(10), read_handshake(&mut reader))
                .await
                .unwrap_or(Err("timeout".into()))
        else {
            return;
        };
        if their_hash != info_hash {
            return;
        }
        if writer
            .write_all(&handshake_bytes(&info_hash, &peer_id, true))
            .await
            .is_err()
        {
            return;
        }
    }
    // Extended handshake.
    let _ = send_msg(&mut writer, Some(20), &extended_handshake_payload()).await;

    let peer_key = format!("{addr}");
    let mut peer_has: Vec<bool> = vec![false; shared.meta.pieces.len()];
    let mut sent_have: HashSet<usize> = HashSet::new();
    let mut choked_by_peer = true;
    let mut interested_sent = false;
    let mut outstanding: HashMap<(usize, usize), Instant> = HashMap::new();
    let mut last_keepalive = Instant::now();

    // Send our bitfield. (Collect first, drop the lock, then await I/O so
    // the session future stays Send.)
    {
        let (bf, initially_have): (Vec<u8>, Vec<usize>) = {
            let have = shared.have.lock().unwrap();
            let nbytes = have.len().div_ceil(8);
            let mut bf = vec![0u8; nbytes];
            let mut initially_have = Vec::new();
            for (i, h) in have.iter().enumerate() {
                if *h {
                    bf[i / 8] |= 0x80 >> (i % 8);
                    initially_have.push(i);
                }
            }
            (bf, initially_have)
        };
        if send_msg(&mut writer, Some(5), &bf).await.is_err() {
            return;
        }
        for i in initially_have {
            sent_have.insert(i);
        }
    }

    loop {
        if shared.cancel.is_cancelled() {
            break;
        }
        // Periodic work before blocking on read.
        let complete = shared.all_needed_have();
        // Interested?
        let peer_useful = peer_has
            .iter()
            .enumerate()
            .any(|(i, h)| *h && shared.needed[i] && !shared.have.lock().unwrap()[i]);
        if peer_useful && !interested_sent {
            let _ = send_msg(&mut writer, Some(2), &[]).await;
            interested_sent = true;
        }
        // Announce newly completed pieces (lock dropped before any await).
        {
            let new_pieces: Vec<usize> = {
                let have = shared.have.lock().unwrap();
                have.iter()
                    .enumerate()
                    .filter(|(i, h)| **h && !sent_have.contains(i))
                    .map(|(i, _)| i)
                    .collect()
            };
            for i in new_pieces {
                let mut payload = Vec::with_capacity(4);
                payload.extend_from_slice(&(i as u32).to_be_bytes());
                let _ = send_msg(&mut writer, Some(4), &payload).await;
                sent_have.insert(i);
            }
        }
        // Request blocks when unchoked and still downloading.
        // Upload-only mode never requests new pieces (it only serves).
        if !complete
            && !choked_by_peer
            && shared.mode.load(Ordering::SeqCst) != TORRENT_MODE_UPLOAD_ONLY
        {
            // Expire stale outstanding.
            let expired: Vec<(usize, usize)> = outstanding
                .iter()
                .filter(|(_, t)| t.elapsed() > Duration::from_secs(60))
                .map(|(k, _)| *k)
                .collect();
            for k in expired {
                outstanding.remove(&k);
                shared.in_flight.lock().unwrap().remove(&k);
            }
            let mut slots = 6usize.saturating_sub(outstanding.len());
            while slots > 0 {
                let Some((piece, begin)) = pick_block(&shared, &peer_has, &outstanding) else {
                    break;
                };
                let piece_u32 = piece as u32;
                let mut payload = Vec::with_capacity(12);
                payload.extend_from_slice(&piece_u32.to_be_bytes());
                payload.extend_from_slice(&(begin as u32).to_be_bytes());
                payload.extend_from_slice(&(shared.block_len(piece, begin) as u32).to_be_bytes());
                if send_msg(&mut writer, Some(6), &payload).await.is_err() {
                    return cleanup_peer(&shared, &peer_has, &peer_key);
                }
                outstanding.insert((piece, begin), Instant::now());
                shared
                    .in_flight
                    .lock()
                    .unwrap()
                    .insert((piece, begin), Instant::now());
                slots -= 1;
            }
        }
        if last_keepalive.elapsed() > Duration::from_secs(90) {
            if send_keepalive(&mut writer).await.is_err() {
                break;
            }
            last_keepalive = Instant::now();
        }

        // Read one message with a short timeout so periodic work stays alive.
        let msg = tokio::time::timeout(Duration::from_millis(400), read_msg(&mut reader)).await;
        let msg = match msg {
            Err(_) => continue, // timeout: loop periodic work
            Ok(Err(_)) => break,
            Ok(Ok(m)) => m,
        };
        match msg {
            PeerMsg::KeepAlive => {}
            PeerMsg::Choke => choked_by_peer = true,
            PeerMsg::Unchoke => choked_by_peer = false,
            PeerMsg::Interested => {
                // We never choke anyone: serve requests (handled below).
            }
            PeerMsg::NotInterested => {}
            PeerMsg::Have(p) => {
                let p = p as usize;
                if p < peer_has.len() && !peer_has[p] {
                    peer_has[p] = true;
                    shared.avail.lock().unwrap()[p] += 1;
                }
            }
            PeerMsg::Bitfield(bf) => {
                for (i, has) in peer_has.iter_mut().enumerate() {
                    let byte = bf.get(i / 8).copied().unwrap_or(0);
                    let val = byte & (0x80 >> (i % 8)) != 0;
                    if val && !*has {
                        shared.avail.lock().unwrap()[i] += 1;
                    } else if !val && *has {
                        let mut av = shared.avail.lock().unwrap();
                        av[i] = av[i].saturating_sub(1);
                    }
                    *has = val;
                }
            }
            PeerMsg::Request {
                index,
                begin,
                length,
            } => {
                let piece = index as usize;
                let begin = begin as usize;
                let length = length as usize;
                // Download-only mode never serves pieces to peers.
                if piece < shared.meta.pieces.len()
                    && length <= 128 * 1024
                    && shared.mode.load(Ordering::SeqCst) != TORRENT_MODE_DOWNLOAD_ONLY
                {
                    let have_it = shared.have.lock().unwrap()[piece];
                    if have_it
                        && begin < shared.block_len(piece, 0) + shared.meta.piece_len as usize
                    {
                        let data = shared.read_at_global(
                            piece as u64 * shared.meta.piece_len + begin as u64,
                            length,
                        );
                        shared.global_up.acquire(data.len()).await;
                        shared.per_up.acquire(data.len()).await;
                        let mut payload = Vec::with_capacity(8 + data.len());
                        payload.extend_from_slice(&index.to_be_bytes());
                        payload.extend_from_slice(&(begin as u32).to_be_bytes());
                        payload.extend_from_slice(&data);
                        if send_msg(&mut writer, Some(7), &payload).await.is_err() {
                            break;
                        }
                        shared
                            .uploaded
                            .fetch_add(data.len() as u64, Ordering::SeqCst);
                    }
                }
            }
            PeerMsg::Piece { index, begin, data } => {
                let piece = index as usize;
                let begin = begin as usize;
                shared.global_down.acquire(data.len()).await;
                shared.per_down.acquire(data.len()).await;
                outstanding.remove(&(piece, begin));
                shared.in_flight.lock().unwrap().remove(&(piece, begin));
                if piece >= shared.meta.pieces.len() {
                    continue;
                }
                if shared
                    .write_at_global(piece as u64 * shared.meta.piece_len + begin as u64, &data)
                    .is_err()
                {
                    continue;
                }
                shared
                    .downloaded_payload
                    .fetch_add(data.len() as u64, Ordering::SeqCst);
                let mut completed_piece = false;
                {
                    let mut bd = shared.block_done.lock().unwrap();
                    if begin / (16 * 1024) < bd[piece].len() {
                        bd[piece][begin / (16 * 1024)] = true;
                    }
                    if bd[piece].iter().all(|b| *b) {
                        completed_piece = true;
                    }
                }
                if completed_piece {
                    if verify_piece(&shared, piece) {
                        shared.have.lock().unwrap()[piece] = true;
                        let _ = events.send(EngineEvent::Log {
                            id: item_id.clone(),
                            line: format!("Piece {piece} verified"),
                        });
                    } else {
                        // Bad piece: reset its blocks and re-request.
                        let mut bd = shared.block_done.lock().unwrap();
                        for b in bd[piece].iter_mut() {
                            *b = false;
                        }
                        let _ = events.send(EngineEvent::Log {
                            id: item_id.clone(),
                            line: format!("Piece {piece} hash mismatch — re-requesting"),
                        });
                    }
                }
            }
            PeerMsg::Cancel {
                index,
                begin,
                length: _,
            } => {
                let mut payload = Vec::with_capacity(12);
                payload.extend_from_slice(&index.to_be_bytes());
                payload.extend_from_slice(&begin.to_be_bytes());
                payload.extend_from_slice(&0u32.to_be_bytes());
                let _ = payload;
            }
            PeerMsg::Extended { .. } => {
                // Handshakes / ut_metadata offers ignored outside metadata fetch.
            }
            PeerMsg::Unknown(_) => {}
        }
    }
    cleanup_peer(&shared, &peer_has, &peer_key);
}

fn cleanup_peer(shared: &Arc<Shared>, peer_has: &[bool], peer_key: &str) {
    let mut av = shared.avail.lock().unwrap();
    for (i, h) in peer_has.iter().enumerate() {
        if *h {
            av[i] = av[i].saturating_sub(1);
        }
    }
    drop(av);
    let mut inflight = shared.in_flight.lock().unwrap();
    inflight.retain(|_, _| true);
    let _ = peer_key;
    // Per-session outstanding blocks are released by expiry in pick logic
    // (in-flight entries older than 60s are recycled by other sessions).
    let _ = &inflight;
}

fn verify_piece(shared: &Shared, piece: usize) -> bool {
    let plen = shared.piece_len_of(piece) as usize;
    let data = shared.read_at_global(piece as u64 * shared.meta.piece_len, plen);
    let hash = Sha1::digest(&data);
    hash.as_slice() == shared.meta.pieces[piece]
}

/// Rarest-first block picker honoring peer bitfield, completion and
/// in-flight state. Returns (piece, block_begin_offset).
fn pick_block(
    shared: &Shared,
    peer_has: &[bool],
    outstanding: &HashMap<(usize, usize), Instant>,
) -> Option<(usize, usize)> {
    let have = shared.have.lock().unwrap();
    let avail = shared.avail.lock().unwrap();
    let block_done = shared.block_done.lock().unwrap();
    let inflight = shared.in_flight.lock().unwrap();
    let mut best: Option<(usize, usize, usize)> = None; // (piece, begin, avail)
    for piece in 0..shared.meta.pieces.len() {
        if !shared.needed[piece] || have[piece] || !peer_has[piece] {
            continue;
        }
        let nblocks = block_done[piece].len();
        for b in 0..nblocks {
            if block_done[piece][b] {
                continue;
            }
            let begin = b * 16 * 1024;
            let key = (piece, begin);
            if outstanding.contains_key(&key) {
                continue;
            }
            if let Some(t) = inflight.get(&key) {
                if t.elapsed() < Duration::from_secs(45) {
                    continue;
                }
            }
            let a = avail[piece] as usize;
            match best {
                None => best = Some((piece, begin, a)),
                Some((_, _, ba)) if a < ba => best = Some((piece, begin, a)),
                _ => {}
            }
            break; // first missing block of this piece is enough for rarity ranking
        }
    }
    best.map(|(p, b, _)| (p, b))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dict(pairs: Vec<(&[u8], BValue)>) -> BValue {
        BValue::Dict(pairs.into_iter().map(|(k, v)| (k.to_vec(), v)).collect())
    }

    #[test]
    fn bencode_roundtrip() {
        let v = dict(vec![
            (
                b"announce",
                BValue::Bytes(b"http://tracker.example/announce".to_vec()),
            ),
            (
                b"info",
                dict(vec![
                    (b"name", BValue::Bytes(b"hello.txt".to_vec())),
                    (b"piece length", BValue::Int(16384)),
                    (b"length", BValue::Int(5)),
                    (b"pieces", BValue::Bytes(vec![0xAB; 20])),
                ]),
            ),
        ]);
        let mut enc = Vec::new();
        bencode(&v, &mut enc);
        let mut pos = 0;
        let back = bdecode(&enc, &mut pos).unwrap();
        assert_eq!(back, v);
        assert_eq!(pos, enc.len());
    }

    #[test]
    fn parse_synthetic_torrent() {
        let info = dict(vec![
            (b"name", BValue::Bytes(b"hello.txt".to_vec())),
            (b"piece length", BValue::Int(16384)),
            (b"length", BValue::Int(5)),
            (b"pieces", BValue::Bytes(vec![0xAB; 20])),
        ]);
        let root = dict(vec![
            (
                b"announce",
                BValue::Bytes(b"http://tracker.example/announce".to_vec()),
            ),
            (b"info", info.clone()),
        ]);
        let mut enc = Vec::new();
        bencode(&root, &mut enc);
        let (meta, hash) = parse_torrent_bytes(&enc).unwrap();
        assert_eq!(meta.name, "hello.txt");
        assert!(meta.single_file);
        assert_eq!(meta.total, 5);
        assert_eq!(meta.files.len(), 1);
        assert_eq!(meta.pieces.len(), 1);
        let mut info_enc = Vec::new();
        bencode(&info, &mut info_enc);
        let expected: String = Sha1::digest(&info_enc)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        assert_eq!(hash, expected);
        assert_eq!(meta.info_hash, expected);
        assert_eq!(
            meta.trackers,
            vec!["http://tracker.example/announce".to_string()]
        );
    }

    #[test]
    fn magnet_parsing() {
        let (hex, trackers, name) = parse_magnet(
            "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567&tr=http%3A%2F%2Ftracker.example%2Fannounce&dn=Hello%20World",
        )
        .unwrap();
        assert_eq!(hex, "0123456789abcdef0123456789abcdef01234567");
        assert_eq!(trackers.len(), 1);
        assert_eq!(name.as_deref(), Some("Hello World"));
        // base32 zero hash
        let zeros = normalize_info_hash("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA").unwrap();
        assert_eq!(zeros, "0".repeat(40));
    }
}
