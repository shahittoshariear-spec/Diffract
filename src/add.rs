//! Converts an `AddRequest` (GUI dialog, CLI, bridge/browser capture,
//! second-instance forwarding) into a persisted `DownloadItem`.

use std::path::PathBuf;

use crate::bridge::AddRequest;
use crate::engine::parse::{looks_like_m3u8, looks_like_magnet};
use crate::model::{DownloadItem, RequestOpts, SourceKind, auto_category};
use crate::settings::{Settings, torrents_dir};
use crate::util;

pub fn item_from_add_request(req: &AddRequest, settings: &Settings) -> DownloadItem {
    let raw_url = if !req.magnet.is_empty() {
        req.magnet.clone()
    } else {
        req.url.clone()
    };

    let kind: SourceKind;
    let mut torrent_file = req.torrent_file.clone();
    let mut filename: String;

    if !req.torrent_file.is_empty() {
        kind = SourceKind::Torrent;
        let src = PathBuf::from(&req.torrent_file);
        filename = src
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("torrent")
            .to_string();
        // Copy into the data dir so the item survives the source moving.
        if src.is_file() {
            let dir = torrents_dir();
            let _ = std::fs::create_dir_all(&dir);
            let base = util::sanitize_filename(&format!(
                "{}.torrent",
                src.file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("torrent")
            ));
            let dest = dir.join(&base);
            if !dest.exists() {
                let _ = std::fs::copy(&src, &dest);
            }
            torrent_file = dest.to_string_lossy().into_owned();
        }
    } else if looks_like_magnet(&raw_url) {
        kind = SourceKind::Magnet;
        filename = req.filename.clone().if_empty_else(|| {
            crate::engine::torrent::parse_magnet(&raw_url)
                .ok()
                .and_then(|(_, _, dn)| dn)
                .unwrap_or_else(|| "magnet torrent".to_string())
        });
    } else if raw_url.to_ascii_lowercase().starts_with("ftp://") {
        kind = SourceKind::Ftp;
        filename = req
            .filename
            .clone()
            .if_empty_else(|| util::guess_filename(&raw_url));
    } else if looks_like_m3u8(&raw_url) {
        kind = SourceKind::Hls;
        filename = req
            .filename
            .clone()
            .if_empty_else(|| util::guess_filename(&raw_url));
    } else if req.force_ytdlp
        || (settings.yt_dlp_enabled
            && is_site_video_url(&raw_url)
            && crate::platform::find_yt_dlp().is_some())
    {
        // YouTube/Vimeo/social-site pages are not files: hand them to
        // yt-dlp (when installed) which resolves the real media.
        kind = SourceKind::YtDlp;
        filename = req.filename.clone().if_empty_else(|| {
            let g = util::guess_filename(&raw_url);
            if g.is_empty() || g == "watch" || g == "download" || !g.contains('.') {
                "video".to_string()
            } else {
                g
            }
        });
    } else {
        kind = SourceKind::Http;
        filename = req
            .filename
            .clone()
            .if_empty_else(|| util::guess_filename(&raw_url));
    }
    if filename.trim().is_empty() {
        filename = "download".to_string();
    }
    filename = util::sanitize_filename(&filename);

    let category = if !req.category.trim().is_empty() {
        req.category.trim().to_string()
    } else if kind == SourceKind::Torrent || kind == SourceKind::Magnet {
        auto_category("torrent", &settings.categories)
    } else {
        auto_category(&filename, &settings.categories)
    };

    let folder = if !req.folder.trim().is_empty() {
        PathBuf::from(req.folder.trim())
    } else {
        settings.folder_for(&filename, &category)
    };

    let mut item = DownloadItem::new(raw_url.clone(), folder, kind);
    item.filename = filename;
    item.category = category;
    item.comment = req.comment.clone();
    let mut tags: Vec<String> = Vec::new();
    for t in &req.tags {
        let t = t.trim().to_string();
        if !t.is_empty() && !tags.contains(&t) {
            tags.push(t);
        }
    }
    item.tags = tags;
    let mut mirrors: Vec<String> = Vec::new();
    for m in &req.mirrors {
        let m = m.trim().to_string();
        if !m.is_empty() && m != raw_url && !mirrors.contains(&m) {
            mirrors.push(m);
        }
    }
    item.mirrors = mirrors;
    item.connections = req.connections;
    item.speed_limit = req.speed_limit;
    item.priority = req.priority.clamp(-1, 1);
    item.checksum = req.checksum.clone();
    item.magnet = if kind == SourceKind::Magnet {
        raw_url.clone()
    } else {
        req.magnet.clone()
    };
    item.torrent_file = torrent_file;
    // For torrents/magnets the engine replaces the placeholder filename
    // with the real torrent name once metadata is known.
    item.opts = RequestOpts {
        username: req.username.clone(),
        password: req.password.clone(),
        user_agent: req.user_agent.clone(),
        referer: req.referer.clone(),
        cookies: req.cookies.clone(),
        extra_headers: req.extra_headers.clone(),
    };
    item
}

/// Known video/social sites whose page URLs need yt-dlp extraction
/// (FDM's site-download parity). Direct media-file URLs on these
/// hosts still work through yt-dlp's generic extractor.
pub fn is_site_video_url(url: &str) -> bool {
    let host = match crate::util::url_host(url) {
        Some(h) => h,
        None => return false,
    };
    const SITES: [&str; 22] = [
        "youtube.com",
        "youtu.be",
        "youtube-nocookie.com",
        "vimeo.com",
        "twitch.tv",
        "tiktok.com",
        "twitter.com",
        "x.com",
        "instagram.com",
        "facebook.com",
        "fb.watch",
        "reddit.com",
        "dailymotion.com",
        "dai.ly",
        "soundcloud.com",
        "odysee.com",
        "bitchute.com",
        "rumble.com",
        "streamable.com",
        "gfycat.com",
        "ok.ru",
        "weibo.com",
    ];
    SITES
        .iter()
        .any(|d| host == *d || host.ends_with(&format!(".{d}")))
}

trait IfEmptyElse {
    fn if_empty_else(self, f: impl FnOnce() -> String) -> String;
}
impl IfEmptyElse for String {
    fn if_empty_else(self, f: impl FnOnce() -> String) -> String {
        if self.is_empty() { f() } else { self }
    }
}
