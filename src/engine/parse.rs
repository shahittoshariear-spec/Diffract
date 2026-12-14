//! Parsers for playlists (M3U/M3U8), Metalink and HTML site exploration.

use crate::util;

/// Parse an M3U playlist into (title, url) pairs. Relative entries are
/// resolved against `base_url` when given.
pub fn parse_m3u(text: &str, base_url: Option<&str>) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut title = String::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(rest) = line.strip_prefix("#EXTINF:") {
            // `#EXTINF:-1 tvg-id="x",Title` — title after last comma.
            title = match rest.rsplit_once(',') {
                Some((_, t)) => t.trim().to_string(),
                None => String::new(),
            };
            continue;
        }
        if line.starts_with('#') {
            continue;
        }
        let resolved = resolve(line, base_url);
        out.push((title.clone(), resolved));
        title.clear();
    }
    out
}

/// Resolve a possibly-relative URI against a base URL.
pub fn resolve(uri: &str, base: Option<&str>) -> String {
    if let Some(base) = base {
        if let Ok(b) = url::Url::parse(base) {
            if let Ok(joined) = b.join(uri) {
                return joined.to_string();
            }
        }
    }
    uri.to_string()
}

/// Master playlist variant selection: returns the URI with highest
/// BANDWIDTH (or the first variant when bandwidths are absent).
pub fn pick_hls_variant(text: &str) -> Option<String> {
    let mut best: Option<(u64, String)> = None;
    let lines: Vec<&str> = text.lines().collect();
    for (i, line) in lines.iter().enumerate() {
        if line.trim().starts_with("#EXT-X-STREAM-INF:") {
            let mut bw: u64 = 0;
            for part in line
                .split(':')
                .skip(1)
                .collect::<Vec<_>>()
                .join(":")
                .split(',')
            {
                let part = part.trim();
                if let Some(v) = part.strip_prefix("BANDWIDTH=") {
                    bw = v.parse().unwrap_or(0);
                }
            }
            if let Some(uri) = lines[i + 1..].iter().find(|l| {
                let l = l.trim();
                !l.is_empty() && !l.starts_with('#')
            }) {
                let uri = uri.trim().to_string();
                match &best {
                    Some((bbw, _)) if *bbw >= bw => {}
                    _ => best = Some((bw, uri)),
                }
            }
        }
    }
    best.map(|(_, u)| u)
}

/// Explicit AES-128 key + IV for an HLS segment. When the playlist omits
/// `IV`, it is derived from the segment's media sequence number
/// (RFC 8216 §5.2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HlsKey {
    pub uri: String,
    pub iv: [u8; 16],
}

#[derive(Debug, Clone)]
pub struct HlsSegment {
    pub url: String,
    pub key: Option<HlsKey>,
}

#[derive(Debug, Clone, Default)]
pub struct HlsPlan {
    pub segments: Vec<HlsSegment>,
    /// Set when the playlist requests an encryption method we cannot
    /// decode (e.g. SAMPLE-AES); the downloader fails with this text
    /// instead of writing encrypted bytes to disk.
    pub error: Option<String>,
}

