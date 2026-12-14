//! Small shared helpers: formatting, ids, filename guessing, paths.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

pub fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

static ID_COUNTER: AtomicU64 = AtomicU64::new(0);

/// UUID-shaped id without a uuid dependency: time + pid + counter hashed.
pub fn new_id() -> String {
    let c = ID_COUNTER.fetch_add(1, Ordering::Relaxed);
    let t = now_ms();
    let pid = std::process::id() as u64;
    let mut x =
        t ^ (pid.wrapping_mul(0x9E37_79B9_7F4A_7C15)) ^ c.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x ^= x >> 12;
    x ^= x << 25;
    x ^= x >> 27;
    let a = x.wrapping_mul(0x2545_F491_4F6C_DD1D);
    let b = t ^ a.rotate_left(21) ^ c.wrapping_mul(0x94D0_49BB_1331_11EB);
    format!(
        "{:08x}-{:04x}-4{:03x}-{:04x}-{:012x}",
        (a >> 32) as u32,
        (a >> 16) as u16,
        (a & 0x0fff) as u16,
        ((b >> 48) & 0x3fff) as u16 | 0x8000,
        b & 0xffff_ffff_ffff
    )
}

/// `%LOCALAPPDATA%\Diffract`, honouring `DIFFRACT_HOME` (tests / portable).
/// Falls back to `<exe dir>\.diffract`.
pub fn data_dir() -> PathBuf {
    if let Ok(v) = std::env::var("DIFFRACT_HOME") {
        if !v.trim().is_empty() {
            return PathBuf::from(v);
        }
    }
    if let Ok(base) = std::env::var("LOCALAPPDATA") {
        return PathBuf::from(base).join("Diffract");
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            return dir.join(".diffract");
        }
    }
    PathBuf::from(".diffract")
}

pub fn format_bytes(n: u64) -> String {
    format_bytes_f64(n as f64)
}

pub fn format_bytes_f64(n: f64) -> String {
    const UNITS: [&str; 7] = ["B", "KiB", "MiB", "GiB", "TiB", "PiB", "EiB"];
    if !(n > 0.0) {
        return "0 B".to_string();
    }
    let mut v = n;
    let mut i = 0usize;
    while v >= 1024.0 && i < UNITS.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{} B", v as u64)
    } else if v >= 100.0 {
        format!("{v:.0} {}", UNITS[i])
    } else if v >= 10.0 {
        format!("{v:.1} {}", UNITS[i])
    } else {
        format!("{v:.2} {}", UNITS[i])
    }
}

pub fn format_speed(bps: f64) -> String {
    if bps <= 0.0 {
        return "—".to_string();
    }
    format!("{}/s", format_bytes_f64(bps))
}

/// `45s` / `12m 03s` / `3h 05m` / `2d 4h` / `—`.
pub fn format_eta(secs: f64) -> String {
    if !secs.is_finite() || secs < 0.0 {
        return "—".to_string();
    }
    let s = secs as u64;
    if s < 60 {
        return format!("{s}s");
    }
    let m = s / 60;
    if m < 60 {
        return format!("{m}m {:02}s", s % 60);
    }
    let h = m / 60;
    if h < 24 {
        return format!("{h}h {:02}m", m % 60);
    }
    format!("{}d {}h", h / 24, h % 24)
}

pub fn format_datetime(ts: i64) -> String {
    use chrono::TimeZone;
    chrono::Local
        .timestamp_opt(ts, 0)
        .single()
        .map(|d| d.format("%Y-%m-%d %H:%M").to_string())
        .unwrap_or_else(|| "—".to_string())
}

/// Shorten a display string to at most `max_chars` characters,
/// appending an ellipsis when truncated (keeps list cells on one line).
pub fn ellipsize(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        return s.to_string();
    }
    let take = max_chars.saturating_sub(1);
    let mut out: String = s.chars().take(take).collect();
    out.push('…');
    out
}

pub fn sanitize_filename(name: &str) -> String {
    let replaced: String = name
        .chars()
        .map(|c| {
            if matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
                || (c as u32) < 0x20
            {
                '_'
            } else {
                c
            }
        })
        .collect();
    let trimmed = replaced.trim().trim_end_matches(['.', ' ']).to_string();
    if trimmed.is_empty() || trimmed == "." || trimmed == ".." {
        "download".to_string()
    } else {
        trimmed.chars().take(240).collect()
    }
}

