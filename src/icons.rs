//! Inline SVG stroke icons (24×24 viewBox, Segoe-Fluent-inspired).
//! The stroke colour is baked into the SVG text at construction time so
//! tinting works regardless of widget styling support, and no emoji or
//! private-use glyphs are ever used in the UI (they render as tofu boxes).

use iced::widget::{Svg, svg};
use iced::{Color, Element, Length};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

fn hex(c: Color) -> String {
    let r = (c.r * 255.0).round() as u8;
    let g = (c.g * 255.0).round() as u8;
    let b = (c.b * 255.0).round() as u8;
    format!("#{r:02X}{g:02X}{b:02X}")
}

/// Handle cache: the view is rebuilt every animation frame, and
/// re-creating (and re-hashing/re-parsing) an SVG handle per icon per
/// frame was a measurable source of jank. Handles are cheap to clone.
fn handle_cache() -> &'static Mutex<HashMap<(u64, bool), svg::Handle>> {
    static CACHE: OnceLock<Mutex<HashMap<(u64, bool), svg::Handle>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn stable_hash(text: &str) -> u64 {
    // FNV-1a; collisions only cost a wrong tint, never a crash, and
    // the filled flag is part of the key.
    let mut h: u64 = 0xcbf29ce484222325;
    for b in text.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

fn cached_handle(text: String, filled: bool) -> svg::Handle {
    let key = (stable_hash(&text), filled);
    let mut cache = handle_cache().lock().unwrap();
    if let Some(h) = cache.get(&key) {
        return h.clone();
    }
    let h = svg::Handle::from_memory(text.into_bytes());
    cache.insert(key, h.clone());
    h
}

fn svg_el<'a, M: 'a>(body: &str, size: f32, color: Color) -> Element<'a, M> {
    let text = format!(
        "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 24 24' fill='none' stroke='{c}' stroke-width='1.8' stroke-linecap='round' stroke-linejoin='round'>{body}</svg>",
        c = hex(color)
    );
    Svg::new(cached_handle(text, false))
        .width(Length::Fixed(size))
        .height(Length::Fixed(size))
        .into()
}

fn filled_el<'a, M: 'a>(body: &str, size: f32, color: Color) -> Element<'a, M> {
    let text = format!(
        "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 24 24' fill='{c}'>{body}</svg>",
        c = hex(color)
    );
    Svg::new(cached_handle(text, true))
        .width(Length::Fixed(size))
        .height(Length::Fixed(size))
        .into()
}

/// Icon for a user category name (compact sidebar, category rows).
/// Matched case-insensitively by keyword so custom categories like
/// "Games" or "Videos" still get a sensible glyph; the category's
/// own colour is applied by the caller.
pub fn category_icon(name: &str) -> &'static str {
    let n = name.to_ascii_lowercase();
    if n.contains("video") || n.contains("movie") || n.contains("film") {
        "video"
    } else if n.contains("music") || n.contains("audio") || n.contains("song") {
        "music"
    } else if n.contains("picture")
        || n.contains("photo")
        || n.contains("image")
        || n.contains("wallpaper")
    {
        "image"
    } else if n.contains("doc") || n.contains("pdf") || n.contains("book") || n.contains("text") {
        "doc"
    } else if n.contains("program")
        || n.contains("app")
        || n.contains("game")
        || n.contains("software")
    {
        "app"
    } else if n.contains("archive") || n.contains("zip") || n.contains("iso") {
        "archive"
    } else if n.contains("torrent") || n.contains("magnet") {
        "magnet"
    } else {
        "tag"
    }
}

