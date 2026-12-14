//! Download model: the persisted item list shared by engine, UI and CLI.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

use crate::util;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceKind {
    Http,
    Ftp,
    Torrent,
    Magnet,
    Hls,
    YtDlp,
}

impl SourceKind {
    pub fn label(&self) -> &'static str {
        match self {
            SourceKind::Http => "HTTP",
            SourceKind::Ftp => "FTP",
            SourceKind::Torrent => "Torrent",
            SourceKind::Magnet => "Magnet",
            SourceKind::Hls => "Stream (HLS)",
            SourceKind::YtDlp => "Site video (yt-dlp)",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DlStatus {
    Queued,
    Probing,
    Checking,
    Downloading,
    Seeding,
    Paused,
    Completed,
    Failed,
}

impl DlStatus {
    pub fn label(&self) -> &'static str {
        match self {
            DlStatus::Queued => "Queued",
            DlStatus::Probing => "Probing",
            DlStatus::Checking => "Checking",
            DlStatus::Downloading => "Downloading",
            DlStatus::Seeding => "Seeding",
            DlStatus::Paused => "Paused",
            DlStatus::Completed => "Completed",
            DlStatus::Failed => "Failed",
        }
    }
    pub fn is_active(&self) -> bool {
        matches!(
            self,
            DlStatus::Probing | DlStatus::Checking | DlStatus::Downloading | DlStatus::Seeding
        )
    }
    pub fn is_done(&self) -> bool {
        matches!(self, DlStatus::Completed)
    }
}

/// One byte-range chunk of an HTTP download (persisted for resume).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Chunk {
    pub start: u64,
    pub end: u64,  // exclusive
    pub done: u64, // bytes already in the .part file beyond `start`
    pub complete: bool,
}

impl Chunk {
    pub fn len(&self) -> u64 {
        self.end.saturating_sub(self.start)
    }
}

/// Torrent transfer modes (context menu ▸ Upload only / Download only).
pub const TORRENT_MODE_NORMAL: u8 = 0;
pub const TORRENT_MODE_UPLOAD_ONLY: u8 = 1;
pub const TORRENT_MODE_DOWNLOAD_ONLY: u8 = 2;

/// Per-download HTTP request overrides (FDM "Add download" advanced fields).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RequestOpts {
    pub username: String,
    pub password: String,
    pub user_agent: String,
    pub referer: String,
    pub cookies: String,
    /// Extra headers, one `Name: value` per line.
    pub extra_headers: String,
}

