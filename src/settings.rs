//! Persisted settings (`settings.json` + `downloads.json` in the data dir).

use chrono::{Datelike, Timelike};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

use crate::model::{Category, DownloadItem, default_categories};
use crate::util;

/// Scheduler cell modes.
pub const SCHED_NORMAL: u8 = 0;
pub const SCHED_PAUSE: u8 = 1;
pub const SCHED_LIMIT: u8 = 2;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Scheduler {
    pub enabled: bool,
    /// 168 cells: day (Mon=0..Sun=6) * 24 + hour. Values SCHED_*.
    pub cells: Vec<u8>,
    /// Speed limit B/s applied in LIMIT cells (0 = global limit).
    pub limit_bps: u64,
    pub upload_limit_bps: u64,
}

impl Default for Scheduler {
    fn default() -> Self {
        Scheduler {
            enabled: false,
            cells: vec![SCHED_NORMAL; 168],
            limit_bps: 0,
            upload_limit_bps: 0,
        }
    }
}

impl Scheduler {
    pub fn cell(&self, weekday_mon0: usize, hour: usize) -> u8 {
        let idx = (weekday_mon0.min(6)) * 24 + hour.min(23);
        self.cells.get(idx).copied().unwrap_or(SCHED_NORMAL)
    }
    pub fn set(&mut self, weekday_mon0: usize, hour: usize, v: u8) {
        if self.cells.len() != 168 {
            self.cells = vec![SCHED_NORMAL; 168];
        }
        self.cells[weekday_mon0.min(6) * 24 + hour.min(23)] = v;
    }
    pub fn current_mode(&self) -> u8 {
        if !self.enabled {
            return SCHED_NORMAL;
        }
        let now = chrono::Local::now();
        // chrono: Mon=0..Sun=6 via Weekday::num_days_from_monday.
        let day = now.weekday().num_days_from_monday() as usize;
        let hour = now.hour() as usize;
        self.cell(day, hour)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ThemeMode {
    #[serde(alias = "system")]
    System,
    #[serde(alias = "dark")]
    Dark,
    #[serde(alias = "light")]
    Light,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileManagerChoice {
    Auto, // Pane if installed, else Explorer
    Pane,
    Explorer,
}

/// What clicking the window's close (×) button does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum CloseBehavior {
    /// Hide to the tray only while a download is active (or queued);
    /// exit immediately when nothing is downloading.
    #[default]
    Auto,
    /// Always hide to the tray instead of exiting.
    AlwaysTray,
    /// Always exit (downloads stay paused on disk and can be resumed).
    AlwaysExit,
}

/// A browser/clipboard capture rule (Settings ▸ Capture & Browser):
/// downloads started anywhere (browser extension, clipboard monitor,
/// bridge) whose site, size and type match are caught automatically
/// and routed to the rule's folder/category with its limits, instead
/// of going through the browser's own downloader.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct CaptureRule {
    pub enabled: bool,
    /// Human label (falls back to the site pattern).
    pub name: String,
    /// Host pattern: `example.com`, `*.example.com`, a URL prefix like
    /// `https://files.example.com/dir`, or empty = any website.
    pub site: String,
    /// Minimum file size in MiB (0 = any size). Unknown sizes (the
    /// browser has not reported one yet) match optimistically — the
    /// bridge probes the URL first when it can.
    pub min_size_mb: f64,
    /// Maximum file size in MiB (0 = no maximum).
    pub max_size_mb: f64,
    /// Comma-separated extensions without dots (empty = any type).
    pub extensions: String,
    /// Destination folder (empty = default / category folder).
    pub folder: String,
    pub category: String,
    /// Comma-separated tags to apply.
    pub tags: String,
    /// Connections per download (0 = global default).
    pub connections: usize,
    /// Per-download speed limit B/s (0 = none).
    pub speed_limit_bps: u64,
    pub auto_start: bool,
}

impl Default for CaptureRule {
    fn default() -> Self {
        CaptureRule {
            enabled: true,
            name: String::new(),
            site: String::new(),
            min_size_mb: 0.0,
            max_size_mb: 0.0,
            extensions: String::new(),
            folder: String::new(),
            category: String::new(),
            tags: String::new(),
            connections: 0,
            speed_limit_bps: 0,
            auto_start: true,
        }
    }
}

impl CaptureRule {
    pub fn label(&self) -> String {
        if !self.name.trim().is_empty() {
            self.name.trim().to_string()
        } else if !self.site.trim().is_empty() {
            self.site.trim().to_string()
        } else {
            "All websites".to_string()
        }
    }