/// Parse a media playlist into segments, carrying the active EXT-X-KEY
/// (AES-128 or NONE) and resolving IVs against EXT-X-MEDIA-SEQUENCE.
pub fn parse_hls_plan(text: &str, base_url: &str) -> HlsPlan {
    let mut segments: Vec<HlsSegment> = Vec::new();
    let mut current_key: Option<(String, Option<[u8; 16]>)> = None;
    let mut media_sequence: u64 = 0;
    let mut error: Option<String> = None;
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(rest) = line.strip_prefix("#EXT-X-MEDIA-SEQUENCE:") {
            if let Ok(v) = rest.trim().parse::<u64>() {
                media_sequence = v;
            }
            continue;
        }
        if let Some(rest) = line.strip_prefix("#EXT-X-KEY:") {
            let attrs = parse_attr_list(rest);
            let get = |name: &str| -> Option<String> {
                attrs
                    .iter()
                    .find(|(k, _)| k.eq_ignore_ascii_case(name))
                    .map(|(_, v)| v.clone())
            };
            let method = get("METHOD").unwrap_or_default();
            if method.eq_ignore_ascii_case("NONE") {
                current_key = None;
            } else if method.eq_ignore_ascii_case("AES-128") {
                match get("URI") {
                    Some(uri) if !uri.trim().is_empty() => {
                        let iv = get("IV").and_then(|v| parse_iv(&v));
                        current_key = Some((resolve(uri.trim(), Some(base_url)), iv));
                    }
                    _ => {
                        error = Some("AES-128 key has no URI".to_string());
                    }
                }
            } else if !method.is_empty() {
                error = Some(format!("Unsupported HLS encryption method: {method}"));
            }
            continue;
        }
        if line.starts_with('#') {
            continue;
        }
        let url = resolve(line, Some(base_url));
        let seq = media_sequence + segments.len() as u64;
        let key = current_key.as_ref().map(|(uri, iv)| {
            let iv = iv.unwrap_or_else(|| {
                let mut v = [0u8; 16];
                v[8..16].copy_from_slice(&seq.to_be_bytes());
                v
            });
            HlsKey {
                uri: uri.clone(),
                iv,
            }
        });
        segments.push(HlsSegment { url, key });
    }
    HlsPlan { segments, error }
}