/// Named icon. Unknown names fall back to a simple dot-in-box glyph.
pub fn icon<'a, M: 'a>(name: &str, size: f32, color: Color) -> Element<'a, M> {
    match name {
        "plus" => svg_el("<path d='M12 5v14M5 12h14'/>", size, color),
        "pause" => filled_el(
            "<rect x='6' y='5' width='4' height='14' rx='1'/><rect x='14' y='5' width='4' height='14' rx='1'/>",
            size,
            color,
        ),
        "play" => filled_el("<path d='M8 5.5v13l11-6.5z'/>", size, color),
        "trash" => svg_el(
            "<path d='M4 7h16M9 7V5a1 1 0 0 1 1-1h4a1 1 0 0 1 1 1v2m3 0-1 12a2 2 0 0 1-2 2H9a2 2 0 0 1-2-2L6 7m4 4v6m4-6v6'/>",
            size,
            color,
        ),
        "gear" => svg_el(
            "<circle cx='12' cy='12' r='3.2'/><path d='M12 2.8v3M12 18.2v3M2.8 12h3M18.2 12h3M5.5 5.5l2.1 2.1M16.4 16.4l2.1 2.1M18.5 5.5l-2.1 2.1M7.6 16.4l-2.1 2.1'/>",
            size,
            color,
        ),
        "folder" => svg_el(
            "<path d='M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z'/>",
            size,
            color,
        ),
        "folder_open" => svg_el(
            "<path d='M3 8.5A1.5 1.5 0 0 1 4.5 7H10l2 2.5h7.5A1.5 1.5 0 0 1 21 11v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z'/><path d='M3 13h18'/>",
            size,
            color,
        ),
        "magnet" => svg_el(
            "<path d='M7 3v8a5 5 0 0 0 10 0V3M7 3h4v5H7zM13 3h4v5h-4z'/>",
            size,
            color,
        ),
        "download" => svg_el(
            "<path d='M12 3v11m0 0 4.5-4.5M12 14 7.5 9.5M4 17v2a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2v-2'/>",
            size,
            color,
        ),
        "upload" => svg_el(
            "<path d='M12 14V3m0 0L7.5 7.5M12 3l4.5 4.5M4 17v2a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2v-2'/>",
            size,
            color,
        ),
        "clock" => svg_el(
            "<circle cx='12' cy='12' r='8.5'/><path d='M12 7.5V12l3 2'/>",
            size,
            color,
        ),
        "calendar" => svg_el(
            "<rect x='3.5' y='5.5' width='17' height='15.5' rx='2'/><path d='M3.5 10h17M8 3v4M16 3v4'/>",
            size,
            color,
        ),
        "chart" => svg_el("<path d='M4 20V10M10 20V4M16 20v-7M21 20H3'/>", size, color),
        "gauge" => svg_el(
            "<path d='M4 19a8 8 0 1 1 16 0'/><path d='M12 15l4-5'/><circle cx='12' cy='15' r='1.4'/>",
            size,
            color,
        ),
        "link" => svg_el(
            "<path d='M10 14a4 4 0 0 0 6 .4l3-3a4 4 0 1 0-5.6-5.6L11.5 7.7M14 10a4 4 0 0 0-6-.4l-3 3a4 4 0 1 0 5.6 5.6l1.9-1.9'/>",
            size,
            color,
        ),
        "x" => svg_el("<path d='M6 6l12 12M18 6L6 18'/>", size, color),
        "check" => svg_el("<path d='M4.5 12.5 10 18 19.5 6.5'/>", size, color),
        "chev_down" => svg_el("<path d='M6 9.5 12 15l6-5.5'/>", size, color),
        "chev_right" => svg_el("<path d='M9.5 6 15 12l-5.5 6'/>", size, color),
        "search" => svg_el(
            "<circle cx='10.5' cy='10.5' r='6.5'/><path d='m20.5 20.5-5-5'/>",
            size,
            color,
        ),
        "list" => svg_el(
            "<path d='M8.5 6H20M8.5 12H20M8.5 18H20M4 6h.01M4 12h.01M4 18h.01'/>",
            size,
            color,
        ),
        "layers" => svg_el(
            "<path d='m12 3 9 4.5-9 4.5-9-4.5z'/><path d='m3.5 12.5 8.5 4 8.5-4M3.5 16.5l8.5 4 8.5-4'/>",
            size,
            color,
        ),
        "globe" => svg_el(
            "<circle cx='12' cy='12' r='8.5'/><path d='M3.5 12h17M12 3.5c2.4 2.3 3.6 5.2 3.6 8.5s-1.2 6.2-3.6 8.5c-2.4-2.3-3.6-5.2-3.6-8.5s1.2-6.2 3.6-8.5z'/>",
            size,
            color,
        ),
        "file" => svg_el(
            "<path d='M6 3h8l4 4v13a1 1 0 0 1-1 1H6a1 1 0 0 1-1-1V4a1 1 0 0 1 1-1z'/><path d='M14 3v4h4'/>",
            size,
            color,
        ),
        "external" => svg_el(
            "<path d='M14 4h6v6M20 4 10.5 13.5M19 13.5V19a1 1 0 0 1-1 1H5a1 1 0 0 1-1-1V6a1 1 0 0 1 1-1h5.5'/>",
            size,
            color,
        ),
        "refresh" => svg_el(
            "<path d='M20 12a8 8 0 1 1-2.3-5.6M20 3v4.5h-4.5'/>",
            size,
            color,
        ),
        "tag" => svg_el(
            "<path d='M3.5 12.6V4A.5.5 0 0 1 4 3.5h8.6c.8 0 1.6.3 2.1.9l6 6c1.2 1.2 1.2 3.1 0 4.3l-6 6c-1.2 1.2-3.1 1.2-4.3 0l-6-6c-.5-.6-.9-1.3-.9-2.1z'/><circle cx='8' cy='8' r='1.3'/>",
            size,
            color,
        ),
        "lock" => svg_el(
            "<rect x='5' y='10.5' width='14' height='9.5' rx='2'/><path d='M8 10.5V7a4 4 0 0 1 8 0v3.5'/>",
            size,
            color,
        ),
        "info" => svg_el(
            "<circle cx='12' cy='12' r='8.5'/><path d='M12 11v5M12 8h.01'/>",
            size,
            color,
        ),
        "eye" => svg_el(
            "<path d='M2.5 12S6 5 12 5s9.5 7 9.5 7-3.5 7-9.5 7-9.5-7-9.5-7z'/><circle cx='12' cy='12' r='3'/>",
            size,
            color,
        ),
        "history" => svg_el(
            "<path d='M3.5 12a8.5 8.5 0 1 1 2.5 6M3.5 12H7M3.5 12l2-2.5M12 8v4.5l3 2'/>",
            size,
            color,
        ),
        "warn" => svg_el(
            "<path d='M12 4 2.8 20h18.4z'/><path d='M12 10v4.5M12 17.5h.01'/>",
            size,
            color,
        ),
        "pane" => svg_el(
            "<rect x='3.5' y='4' width='17' height='16' rx='2.5'/><path d='M8.5 4v16M8.5 9.5h12M8.5 14.5h12'/>",
            size,
            color,
        ),
        "clipboard" => svg_el(
            "<rect x='5.5' y='4.5' width='13' height='16.5' rx='2'/><path d='M9 4.5a3 3 0 0 1 6 0M9 11h6M9 15h4'/>",
            size,
            color,
        ),
        "sort" => svg_el(
            "<path d='M8 4v13m0 0-4-4m4 4 4-4M16 20V7m0 0-4 4m4-4 4 4'/>",
            size,
            color,
        ),
        "shuffle" => svg_el(
            "<path d='M4 6h4l10 12h2.5M20 6h-4L6 18H4M17.5 3.5 20.5 6l-3 2.5M17.5 15.5l3 2.5-3 2.5'/>",
            size,
            color,
        ),
        "video" => svg_el(
            "<rect x='3' y='5.5' width='18' height='13' rx='2.5'/><path d='M10 9.2v5.6l5-2.8z'/>",
            size,
            color,
        ),
        "music" => svg_el(
            "<path d='M9 18V5.5l11-2v12'/><circle cx='6.8' cy='18' r='2.8'/><circle cx='17.8' cy='15.5' r='2.8'/>",
            size,
            color,
        ),
        "image" => svg_el(
            "<rect x='3.5' y='5' width='17' height='14' rx='2'/><circle cx='8.5' cy='10' r='1.6'/><path d='m4 18 5-5 3.5 3.5L17 12l3.5 4'/>",
            size,
            color,
        ),
        "doc" => svg_el(
            "<path d='M6 2.8h8l4 4v13.4a1 1 0 0 1-1 1H6a1 1 0 0 1-1-1V3.8a1 1 0 0 1 1-1z'/><path d='M14 2.8v4.4h4M8.5 12.5h7M8.5 16h7'/>",
            size,
            color,
        ),
        "app" => svg_el(
            "<rect x='4' y='4' width='7' height='7' rx='1.8'/><rect x='13' y='4' width='7' height='7' rx='1.8'/><rect x='4' y='13' width='7' height='7' rx='1.8'/><rect x='13' y='13' width='7' height='7' rx='1.8'/>",
            size,
            color,
        ),
        "archive" => svg_el(
            "<rect x='3.5' y='4' width='17' height='4.5' rx='1'/><path d='M5 8.5v10a1.5 1.5 0 0 0 1.5 1.5h11A1.5 1.5 0 0 0 19 18.5v-10M9.5 12.5h5'/>",
            size,
            color,
        ),
        "grip" => filled_el(
            "<circle cx='9' cy='6' r='1.7'/><circle cx='15' cy='6' r='1.7'/><circle cx='9' cy='12' r='1.7'/><circle cx='15' cy='12' r='1.7'/><circle cx='9' cy='18' r='1.7'/><circle cx='15' cy='18' r='1.7'/>",
            size,
            color,
        ),
        "capture" => svg_el(
            "<circle cx='12' cy='12' r='3'/><path d='M12 2.5v4M12 17.5v4M2.5 12h4M17.5 12h4M5 5l2.5 2.5M16.5 16.5 19 19M19 5l-2.5 2.5M7.5 16.5 5 19'/>",
            size,
            color,
        ),
        "sidebar" => svg_el(
            "<rect x='3.5' y='4' width='17' height='16' rx='2.5'/><path d='M9.5 4v16'/>",
            size,
            color,
        ),
        _ => svg_el(
            "<rect x='5' y='5' width='14' height='14' rx='3'/><circle cx='12' cy='12' r='2'/>",
            size,
            color,
        ),
    }
}