    /// Does the rule's site pattern match this URL?
    /// Accepts plain hosts (`example.com` matches subdomains too),
    /// wildcard hosts (`*.example.com`), and URL prefixes.
    pub fn site_matches(&self, url: &str) -> bool {
        let pat = self.site.trim().to_ascii_lowercase();
        if pat.is_empty() {
            return true;
        }
        let pat = pat.trim_end_matches('/').to_string();
        // URL-prefix patterns (contain a scheme or a path with a host).
        if pat.contains("://") {
            return url.to_ascii_lowercase().starts_with(&pat);
        }
        let host_pat = pat
            .trim_start_matches("*.")
            .split('/')
            .next()
            .unwrap_or("")
            .split(':')
            .next()
            .unwrap_or("")
            .to_string();
        if host_pat.is_empty() {
            return true;
        }
        match crate::util::url_host(url) {
            Some(host) => host == host_pat || host.ends_with(&format!(".{host_pat}")),
            None => url.to_ascii_lowercase().contains(&host_pat),
        }
    }

    pub fn ext_matches(&self, filename: &str) -> bool {
        let exts = self
            .extensions
            .split(',')
            .map(|e| e.trim().trim_start_matches('.').to_ascii_lowercase())
            .filter(|e| !e.is_empty())
            .collect::<Vec<_>>();
        if exts.is_empty() {
            return true;
        }
        let ext = crate::util::ext_of(filename);
        exts.iter().any(|e| *e == ext)
    }

    /// Size gate. `size == 0` means "unknown" and passes (the caller
    /// may probe first; a failed probe must never lose a download).
    pub fn size_matches(&self, size: u64) -> bool {
        if size == 0 {
            return true;
        }
        let mib = size as f64 / 1_048_576.0;
        if self.min_size_mb > 0.0 && mib < self.min_size_mb {
            return false;
        }
        if self.max_size_mb > 0.0 && mib > self.max_size_mb {
            return false;
        }
        true
    }

    pub fn matches(&self, url: &str, filename: &str, size: u64) -> bool {
        self.enabled
            && self.site_matches(url)
            && self.ext_matches(filename)
            && self.size_matches(size)
    }

    /// Apply this rule's routing to a pending add request. Explicit
    /// values already on the request (folder/category/tags/limits
    /// from the CLI or a dialog) always win.
    pub fn apply_to(&self, req: &mut crate::bridge::AddRequest) {
        if req.folder.trim().is_empty() && !self.folder.trim().is_empty() {
            req.folder = self.folder.trim().to_string();
        }
        if req.category.trim().is_empty() && !self.category.trim().is_empty() {
            req.category = self.category.trim().to_string();
        }
        for t in self.tags.split(',') {
            let t = t.trim().to_string();
            if !t.is_empty() && !req.tags.iter().any(|x| x.eq_ignore_ascii_case(&t)) {
                req.tags.push(t);
            }
        }
        if req.connections == 0 && self.connections > 0 {
            req.connections = self.connections;
        }
        if req.speed_limit == 0 && self.speed_limit_bps > 0 {
            req.speed_limit = self.speed_limit_bps;
        }
        if !self.auto_start {
            req.auto_start = false;
        }
    }