pub fn ext_of(name: &str) -> String {
    Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
}

/// Percent-decode a URL path segment as UTF-8 lossy (paths: no `+` handling).
pub fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("");
            if let Ok(v) = u8::from_str_radix(hex, 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Best-guess filename for a URL: last path segment, percent-decoded.
pub fn guess_filename(url: &str) -> String {
    let no_frag = url.split('#').next().unwrap_or(url);
    let no_query = no_frag.split('?').next().unwrap_or(no_frag);
    let last = no_query.rsplit('/').next().unwrap_or("");
    let decoded = percent_decode(last);
    if decoded.is_empty() {
        "download".to_string()
    } else {
        sanitize_filename(&decoded)
    }
}

/// Parse a Content-Disposition `filename=` / `filename*=` value.
pub fn filename_from_disposition(cd: &str) -> Option<String> {
    let lower = cd.to_ascii_lowercase();
    if let Some(pos) = lower.find("filename*=") {
        let rest = &cd[pos + "filename*=".len()..];
        let rest = rest.trim().trim_start_matches('"');
        let parts: Vec<&str> = rest.split('\'').collect();
        let enc = if parts.len() >= 3 { parts[2] } else { rest };
        let enc = enc
            .split(';')
            .next()
            .unwrap_or(enc)
            .trim()
            .trim_matches('"');
        let name = percent_decode(enc);
        if !name.is_empty() {
            return Some(sanitize_filename(&name));
        }
    }
    if let Some(pos) = lower.find("filename=") {
        let rest = cd[pos + "filename=".len()..].trim();
        let rest = if let Some(stripped) = rest.strip_prefix('"') {
            stripped.split('"').next().unwrap_or(stripped)
        } else {
            rest.split(';').next().unwrap_or(rest).trim()
        };
        if !rest.is_empty() {
            return Some(sanitize_filename(rest));
        }
    }
    None
}

/// Extract the (lowercase) host from a URL, if it has one.
pub fn url_host(url: &str) -> Option<String> {
    if let Ok(u) = url::Url::parse(url) {
        if let Some(h) = u.host_str() {
            return Some(h.to_ascii_lowercase());
        }
    }
    // Fallback for slightly malformed input with an explicit scheme.
    let rest = url.split("://").nth(1)?;
    let host = rest.split('/').next().unwrap_or("");
    let host = host.rsplit('@').next().unwrap_or(host);
    let host = host.split(':').next().unwrap_or(host);
    if host.is_empty() {
        None
    } else {
        Some(host.to_ascii_lowercase())
    }
}

/// Parse a capture-rule size field into MiB. Plain numbers are MiB
/// (`100` = 100 MiB); suffixed values (`512KiB`, `1.5GiB`, `200MB`)
/// are converted from bytes. Empty / `0` / `any` means "no limit".
pub fn parse_size_mib(text: &str) -> Option<f64> {
    let t = text.trim().to_ascii_lowercase();
    if t.is_empty() || t == "any" || t == "none" || t == "0" {
        return Some(0.0);
    }
    if t.chars().any(|c| c.is_ascii_alphabetic()) {
        parse_rate(&t).map(|b| b / 1_048_576.0)
    } else {
        t.parse::<f64>().ok()
    }
}

/// Format a MiB value for a settings field (`0` -> empty = no limit).
pub fn format_size_mib(mib: f64) -> String {
    if mib <= 0.0 {
        String::new()
    } else if (mib - mib.round()).abs() < 0.001 {
        format!("{}", mib.round() as u64)
    } else {
        format!("{mib:.1}")
    }
}

/// Parse `10MiB/s`, `500KBps`, `1024`, `1.5G` into bytes/sec.
pub fn parse_rate(s: &str) -> Option<f64> {
    let t = s.trim().to_ascii_lowercase().replace(' ', "");
    let t = t
        .strip_suffix("/s")
        .or_else(|| t.strip_suffix("bps"))
        .or_else(|| t.strip_suffix("ps"))
        .unwrap_or(&t)
        .to_string();
    const SUFFIXES: [(&str, f64); 17] = [
        ("eib", 1_152_921_504_606_846_976.0),
        ("pib", 1_125_899_906_842_624.0),
        ("tib", 1_099_511_627_776.0),
        ("gib", 1_073_741_824.0),
        ("mib", 1_048_576.0),
        ("kib", 1024.0),
        ("eb", 1e18),
        ("pb", 1e15),
        ("tb", 1e12),
        ("gb", 1e9),
        ("mb", 1e6),
        ("kb", 1e3),
        ("k", 1e3),
        ("m", 1e6),
        ("g", 1e9),
        ("b", 1.0),
        ("", 1.0),
    ];
    for (suf, mult) in SUFFIXES {
        if t.ends_with(suf) && t.len() > suf.len() {
            if let Ok(v) = t[..t.len() - suf.len()].parse::<f64>() {
                return Some(v * mult);
            }
        }
    }
    t.parse::<f64>().ok()
}

/// Human-friendly reverse of parse_rate for settings fields.
pub fn format_rate_input(bps: u64) -> String {
    if bps == 0 {
        return String::new();
    }
    if bps % (1 << 20) == 0 {
        format!("{} MiB/s", bps >> 20)
    } else if bps % 1024 == 0 {
        format!("{} KiB/s", bps / 1024)
    } else {
        format!("{bps} B/s")
    }
}

/// File-type classification used for row badges + auto categories.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileKind {
    Video,
    Audio,
    Image,
    Archive,
    Document,
    Program,
    Torrent,
    Playlist,
    Other,
}