/// Parse an HLS attribute list (`KEY=VALUE,KEY="quoted,value"`).
fn parse_attr_list(s: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let bytes = s.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        while i < bytes.len() && (bytes[i] == b',' || bytes[i].is_ascii_whitespace()) {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let key_start = i;
        while i < bytes.len() && bytes[i] != b'=' && bytes[i] != b',' {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != b'=' {
            continue;
        }
        let key = s[key_start..i].trim().to_ascii_uppercase();
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let value = if i < bytes.len() && bytes[i] == b'"' {
            i += 1;
            let start = i;
            while i < bytes.len() && bytes[i] != b'"' {
                i += 1;
            }
            let v = s[start..i.min(s.len())].to_string();
            if i < bytes.len() {
                i += 1;
            }
            v
        } else {
            let start = i;
            while i < bytes.len() && bytes[i] != b',' {
                i += 1;
            }
            s[start..i].trim().to_string()
        };
        out.push((key, value));
    }
    out
}

fn parse_iv(s: &str) -> Option<[u8; 16]> {
    let t = s.trim();
    let h = t
        .strip_prefix("0x")
        .or_else(|| t.strip_prefix("0X"))
        .unwrap_or(t);
    if h.is_empty() || h.len() > 32 {
        return None;
    }
    let padded = format!("{h:0>32}");
    let mut iv = [0u8; 16];
    for i in 0..16 {
        iv[i] = u8::from_str_radix(&padded[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(iv)
}

#[derive(Debug, Clone, Default)]
pub struct MetaFile {
    pub name: String,
    pub size: u64,
    pub checksum: Option<(String, String)>,
    pub mirrors: Vec<String>,
}

/// Minimal Metalink (RFC 5854 `<metalink>`) parser: extracts file name,
/// size, hash and `<url>` mirrors without an XML dependency.
pub fn parse_metalink(text: &str) -> Vec<MetaFile> {
    let mut files = Vec::new();
    let mut rest = text;
    while let Some(start) = find_tag(rest, "<file") {
        let after = &rest[start..];
        let name = attr_value(after, "name").unwrap_or_default();
        let Some(end) = after.find("</file>") else {
            break;
        };
        let body = &after[..end];
        let mut mf = MetaFile {
            name: util::sanitize_filename(&name),
            ..Default::default()
        };
        if let Some(sz) = find_tag(body, "<size") {
            let inner = &body[sz..];
            if let Some(gt) = inner.find('>') {
                if let Some(lt) = inner[gt..].find('<') {
                    mf.size = inner[gt + 1..gt + lt].trim().parse().unwrap_or(0);
                }
            }
        }
        // <hash type="sha256">hex</hash>
        let mut search = body;
        while let Some(hp) = find_tag(search, "<hash") {
            let tag_end = search[hp..]
                .find('>')
                .map(|i| hp + i)
                .unwrap_or(search.len());
            let algo = attr_value(&search[hp..tag_end], "type").unwrap_or_default();
            let value_start = (tag_end + 1).min(search.len());
            let value_end = search[value_start..]
                .find('<')
                .map(|i| value_start + i)
                .unwrap_or(search.len());
            let value = search[value_start..value_end].trim().to_string();
            if !algo.is_empty() && !value.is_empty() {
                mf.checksum = Some((algo, value));
                break;
            }
            search = &search[(tag_end + 1).min(search.len())..];
            if search.is_empty() {
                break;
            }
        }
        // mirrors: <url ...>http://…</url>
        let mut usearch = body;
        while let Some(up) = find_tag(usearch, "<url") {
            let tag_end = usearch[up..]
                .find('>')
                .map(|i| up + i)
                .unwrap_or(usearch.len());
            let value_start = (tag_end + 1).min(usearch.len());
            let value_end = usearch[value_start..]
                .find('<')
                .map(|i| value_start + i)
                .unwrap_or(usearch.len());
            let value = usearch[value_start..value_end].trim().to_string();
            if !value.is_empty() {
                mf.mirrors.push(value);
            }
            if value_end >= usearch.len() {
                break;
            }
            usearch = &usearch[value_end..];
        }
        if !mf.mirrors.is_empty() || !mf.name.is_empty() {
            files.push(mf);
        }
        rest = &after[end + "</file>".len()..];
    }
    files
}

fn find_tag(hay: &str, tag: &str) -> Option<usize> {
    let mut from = 0;
    while let Some(pos) = hay[from..].find(tag) {
        let idx = from + pos;
        let after = &hay[idx + tag.len()..];
        // next char must end the tag name (space, >, /)
        if after.starts_with([' ', '>', '/', '\t', '\r', '\n']) || after.is_empty() {
            return Some(idx);
        }
        from = idx + tag.len();
    }
    None
}

fn attr_value(tag_fragment: &str, attr: &str) -> Option<String> {
    let pat = format!("{attr}=");
    let pos = tag_fragment.find(&pat)?;
    let rest = tag_fragment[pos + pat.len()..].trim_start();
    if let Some(stripped) = rest.strip_prefix('"') {
        stripped.split('"').next().map(|s| s.to_string())
    } else if let Some(stripped) = rest.strip_prefix('\'') {
        stripped.split('\'').next().map(|s| s.to_string())
    } else {
        rest.split([' ', '>', '\t']).next().map(|s| s.to_string())
    }
}

/// Extract absolute links (href/src/action/content) from an HTML page.
pub fn extract_links(html: &str, base_url: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let lower = html.to_ascii_lowercase();
    for attr in ["href=", "src=", "action=", "content=\"http"] {
        let mut from = 0;
        while let Some(pos) = lower[from..].find(attr) {
            let idx = from + pos + attr.len();
            let rest = &html[idx..];
            let rest = rest.trim_start_matches(['"', '\'', ' ']);
            let end = rest
                .find(['"', '\'', ' ', '>', '\n', '\r', '\t'])
                .unwrap_or(rest.len());
            let candidate = rest[..end].trim();
            if !candidate.is_empty()
                && !candidate.starts_with('#')
                && !candidate.starts_with("javascript:")
                && !candidate.starts_with("data:")
                && !candidate.starts_with("mailto:")
            {
                let resolved = resolve(candidate, Some(base_url));
                if resolved.starts_with("http") && !out.contains(&resolved) {
                    out.push(resolved);
                }
            }
            from = idx + 1;
            if from >= lower.len() {
                break;
            }
        }
    }
    out
}

/// Split free-form text into candidate URLs (one per line / whitespace token).
pub fn parse_url_list(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for tok in text.split_whitespace() {
        let t = tok
            .trim()
            .trim_matches(|c| matches!(c, '"' | '\'' | ',' | ';' | '<' | '>'));
        if t.starts_with("http://")
            || t.starts_with("https://")
            || t.starts_with("ftp://")
            || t.starts_with("magnet:?")
        {
            out.push(t.to_string());
        }
    }
    out
}

pub fn looks_like_magnet(s: &str) -> bool {
    s.trim().to_ascii_lowercase().starts_with("magnet:?")
}

pub fn looks_like_m3u8(url: &str) -> bool {
    let u = url
        .split(['?', '#'])
        .next()
        .unwrap_or(url)
        .to_ascii_lowercase();
    u.ends_with(".m3u8")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn m3u() {
        let text = "#EXTM3U\n#EXTINF:-1,Song One\nhttps://x.com/a.mp3\nhttps://x.com/b.mp3\n";
        let v = parse_m3u(text, None);
        assert_eq!(v.len(), 2);
        assert_eq!(v[0].0, "Song One");
    }
    #[test]
    fn metalink() {
        let xml = r#"<metalink><file name="f.zip"><size>123</size><hash type="sha256">abc</hash><url>https://m1/f.zip</url><url>https://m2/f.zip</url></file></metalink>"#;
        let v = parse_metalink(xml);
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].size, 123);
        assert_eq!(v[0].mirrors.len(), 2);
        assert_eq!(v[0].checksum.as_ref().unwrap().1, "abc");
    }
    #[test]
    fn links() {
        let html = r##"<a href="/a.zip">x</a><img src="https://x.com/i.png"><a href="#top">t</a>"##;
        let v = extract_links(html, "https://x.com/dir/page.html");
        assert!(v.contains(&"https://x.com/a.zip".to_string()), "{v:?}");
        assert!(v.contains(&"https://x.com/i.png".to_string()));
    }
    #[test]
    fn variant_pick() {
        let text = "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=100\nlow.m3u8\n#EXT-X-STREAM-INF:BANDWIDTH=900\nmid.m3u8\n";
        assert_eq!(pick_hls_variant(text).as_deref(), Some("mid.m3u8"));
    }
    #[test]
    fn hls_aes128_plan() {
        let text = "#EXTM3U\n#EXT-X-MEDIA-SEQUENCE:7\n#EXT-X-KEY:METHOD=AES-128,URI=\"key.bin\",IV=0x000000000000000000000000000000AB\n#EXTINF:4,\nseg0.ts\n#EXT-X-KEY:METHOD=AES-128,URI=\"https://k.example/k2\"\nseg1.ts\n#EXT-X-KEY:METHOD=NONE\nseg2.ts\n";
        let plan = parse_hls_plan(text, "https://cdn.example/v/index.m3u8");
        assert!(plan.error.is_none());
        assert_eq!(plan.segments.len(), 3);
        let k0 = plan.segments[0].key.as_ref().unwrap();
        assert_eq!(k0.uri, "https://cdn.example/v/key.bin");
        assert_eq!(k0.iv[15], 0xAB);
        // No explicit IV: derived from media sequence (7 + 1 = 8).
        let k1 = plan.segments[1].key.as_ref().unwrap();
        assert_eq!(k1.uri, "https://k.example/k2");
        assert_eq!(k1.iv[15], 8);
        assert!(plan.segments[2].key.is_none());
        // Unsupported encryption is surfaced, not silently ignored.
        let bad = parse_hls_plan(
            "#EXTM3U\n#EXT-X-KEY:METHOD=SAMPLE-AES,URI=\"k\"\nseg.ts\n",
            "https://x/y.m3u8",
        );
        assert!(bad.error.is_some());
    }
}