impl RequestOpts {
    pub fn header_lines(&self) -> Vec<(String, String)> {
        let mut out = Vec::new();
        for line in self.extra_headers.lines() {
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            if let Some((k, v)) = line.split_once(':') {
                out.push((k.trim().to_string(), v.trim().to_string()));
            }
        }
        out
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadItem {
    pub id: String,
    pub url: String,
    pub mirrors: Vec<String>,
    pub filename: String,
    pub folder: PathBuf,
    pub kind: SourceKind,
    pub status: DlStatus,
    #[serde(default)]
    pub error: String,
    #[serde(default)]
    pub comment: String,
    #[serde(default)]
    pub category: String,
    #[serde(default)]
    pub tags: Vec<String>,
    /// -1 low, 0 normal, 1 high.
    #[serde(default)]
    pub priority: i32,
    #[serde(default)]
    pub total_size: u64,
    #[serde(default)]
    pub downloaded: u64,
    #[serde(default)]
    pub uploaded: u64,
    /// Max parallel connections requested for this item (0 = use global).
    #[serde(default)]
    pub connections: usize,
    /// Per-download speed limit B/s (0 = none).
    #[serde(default)]
    pub speed_limit: u64,
    /// Upload limit B/s for torrents (0 = none).
    #[serde(default)]
    pub upload_limit: u64,
    #[serde(default)]
    pub opts: RequestOpts,
    /// (algorithm, hex value) e.g. ("sha256", "abc…"). Verified on completion.
    #[serde(default)]
    pub checksum: Option<(String, String)>,
    #[serde(default)]
    pub added_at: i64,
    #[serde(default)]
    pub completed_at: Option<i64>,
    #[serde(default)]
    pub resumed_count: u32,
    #[serde(default)]
    pub final_url: String,
    #[serde(default)]
    pub supports_range: bool,
    #[serde(default)]
    pub chunks: Vec<Chunk>,
    /// Torrent transfer mode: 0 normal, 1 upload only, 2 download only.
    #[serde(default)]
    pub torrent_mode: u8,
    /// Torrent fields.
    #[serde(default)]
    pub info_hash: String,
    #[serde(default)]
    pub torrent_file: String,
    #[serde(default)]
    pub magnet: String,
    #[serde(default)]
    pub selected_files: Vec<usize>,
    /// HLS segment state: segment index -> done (persisted).
    #[serde(default)]
    pub hls_done: Vec<usize>,
    #[serde(default)]
    pub hls_total: usize,
    /// Runtime log (last lines), shown in the bottom panel.
    #[serde(default)]
    pub log: Vec<String>,
    /// Order key for user-reorder mode.
    #[serde(default)]
    pub order: i64,

    // ---- runtime only (not persisted) ----
    #[serde(skip)]
    pub speed_bps: f64,
    #[serde(skip)]
    pub upload_bps: f64,
    #[serde(skip)]
    pub display_progress: f64,
    #[serde(skip)]
    pub display_speed: f64,
    #[serde(skip)]
    pub peers: usize,
    #[serde(skip)]
    pub seeds: usize,
}

impl DownloadItem {
    pub fn new(url: String, folder: PathBuf, kind: SourceKind) -> Self {
        let filename = if kind == SourceKind::Torrent || kind == SourceKind::Magnet {
            "torrent".to_string()
        } else {
            util::guess_filename(&url)
        };
        DownloadItem {
            id: util::new_id(),
            url,
            mirrors: Vec::new(),
            filename,
            folder,
            kind,
            status: DlStatus::Queued,
            error: String::new(),
            comment: String::new(),
            category: String::new(),
            tags: Vec::new(),
            priority: 0,
            total_size: 0,
            downloaded: 0,
            uploaded: 0,
            connections: 0,
            speed_limit: 0,
            upload_limit: 0,
            opts: RequestOpts::default(),
            checksum: None,
            added_at: util::now_unix(),
            completed_at: None,
            resumed_count: 0,
            final_url: String::new(),
            supports_range: false,
            chunks: Vec::new(),
            torrent_mode: TORRENT_MODE_NORMAL,
            info_hash: String::new(),
            torrent_file: String::new(),
            magnet: String::new(),
            selected_files: Vec::new(),
            hls_done: Vec::new(),
            hls_total: 0,
            log: Vec::new(),
            order: 0,
            speed_bps: 0.0,
            upload_bps: 0.0,
            display_progress: 0.0,
            display_speed: 0.0,
            peers: 0,
            seeds: 0,
        }
    }

    pub fn all_urls(&self) -> Vec<String> {
        let mut v = vec![self.url.clone()];
        for m in &self.mirrors {
            if !m.is_empty() && m != &self.url {
                v.push(m.clone());
            }
        }
        v
    }

    pub fn part_path(&self) -> PathBuf {
        self.folder.join(format!("{}.part", self.filename))
    }

    pub fn final_path(&self) -> PathBuf {
        self.folder.join(&self.filename)
    }

    /// Filename actually used for the completed file (torrent folder items
    /// keep the torrent name as their root directory).
    pub fn progress(&self) -> f64 {
        if self.status == DlStatus::Completed {
            return 1.0;
        }
        if self.total_size == 0 {
            return 0.0;
        }
        (self.downloaded as f64 / self.total_size as f64).clamp(0.0, 1.0)
    }

    pub fn eta_secs(&self) -> f64 {
        if self.speed_bps <= 1.0 || self.total_size <= self.downloaded {
            return f64::NAN;
        }
        (self.total_size - self.downloaded) as f64 / self.speed_bps
    }

    pub fn push_log(&mut self, line: impl Into<String>) {
        self.log.push(line.into());
        if self.log.len() > 200 {
            let drop = self.log.len() - 200;
            self.log.drain(0..drop);
        }
    }

    pub fn recompute_downloaded(&mut self) {
        if !self.chunks.is_empty() {
            self.downloaded = self
                .chunks
                .iter()
                .map(|c| {
                    if c.complete {
                        c.len()
                    } else {
                        c.done.min(c.len())
                    }
                })
                .sum();
        }
    }
}

/// Events from the engine (tokio side) to the UI state (iced side).
/// Sent over a std mpsc channel and drained on the UI tick.
#[derive(Debug, Clone)]
pub enum EngineEvent {
    /// A download started / changed status.
    StatusChanged {
        id: String,
        status: DlStatus,
        error: String,
    },
    /// Periodic progress snapshot from the reporter task.
    Progress {
        id: String,
        downloaded: u64,
        uploaded: u64,
        total_size: u64,
        chunks: Vec<Chunk>,
        hls_done: Vec<usize>,
        peers: usize,
        seeds: usize,
        filename: String,
        final_url: String,
        supports_range: bool,
    },
    Log {
        id: String,
        line: String,
    },
    /// Download finished successfully (post actions: notify, convert…).
    Finished {
        id: String,
    },
    /// Whole-engine snapshot request answer (speeds stay in UI via deltas).
    Failed {
        id: String,
        error: String,
    },
}

/// Commands from UI/CLI/bridge to the engine loop.
#[derive(Debug, Clone)]
pub enum EngineCmd {
    Start {
        item: DownloadItem,
    },
    Pause {
        id: String,
    },
    Cancel {
        id: String,
    },
    /// Live-update one item's per-download limits (0 = unlimited).
    SetItemLimits {
        id: String,
        down_bps: u64,
        up_bps: u64,
    },
    /// Live-update a torrent's transfer mode (0/1/2, see TORRENT_MODE_*).
    SetTorrentMode {
        id: String,
        mode: u8,
    },
}

/// A user category (FDM categories manager).
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Category {
    pub name: String,
    /// `#RRGGBB` tint used in the sidebar.
    pub color: String,
    /// Subfolder under the default folder; empty = default folder.
    pub folder: String,
    /// Lowercase extensions without dots, e.g. "mp4,mkv".
    pub extensions: String,
}

impl Category {
    pub fn matches_ext(&self, ext: &str) -> bool {
        if ext.is_empty() {
            return false;
        }
        self.extensions
            .split(',')
            .any(|e| e.trim().trim_start_matches('.').eq_ignore_ascii_case(ext))
    }
}

pub fn default_categories() -> Vec<Category> {
    let mk = |name: &str, color: &str, folder: &str, exts: &str| Category {
        name: name.to_string(),
        color: color.to_string(),
        folder: folder.to_string(),
        extensions: exts.to_string(),
    };
    vec![
        mk(
            "Video",
            "#38BDF8",
            "Video",
            "mp4,mkv,mov,avi,wmv,webm,m4v,mpg,mpeg,flv,3gp,ts",
        ),
        mk("Music", "#34D399", "Music", "mp3,flac,wav,ogg,aac,m4a,opus"),
        mk(
            "Pictures",
            "#F472B6",
            "Pictures",
            "jpg,jpeg,png,gif,webp,bmp,tiff,svg,ico,avif",
        ),
        mk(
            "Documents",
            "#FBBF24",
            "Documents",
            "pdf,doc,docx,xls,xlsx,ppt,pptx,txt,rtf,odt,epub,md",
        ),
        mk("Programs", "#A78BFA", "", "exe,msi,appx,apk"),
        mk("Archives", "#FB923C", "", "zip,rar,7z,tar,gz,bz2,xz,iso"),
        mk("Torrents", "#F87171", "", "torrent"),
    ]
}

/// Auto-assign a category by extension when the user did not pick one.
pub fn auto_category(filename: &str, categories: &[Category]) -> String {
    let ext = util::ext_of(filename);
    for c in categories {
        if c.matches_ext(&ext) {
            return c.name.clone();
        }
    }
    String::new()
}