    pub fn summary(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        if self.min_size_mb > 0.0 || self.max_size_mb > 0.0 {
            let lo = if self.min_size_mb > 0.0 {
                crate::util::format_size_mib(self.min_size_mb)
            } else {
                "0".to_string()
            };
            let hi = if self.max_size_mb > 0.0 {
                crate::util::format_size_mib(self.max_size_mb)
            } else {
                "∞".to_string()
            };
            parts.push(format!("{lo}–{hi} MiB"));
        }
        if !self.extensions.trim().is_empty() {
            parts.push(self.extensions.trim().to_string());
        }
        if !self.folder.trim().is_empty() {
            parts.push(self.folder.trim().to_string());
        }
        if parts.is_empty() {
            "any size · any type".to_string()
        } else {
            parts.join(" · ")
        }
    }
}

/// First enabled capture rule matching a download, if capture rules
/// are in use at all. `None` also when rules are disabled/empty
/// (meaning: capture everything, the legacy behaviour).
pub fn matching_capture_rule<'a>(
    settings: &'a Settings,
    url: &str,
    filename: &str,
    size: u64,
) -> Option<&'a CaptureRule> {
    if !settings.capture_enabled || settings.capture_rules.is_empty() {
        return None;
    }
    settings
        .capture_rules
        .iter()
        .find(|r| r.matches(url, filename, size))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn capture_rule_matching() {
        let mut r = CaptureRule::default();
        r.site = "example.com".to_string();
        r.min_size_mb = 100.0;
        r.extensions = "zip,iso".to_string();
        // subdomain + big iso matches; small zip and wrong site do not.
        assert!(r.matches(
            "https://cdn.example.com/a/f.iso",
            "f.iso",
            200 * 1024 * 1024
        ));
        assert!(!r.matches("https://example.com/a/f.zip", "f.zip", 10 * 1024 * 1024));
        assert!(!r.matches("https://other.net/a/f.iso", "f.iso", 200 * 1024 * 1024));
        assert!(!r.matches("https://example.com/a/f.mp4", "f.mp4", 200 * 1024 * 1024));
        // unknown size passes the size gate only.
        assert!(r.matches("https://example.com/a/f.iso", "f.iso", 0));
        // URL-prefix pattern.
        let mut p = CaptureRule::default();
        p.site = "https://files.example.com/dir".to_string();
        assert!(p.matches("https://files.example.com/dir/x.bin", "x.bin", 1));
        assert!(!p.matches("https://files.example.com/other/x.bin", "x.bin", 1));
    }
    #[test]
    fn settings_missing_fields_do_not_reset() {
        // Old settings files have no capture/close-behaviour fields:
        // those must default instead of discarding every other value.
        let mut s: Settings =
            serde_json::from_str(r#"{"default_folder":"D:\\Stuff","close_to_tray":false}"#)
                .unwrap();
        s.normalize();
        assert_eq!(s.default_folder, "D:\\Stuff");
        assert_eq!(s.close_behavior, CloseBehavior::AlwaysExit);
        let mut s2: Settings = serde_json::from_str(r#"{"default_folder":"D:\\Stuff"}"#).unwrap();
        s2.normalize();
        assert_eq!(s2.close_behavior, CloseBehavior::Auto);
        assert!(s2.capture_rules.is_empty());
    }
    #[test]
    fn custom_theme_and_sidebar_migration() {
        // Legacy hidden-sidebar file maps to mode 0 (hidden).
        let mut s: Settings = serde_json::from_str(r#"{"show_sidebar":false}"#).unwrap();
        s.normalize();
        assert_eq!(s.sidebar_mode, 0);
        assert!(!s.show_sidebar);
        // Custom theme: light bg gets dark text, dark bg gets light text.
        let light = crate::theme::Colors::custom("#FFFFFF", "#FF0000");
        assert!(light.text.r < 0.2, "light bg should derive dark text");
        assert!(light.accent.r > 0.9 && light.accent.g < 0.1);
        let dark = crate::theme::Colors::custom("#000000", "#00FF00");
        assert!(dark.text.r > 0.8, "dark bg should derive light text");
        assert!(crate::theme::Colors::preset("ocean").is_some());
        assert!(crate::theme::Colors::preset("nope").is_none());
        assert!(crate::theme::Colors::luminance("#FFFFFF").unwrap() > 0.9);
        assert!(crate::theme::Colors::luminance("junk").is_none());
    }
    #[test]
    fn window_and_panel_sizes_are_clamped() {
        let mut s: Settings = serde_json::from_str(
            r#"{"window_width":100.0,"window_height":99999.0,"bottom_panel_height":-4.0}"#,
        )
        .unwrap();
        s.normalize();
        assert_eq!(s.window_width, 780.0);
        assert_eq!(s.window_height, 2160.0);
        assert_eq!(s.bottom_panel_height, 236.0);
        // Theme names accept both legacy PascalCase and lowercase.
        let lower: Settings = serde_json::from_str(r#"{"theme":"light"}"#).unwrap();
        assert_eq!(lower.theme, ThemeMode::Light);
        let legacy: Settings = serde_json::from_str(r#"{"theme":"Light"}"#).unwrap();
        assert_eq!(legacy.theme, ThemeMode::Light);
        // Legacy default column set migrates to Done/Total + Time left.
        let mut cols: Settings =
            serde_json::from_str(r#"{"visible_columns":"name,progress,size,speed,status"}"#)
                .unwrap();
        cols.normalize();
        assert_eq!(
            cols.visible_columns,
            "name,progress,downloaded,speed,eta,status"
        );
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    // General
    pub start_with_windows: bool,
    /// Legacy mirror of `close_behavior != AlwaysExit` (kept so older
    /// settings files round-trip); `close_behavior` is authoritative.
    pub close_to_tray: bool,
    #[serde(default)]
    pub close_behavior: CloseBehavior,
    pub minimize_to_tray: bool,
    pub show_tray_icon: bool,
    pub check_updates: bool,
    pub language: String,
    pub confirm_delete: bool,
    /// Behaviour of Delete key/button: 0 ask, 1 remove from list only, 2 delete file too.
    pub delete_action: u8,
    pub notify_on_complete: bool,
    pub sound_on_complete: bool,

    // Downloads
    pub default_folder: String,
    pub auto_category_folder: bool,
    pub simultaneous_downloads: usize,
    pub max_connections: usize,
    pub auto_start: bool,
    pub auto_rename_conflicts: bool,
    pub resume_on_startup: bool,
    pub verify_checksums: bool,
    pub chunk_size_mb: u64,
    /// Route known video/social-site URLs through yt-dlp when an
    /// `yt-dlp.exe` is available (PATH / next to diffract.exe /
    /// `DIFFRACT_YTDLP`).
    pub yt_dlp_enabled: bool,

    // Network
    pub global_speed_limit: u64,
    pub global_upload_limit: u64,
    pub user_agent: String,
    pub proxy_enabled: bool,
    pub proxy_url: String,
    pub use_system_proxy: bool,
    pub ignore_tls_errors: bool,
    pub retries: u32,

    // Browser & clipboard & Pane
    pub monitor_clipboard: bool,
    pub clipboard_prompt: bool,
    pub bridge_enabled: bool,
    pub bridge_port: u16,
    pub browser_integration: bool,
    /// Master switch for capture rules below. When rules exist and
    /// this is on, only matching browser/clipboard downloads are
    /// caught; when off (or no rules), everything is caught.
    pub capture_enabled: bool,
    pub capture_rules: Vec<CaptureRule>,
    /// Optional JSON endpoint for update checks: `{"version":"1.2.0"}`.
    /// Empty = never check (no default server ships with Diffract).
    pub update_url: String,
    pub file_manager: FileManagerChoice,
    pub pane_exe: String,

    // Interface
    pub theme: ThemeMode,
    pub compact_view: bool,
    /// Sidebar (filters/categories) visibility in the main window.
    pub show_sidebar: bool,
    /// Sidebar mode: 0 = hidden, 1 = compact (icons only), 2 = full.
    /// Authoritative; `show_sidebar` is kept synced for older files.
    pub sidebar_mode: u8,
    /// Full-sidebar width in px (drag the divider to resize).
    pub sidebar_width: f32,
    /// Settings-dialog nav column width in px (drag to resize).
    pub settings_nav_width: f32,
    /// Color-theme preset: empty (follow `theme`), dark, light,
    /// midnight, ocean, forest, sunset, custom.
    pub theme_preset: String,
    /// Custom theme colors (#RRGGBB) for preset == "custom".
    pub custom_accent: String,
    pub custom_bg: String,
    /// UI font family (empty = Segoe UI).
    pub font_family: String,
    /// Font-size scale (1.0 = 100%), independent of `zoom`.
    pub font_scale: f32,
    pub show_bottom_panel: bool,
    pub bottom_tab: String,
    /// Height of the bottom details panel in px (drag its top edge).
    pub bottom_panel_height: f32,
    /// Last window size in logical pixels (restored on next launch).
    pub window_width: f32,
    pub window_height: f32,
    pub zoom: f32,
    pub reduce_motion: bool,
    /// Comma-separated visible columns.
    pub visible_columns: String,
    pub group_by_category: bool,
    pub animations: bool,

    // BitTorrent
    pub bt_enabled: bool,
    pub bt_listen_port: u16,
    pub bt_max_peers: usize,
    pub bt_seed_ratio: f64,   // 0 = seed indefinitely
    pub bt_seed_minutes: u64, // 0 = no time limit
    pub bt_dht: bool,         // stored; DHT is on the roadmap (see README)
    pub bt_persistent_trackers: bool,

    // Scheduler
    pub scheduler: Scheduler,

    // Categories
    pub categories: Vec<Category>,

    // Converters (ffmpeg must be on PATH or next to diffract.exe)
    pub mp3_convert: bool,
    pub mp3_bitrate_kbps: u32,
    pub mp4_convert: bool,
    pub convert_folder_only: bool,

    // Advanced
    pub meta_clear_on_complete: bool,
    pub debug_log: bool,
}

impl Default for Settings {
    fn default() -> Self {
        let home = std::env::var("USERPROFILE").unwrap_or_default();
        let downloads = if home.is_empty() {
            "Downloads".to_string()
        } else {
            PathBuf::from(home)
                .join("Downloads")
                .to_string_lossy()
                .into_owned()
        };
        Settings {
            start_with_windows: false,
            close_to_tray: true,
            close_behavior: CloseBehavior::Auto,
            minimize_to_tray: false,
            show_tray_icon: true,
            check_updates: true,
            language: "English".to_string(),
            confirm_delete: true,
            delete_action: 0,
            notify_on_complete: true,
            sound_on_complete: false,

            default_folder: downloads,
            auto_category_folder: true,
            simultaneous_downloads: 4,
            max_connections: 8,
            auto_start: true,
            auto_rename_conflicts: true,
            resume_on_startup: false,
            verify_checksums: true,
            chunk_size_mb: 4,
            yt_dlp_enabled: true,

            global_speed_limit: 0,
            global_upload_limit: 0,
            user_agent: String::new(),
            proxy_enabled: false,
            proxy_url: String::new(),
            use_system_proxy: true,
            ignore_tls_errors: false,
            retries: 5,

            monitor_clipboard: false,
            clipboard_prompt: true,
            bridge_enabled: true,
            bridge_port: 32145,
            browser_integration: true,
            capture_enabled: true,
            capture_rules: Vec::new(),
            update_url: String::new(),
            file_manager: FileManagerChoice::Auto,
            pane_exe: String::new(),

            theme: ThemeMode::System,
            compact_view: false,
            show_sidebar: true,
            sidebar_mode: 2,
            sidebar_width: 208.0,
            settings_nav_width: 196.0,
            theme_preset: String::new(),
            custom_accent: "#3B82F6".to_string(),
            custom_bg: "#0B0E14".to_string(),
            font_family: String::new(),
            font_scale: 1.0,
            show_bottom_panel: true,
            bottom_tab: "general".to_string(),
            bottom_panel_height: 236.0,
            window_width: 1160.0,
            window_height: 740.0,
            zoom: 1.0,
            reduce_motion: false,
            visible_columns: "name,progress,downloaded,speed,eta,status".to_string(),
            group_by_category: false,
            animations: true,

            bt_enabled: true,
            bt_listen_port: 32146,
            bt_max_peers: 60,
            bt_seed_ratio: 0.0,
            bt_seed_minutes: 0,
            bt_dht: false,
            bt_persistent_trackers: true,

            scheduler: Scheduler::default(),
            categories: default_categories(),

            mp3_convert: false,
            mp3_bitrate_kbps: 256,
            mp4_convert: false,
            convert_folder_only: false,

            meta_clear_on_complete: false,
            debug_log: false,
        }
    }
}

impl Settings {
    /// Repair legacy/partial settings after loading: old files only
    /// had the boolean `close_to_tray`, so a stored `false` with no
    /// explicit behaviour means "always exit". Keeps the two fields
    /// consistent in the other direction too.
    pub fn normalize(&mut self) {
        if !self.close_to_tray && self.close_behavior == CloseBehavior::Auto {
            self.close_behavior = CloseBehavior::AlwaysExit;
        }
        self.close_to_tray = self.close_behavior != CloseBehavior::AlwaysExit;
        // Sidebar legacy migration: an old file with the sidebar
        // hidden (show_sidebar=false) and no explicit mode means 0.
        if !self.show_sidebar && self.sidebar_mode == 2 {
            self.sidebar_mode = 0;
        }
        self.sidebar_mode = self.sidebar_mode.min(2);
        self.show_sidebar = self.sidebar_mode != 0;
        if !self.sidebar_width.is_finite() || self.sidebar_width <= 0.0 {
            self.sidebar_width = 208.0;
        }
        self.sidebar_width = self.sidebar_width.clamp(150.0, 360.0);
        if !self.settings_nav_width.is_finite() || self.settings_nav_width <= 0.0 {
            self.settings_nav_width = 196.0;
        }
        self.settings_nav_width = self.settings_nav_width.clamp(140.0, 300.0);
        if !self.font_scale.is_finite() || self.font_scale <= 0.0 {
            self.font_scale = 1.0;
        }
        self.font_scale = self.font_scale.clamp(0.8, 1.6);
        if crate::theme::parse_hex(&self.custom_accent).is_none() {
            self.custom_accent = "#3B82F6".to_string();
        }
        if crate::theme::parse_hex(&self.custom_bg).is_none() {
            self.custom_bg = "#0B0E14".to_string();
        }
        if self.zoom <= 0.0 || !self.zoom.is_finite() {
            self.zoom = 1.0;
        }
        self.zoom = self.zoom.clamp(0.7, 1.8);
        if !self.bottom_panel_height.is_finite() || self.bottom_panel_height <= 0.0 {
            self.bottom_panel_height = 236.0;
        }
        self.bottom_panel_height = self.bottom_panel_height.clamp(170.0, 620.0);
        if !self.window_width.is_finite() || self.window_width <= 0.0 {
            self.window_width = 1160.0;
        }
        if !self.window_height.is_finite() || self.window_height <= 0.0 {
            self.window_height = 740.0;
        }
        self.window_width = self.window_width.clamp(780.0, 3840.0);
        self.window_height = self.window_height.clamp(520.0, 2160.0);
        if self.scheduler.cells.len() != 168 {
            let mut cells = vec![SCHED_NORMAL; 168];
            for (i, c) in self.scheduler.cells.iter().take(168).enumerate() {
                cells[i] = *c;
            }
            self.scheduler.cells = cells;
        }
        if self.simultaneous_downloads == 0 {
            self.simultaneous_downloads = 4;
        }
        if self.max_connections == 0 {
            self.max_connections = 8;
        }
        // Migrate the legacy default column set: show Done / Total and
        // Time left instead of the old Size column.
        if self.visible_columns.trim() == "name,progress,size,speed,status" {
            self.visible_columns = "name,progress,downloaded,speed,eta,status".to_string();
        }
    }

    pub fn visible_column_set(&self) -> Vec<&'static str> {
        const ALL: [&str; 10] = [
            "name",
            "progress",
            "size",
            "downloaded",
            "speed",
            "eta",
            "status",
            "added",
            "category",
            "tags",
        ];
        let wanted: Vec<&str> = self.visible_columns.split(',').map(|s| s.trim()).collect();
        ALL.into_iter()
            .filter(|c| wanted.contains(c) || *c == "name")
            .collect()
    }

    pub fn folder_for(&self, filename: &str, category: &str) -> PathBuf {
        let base = PathBuf::from(&self.default_folder);
        if self.auto_category_folder && !category.is_empty() {
            if let Some(cat) = self.categories.iter().find(|c| c.name == category) {
                if !cat.folder.trim().is_empty() {
                    let _ = filename;
                    return base.join(cat.folder.trim());
                }
            }
        }
        base
    }
}

pub fn settings_path() -> PathBuf {
    util::data_dir().join("settings.json")
}
pub fn downloads_path() -> PathBuf {
    util::data_dir().join("downloads.json")
}
pub fn torrents_dir() -> PathBuf {
    util::data_dir().join("torrents")
}
pub fn log_path() -> PathBuf {
    util::data_dir().join("diffract.log")
}

pub fn load_settings() -> Settings {
    match std::fs::read_to_string(settings_path()) {
        Ok(text) => {
            // Per-field defaults (#[serde(default)]) mean a file from
            // an older/newer build keeps every value it does specify
            // instead of silently resetting to factory settings.
            // If the file is malformed, keep a copy before the next
            // save overwrites it with defaults.
            let mut s: Settings = match serde_json::from_str(&text) {
                Ok(s) => s,
                Err(e) => {
                    let bak = settings_path().with_extension("json.bak");
                    let _ = std::fs::write(&bak, &text);
                    append_debug_log(&format!(
                        "settings.json unreadable ({e}); backed up to {}",
                        bak.display()
                    ));
                    Settings::default()
                }
            };
            s.normalize();
            s
        }
        Err(_) => Settings::default(),
    }
}

pub fn save_settings(s: &Settings) {
    let dir = util::data_dir();
    let _ = std::fs::create_dir_all(&dir);
    if let Ok(text) = serde_json::to_string_pretty(s) {
        let tmp = settings_path().with_extension("json.tmp");
        if std::fs::write(&tmp, text).is_ok() {
            let _ = std::fs::rename(&tmp, settings_path());
        }
    }
}

pub fn load_downloads() -> Vec<DownloadItem> {
    match std::fs::read_to_string(downloads_path()) {
        Ok(text) => {
            // Recover per-item: one damaged entry must not lose the
            // whole list (the old all-or-nothing parse returned []).
            if let Ok(serde_json::Value::Array(arr)) =
                serde_json::from_str::<serde_json::Value>(&text)
            {
                let mut out = Vec::new();
                for v in arr {
                    if let Ok(it) = serde_json::from_value::<DownloadItem>(v) {
                        out.push(it);
                    }
                }
                return out;
            }
            serde_json::from_str(&text).unwrap_or_default()
        }
        Err(_) => Vec::new(),
    }
}

pub fn save_downloads(items: &[DownloadItem]) {
    let dir = util::data_dir();
    let _ = std::fs::create_dir_all(&dir);
    if let Ok(text) = serde_json::to_string_pretty(items) {
        let tmp = downloads_path().with_extension("json.tmp");
        if std::fs::write(&tmp, text).is_ok() {
            let _ = std::fs::rename(&tmp, downloads_path());
        }
    }
}

pub fn append_debug_log(line: &str) {
    let path = log_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let stamp = chrono::Local::now().format("%Y-%m-%d %H:%M:%S");
    let _ = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .and_then(|mut f| {
            use std::io::Write;
            writeln!(f, "[{stamp}] {line}")
        });
}