pub fn file_kind(name: &str) -> FileKind {
    match ext_of(name).as_str() {
        "mp4" | "mkv" | "mov" | "avi" | "wmv" | "webm" | "m4v" | "mpg" | "mpeg" | "flv" | "3gp"
        | "ts" | "m2ts" => FileKind::Video,
        "mp3" | "flac" | "wav" | "ogg" | "aac" | "m4a" | "opus" | "aiff" => FileKind::Audio,
        "jpg" | "jpeg" | "png" | "gif" | "webp" | "bmp" | "tiff" | "tif" | "svg" | "ico"
        | "avif" | "heic" => FileKind::Image,
        "zip" | "rar" | "7z" | "tar" | "gz" | "bz2" | "xz" | "iso" | "zst" => FileKind::Archive,
        "pdf" | "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "txt" | "rtf" | "odt"
        | "epub" | "md" => FileKind::Document,
        "exe" | "msi" | "appx" | "apk" | "deb" | "rpm" | "bat" | "ps1" | "dmg" => FileKind::Program,
        "torrent" => FileKind::Torrent,
        "m3u" | "m3u8" | "pls" => FileKind::Playlist,
        _ => FileKind::Other,
    }
}

pub fn kind_label(kind: FileKind) -> &'static str {
    match kind {
        FileKind::Video => "Video",
        FileKind::Audio => "Audio",
        FileKind::Image => "Image",
        FileKind::Archive => "Archive",
        FileKind::Document => "Document",
        FileKind::Program => "Program",
        FileKind::Torrent => "Torrent",
        FileKind::Playlist => "Playlist",
        FileKind::Other => "File",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rates() {
        assert_eq!(parse_rate("10MiB/s"), Some(10.0 * 1048576.0));
        assert_eq!(parse_rate("500KB"), Some(500_000.0));
        assert_eq!(parse_rate("1024"), Some(1024.0));
        assert_eq!(parse_rate("junk"), None);
        assert_eq!(parse_rate("2m"), Some(2_000_000.0));
    }
    #[test]
    fn sizes_and_hosts() {
        assert_eq!(parse_size_mib("100"), Some(100.0));
        assert_eq!(parse_size_mib(""), Some(0.0));
        assert_eq!(parse_size_mib("any"), Some(0.0));
        assert_eq!(parse_size_mib("1.5GiB"), Some(1536.0));
        assert_eq!(parse_size_mib("512KiB"), Some(0.5));
        assert_eq!(
            url_host("https://CDN.Example.COM:8443/a/b.zip").as_deref(),
            Some("cdn.example.com")
        );
        assert_eq!(url_host("magnet:?xt=urn:btih:abc"), None);
    }
    #[test]
    fn names() {
        assert_eq!(guess_filename("https://x.com/a/b%20c.zip?q=1"), "b c.zip");
        assert_eq!(guess_filename("https://x.com/"), "download");
        assert_eq!(sanitize_filename("a/b:c?.txt"), "a_b_c_.txt");
        assert_eq!(
            filename_from_disposition("attachment; filename=\"x y.pdf\"").as_deref(),
            Some("x y.pdf")
        );
        assert_eq!(ellipsize("short", 10), "short");
        assert_eq!(ellipsize("0123456789", 6), "01234…");
    }
}
