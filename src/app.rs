//! Diffract application state and update loop.
//! The engine runs on tokio side-threads; this UI drains its events on
//! the animation tick (16ms while busy/animating, 120ms when idle).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use iced::event::{Event, Status};
use iced::keyboard::{Event as KeyEvent, Key};
use iced::widget::text_editor;
use iced::window::{self, Id as WindowId};
use iced::{Element, Point, Subscription, Task};

use crate::bridge::{AddRequest, BridgeEvent};
use crate::engine::torrent::{self, TorrentMeta, TorrentParseOut};
use crate::engine::{EngineShared, RunOutcome};
use crate::icons;
use crate::model::*;
use crate::platform;
use crate::settings::{CloseBehavior, SCHED_LIMIT, SCHED_NORMAL, SCHED_PAUSE, Settings};
use crate::theme::{Colors, approach, ease_out};
use crate::tray::{TrayCmd, TrayHandle, TrayState};
use crate::ui::dialogs::{
    AddState, AddTab, ImportEntry, SettingsForm, SettingsPage, SiteLink, TorrentFileRow,
};
use crate::util;

// ------------------------------------------------------------------ types

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavFilter {
    All,
    Active,
    Completed,
    Paused,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortField {
    Name,
    Size,
    Progress,
    Downloaded,
    Speed,
    Eta,
    Status,
    Added,
    Category,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Modal {
    Add,
    Settings,
    SpeedLimit,
    Rename,
    ConfirmDelete,
    About,
}

#[derive(Debug, Clone)]
pub struct ContextMenuState {
    pub x: f32,
    pub y: f32,
    pub item: Option<String>,
}

/// Right-click menu for text fields (paste/copy/cut). `target` is a
/// field id: url/batch/mirrors editors or folder/filename/tags/
/// comment/search inputs.
#[derive(Debug, Clone)]
pub struct TextMenuState {
    pub target: &'static str,
    pub x: f32,
    pub y: f32,
}

#[derive(Debug, Clone)]
pub enum ToastAction {
    OpenItem(String),
    AddFromClipboard(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastKind {
    Info,
    Success,
    Warn,
    Error,
}

#[derive(Debug, Clone)]
pub struct Toast {
    pub id: String,
    pub kind: ToastKind,
    pub title: String,
    pub body: String,
    pub action: Option<ToastAction>,
    pub born: Instant,
}

impl Toast {
    pub fn entrance(&self, now: Instant) -> f32 {
        let age = now.duration_since(self.born).as_secs_f32();
        let in_e = ease_out(age / 0.25);
        let out_start = 6.0;
        if age > out_start {
            ease_out((6.5 - age).max(0.0) / 0.5)
        } else {
            in_e
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Shortcut {
    AddNew,
    FocusSearch,
    OpenSettings,
    SelectAll,
    CopyUrls,
    CopyPaths,
    PauseSel,
    ResumeSel,
    Delete,
    Escape,
    Enter,
    F2,
    QuitApp,
}

#[derive(Debug, Clone)]
pub enum ContextAction {
    Pause,
    Resume,
    Restart,
    Open,
    OpenInPane,
    OpenFolder,
    CopyUrl,
    CopyPath,
    Rename,
    DeleteAsk,
    Priority(i32),
    SpeedLimit(u64),
    Category(String),
    TorrentMode(u8),
    RemoveFromList,
    VerifyChecksum,
    Properties,
    PauseAll,
    ResumeAll,
    AddFromClipboard,
    OpenSettings,
    OpenScheduler,
    OpenCategories,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum WinAction {
    Show,
    Hide,
    Close,
}

pub struct AppLaunch {
    pub cmd_tx: tokio::sync::mpsc::Sender<EngineCmd>,
    pub events_rx: mpsc::Receiver<EngineEvent>,
    pub bridge_rx: mpsc::Receiver<BridgeEvent>,
    pub tray: Option<TrayHandle>,
    pub tray_rx: Option<mpsc::Receiver<TrayCmd>>,
    pub bridge_shared: crate::bridge::SharedBridge,
    pub pending_adds: Vec<AddRequest>,
    pub preset_folder: Option<String>,
    pub engine_shared: std::sync::Arc<EngineShared>,
}

pub struct App {
    pub(crate) cmd_tx: tokio::sync::mpsc::Sender<EngineCmd>,
    pub(crate) events_rx: mpsc::Receiver<EngineEvent>,
    pub(crate) bridge_rx: mpsc::Receiver<BridgeEvent>,
    pub(crate) tray: Option<TrayHandle>,
    pub(crate) tray_rx: Option<mpsc::Receiver<TrayCmd>>,
    pub(crate) bridge_shared: crate::bridge::SharedBridge,
    pub(crate) engine_shared: std::sync::Arc<EngineShared>,
    convert_tx: mpsc::Sender<(String, String)>,
    convert_rx: mpsc::Receiver<(String, String)>,

    pub(crate) settings: Settings,
    pub(crate) settings_form: SettingsForm,
    pub(crate) items: Vec<DownloadItem>,
    pub(crate) selected: HashSet<String>,
    pub(crate) focused: Option<String>,
    pub(crate) anchor: Option<String>,
    last_click: Option<(String, Instant)>,

    pub(crate) filter: NavFilter,
    pub(crate) category_filter: Option<String>,
    pub(crate) tag_filter: Option<String>,
    pub(crate) search: String,
    pub(crate) sort_field: SortField,
    pub(crate) sort_asc: bool,

    pub(crate) hover_id: Option<String>,
    pub(crate) hover_anim: HashMap<String, f32>,
    pub(crate) born: HashMap<String, Instant>,
    samples: HashMap<String, (u64, u64, Instant)>,

    pub(crate) speed_down_hist: Vec<f64>,
    pub(crate) speed_up_hist: Vec<f64>,
    pub(crate) total_down_display: f64,
    pub(crate) total_up_display: f64,

    last_tick: Instant,
    session_start: Instant,
    last_hist_sample: Instant,
    last_save: Instant,
    dirty: bool,
    settings_dirty: bool,
    last_settings_save: Instant,
    chrome_applied: Option<(bool, u32, u32, u32)>,
    last_scheduler_check: Instant,
    sched_mode: u8,
    sched_pause_active: bool,
    sched_paused_ids: HashSet<String>,
    last_clipboard_check: Instant,
    last_clipboard: String,
    clipboard: Option<arboard::Clipboard>,
    last_tray_check: Instant,

    pub(crate) toasts: Vec<Toast>,
    pub(crate) context_menu: Option<ContextMenuState>,
    pub(crate) text_menu: Option<TextMenuState>,
    pub(crate) modal: Option<Modal>,
    modal_opened_at: Instant,
    page_changed_at: Instant,

    pub(crate) add_state: AddState,
    pub(crate) rename: Option<(String, String)>,
    pub(crate) confirm_delete: Option<Vec<String>>,

    pub(crate) mouse_pos: (f32, f32),
    pub(crate) window_size: (f32, f32),
    ctrl_down: bool,
    shift_down: bool,
    window_hidden: bool,
    /// Dialog dragging (grip strip in modal_shell): current offset
    /// from center, whether a drag is in progress, and the anchors.
    pub(crate) modal_offset: (f32, f32),
    modal_dragging: bool,
    modal_drag_start_mouse: (f32, f32),
    modal_drag_start_offset: (f32, f32),
    /// Cached Pane detection for the status bar (refreshed every
    /// few seconds on the tick; probing the filesystem/registry on
    /// every frame was a steady jank source).
    pub(crate) pane_status: String,
    last_pane_check: Instant,
    /// Scroll offset of the download list (for windowed rendering
    /// of large lists; updated via scrollable::on_scroll).
    pub(crate) list_scroll: f32,
    /// Active divider drag: "sidebar" | "settingsnav".
    resize_target: Option<&'static str>,
    last_autopaste_check: Instant,
    last_auto_pasted: String,
    quitting: bool,
    pending_window_action: Option<WinAction>,
    pending_restarts: HashSet<String>,
    torrent_meta_cache: HashMap<String, TorrentMeta>,
    /// Ids whose .torrent failed to parse (negative cache, see
    /// ensure_torrent_cache).
    torrent_meta_miss: HashSet<String>,
    order_counter: i64,
    os_animations: bool,
}

// ------------------------------------------------------------------ messages

#[derive(Debug, Clone)]
pub enum Message {
    Tick(Instant),
    WindowGot(Option<WindowId>),
    CloseRequested(WindowId),
    WindowResized(iced::Size),
    ModifiersChanged { control: bool, shift: bool },
    Shortcut(Shortcut),
    MouseMoved(Point),
    DroppedPath(PathBuf),

    OpenAddModal(AddTab),
    OpenSettings,
    OpenSettingsPage(SettingsPage),
    OpenScheduler,
    OpenSpeedLimit,
    ApplySpeedLimit,
    OpenAbout,
    PauseSelected,
    ResumeSelected,
    DeleteSelectedClicked,
    SearchChanged(String),
    SearchSubmit,
    ListScrolled(f32),
    NavSelected(NavFilter),
    CategoryClicked(String),
    TagClicked(String),
    SortClicked(SortField),
    RowClicked(String),
    RowRightClicked(String),
    RowHover(Option<String>),
    BackgroundClicked,
    BackgroundRightClicked,
    CloseContextMenu,
    ContextAction(crate::app::ContextAction),
    ItemAction(String, crate::app::ContextAction),
    CloseModal,
    BackdropClicked,
    ModalDragPress,
    MouseReleased,
    SidebarResizePress(&'static str),
    OpenTextMenu(&'static str),
    CloseTextMenu,
    TextMenuAction(&'static str),
    BottomTabSelected(String),
    HideBottomPanel,
    ClearLogClicked(String),
    ToastClicked(String),
    ToastDismissed(String),
    TorrentFileToggleBottom(String, usize, bool),

    // Add dialog fields
    AddTabSelected(AddTab),
    AddUrlEdited(text_editor::Action),
    AddMirrorsEdited(text_editor::Action),
    BatchEdited(text_editor::Action),
    AddFilenameChanged(String),
    AddFolderChanged(String),
    AddTagsChanged(String),
    AddCommentChanged(String),
    AddCategorySelected(String),
    AddPrioritySelected(i32),
    AddAutoStartToggled(bool),
    AddAdvancedToggled,
    AddConnectionsChanged(String),
    AddSpeedLimitChanged(String),
    AddUsernameChanged(String),
    AddPasswordChanged(String),
    AddUserAgentChanged(String),
    AddRefererChanged(String),
    AddCookiesChanged(String),
    AddHeadersChanged(String),
    AddChecksumAlgoChanged(String),
    AddChecksumValueChanged(String),
    AddBrowseFolder,
    AddBrowseInPane,
    AddPasteClicked,
    AddProbeClicked,
    ProbeDone(Result<crate::engine::http::ProbeInfo, String>),
    AddDownloadClicked,
    BatchDownloadClicked,
    BatchLoadFileClicked,
    // Torrent tab
    AddTorrentPathChanged(String),
    AddMagnetChanged(String),
    TorrentBrowseClicked,
    TorrentParseClicked,
    TorrentMetaLoaded(Result<TorrentParseOut, String>),
    TorrentFileToggled(usize, bool),
    TorrentDownloadClicked,
    // Site tab
    SiteUrlChanged(String),
    SiteFilterChanged(String),
    SiteProbeClicked,
    SiteLoaded(Result<Vec<String>, String>),
    SiteLinkToggled(usize, bool),
    SiteSelectAllShown,
    SiteClearSelection,
    SiteDownloadClicked,
    // Import tab
    ImportPathChanged(String),
    ImportBrowseClicked,
    ImportEntryToggled(usize, bool),
    ImportDownloadClicked,

    // Settings
    SettingsPageSelected(SettingsPage),
    FormText(&'static str, String),
    FormToggle(&'static str, bool),
    FormSelect(&'static str, String),

    FormCloseBehaviorSelected(crate::settings::CloseBehavior),
    FormFileManagerSelected(crate::settings::FileManagerChoice),
    FormColumnToggled(String, bool),
    SettingsBrowseFolder,
    SettingsSaveClicked,
    ResetSettingsClicked,
    RegisterAssocsClicked,
    UnregisterAssocsClicked,
    BridgePingClicked,
    BridgePingDone(bool),
    OpenDataFolderClicked,
    ExportSettingsClicked,
    ImportSettingsClicked,
    SchedBrushSelected(u8),
    SchedCellClicked(usize, usize),
    SchedDayClicked(usize),
    RuleSelectClicked(usize),
    RuleSaveClicked,
    RuleRemoveClicked,
    RuleClearClicked,
    RuleBrowseFolderClicked,
    ToggleSidebar,
    UpdateCheckDone(Option<String>),
    CatFieldChanged(usize, u8, String),
    CatColorClicked(usize),
    CatAddClicked,
    CatDeleteClicked(usize),

    RenameChanged(String),
    RenameConfirmClicked,
    DeleteConfirmListOnly,
    DeleteConfirmWithFiles,
    ChecksumVerified(String, Result<(), String>),
}

// ------------------------------------------------------------------ boot

pub fn boot(launch: AppLaunch) -> (App, Task<Message>) {
    let settings = crate::settings::load_settings();
    let mut items = crate::settings::load_downloads();
    let now = Instant::now();
    // Interrupted downloads come back paused with their chunk maps intact.
    for it in items.iter_mut() {
        if it.status.is_active() {
            it.status = DlStatus::Paused;
        }
        it.recompute_downloaded();
        it.display_progress = it.progress();
        it.speed_bps = 0.0;
        it.display_speed = 0.0;
    }
    let order_counter = items.iter().map(|i| i.order).max().unwrap_or(0);
    let mut born: HashMap<String, Instant> = HashMap::new();
    for (i, it) in items.iter().enumerate() {
        born.insert(it.id.clone(), now + Duration::from_millis((i as u64) * 18));
    }
    let settings_form = SettingsForm::from_settings(&settings);
    let mut add_state = AddState::new(&settings, launch.preset_folder.as_deref());
    // Fresh-instance CLI adds: prefill the Add dialog for confirmation.
    if !launch.pending_adds.is_empty() {
        let mut urls: Vec<String> = Vec::new();
        for req in &launch.pending_adds {
            let u = if !req.url.is_empty() {
                req.url.clone()
            } else {
                req.magnet.clone()
            };
            if !u.is_empty() {
                urls.push(u);
            }
        }
        if !urls.is_empty() {
            add_state.url_editor = text_editor::Content::with_text(&urls.join("\n"));
            if let Some(first) = launch.pending_adds.first() {
                if !first.folder.is_empty() {
                    add_state.folder = first.folder.clone();
                }
                if !first.category.is_empty() {
                    add_state.category = first.category.clone();
                }
                if !first.filename.is_empty() {
                    add_state.filename = first.filename.clone();
                }
                // .torrent file drops open the Torrent tab.
                if !first.torrent_file.is_empty() {
                    add_state.torrent_path = first.torrent_file.clone();
                    add_state.tab = AddTab::Torrent;
                }
            }
        }
    }
    let open_modal = if !launch.pending_adds.is_empty() || launch.preset_folder.is_some() {
        Some(Modal::Add)
    } else {
        None
    };
    let (_ctx, ev_rx) = ((), launch.events_rx);
    let (convert_tx, convert_rx) = mpsc::channel::<(String, String)>();
    let pane_status0 = compute_pane_status(&settings.pane_exe);
    let settings0_window_width = settings.window_width;
    let settings0_window_height = settings.window_height;
    let app = App {
        cmd_tx: launch.cmd_tx,
        events_rx: ev_rx,
        bridge_rx: launch.bridge_rx,
        tray: launch.tray,
        tray_rx: launch.tray_rx,
        bridge_shared: launch.bridge_shared,
        engine_shared: launch.engine_shared.clone(),
        convert_tx,
        convert_rx,
        settings_form,
        settings,
        items,
        selected: HashSet::new(),
        focused: None,
        anchor: None,
        last_click: None,
        filter: NavFilter::All,
        category_filter: None,
        tag_filter: None,
        search: String::new(),
        sort_field: SortField::Added,
        sort_asc: true,
        hover_id: None,
        hover_anim: HashMap::new(),
        born,
        samples: HashMap::new(),
        speed_down_hist: Vec::new(),
        speed_up_hist: Vec::new(),
        total_down_display: 0.0,
        total_up_display: 0.0,
        last_tick: now,
        session_start: now,
        last_hist_sample: now,
        last_save: now,
        dirty: false,
        settings_dirty: false,
        last_settings_save: now,
        chrome_applied: None,
        last_scheduler_check: now,
        sched_mode: SCHED_NORMAL,
        sched_pause_active: false,
        sched_paused_ids: HashSet::new(),
        last_clipboard_check: now,
        last_clipboard: String::new(),
        clipboard: None,
        last_tray_check: now,
        toasts: Vec::new(),
        context_menu: None,
        text_menu: None,
        modal: open_modal,
        modal_opened_at: now,
        page_changed_at: now,
        add_state,
        rename: None,
        confirm_delete: None,
        mouse_pos: (0.0, 0.0),
        window_size: (settings0_window_width, settings0_window_height),
        ctrl_down: false,
        shift_down: false,
        window_hidden: false,
        modal_offset: (0.0, 0.0),
        modal_dragging: false,
        modal_drag_start_mouse: (0.0, 0.0),
        modal_drag_start_offset: (0.0, 0.0),
        pane_status: pane_status0,
        last_pane_check: now,
        list_scroll: 0.0,
        resize_target: None,
        last_autopaste_check: now,
        last_auto_pasted: String::new(),
        quitting: false,
        pending_window_action: None,
        pending_restarts: HashSet::new(),
        torrent_meta_cache: HashMap::new(),
        torrent_meta_miss: HashSet::new(),
        order_counter,
        os_animations: platform::animations_enabled_by_os(),
    };
    // Resume on startup (if enabled) re-queues incomplete downloads.
    if app.settings.resume_on_startup {
        let to_start: Vec<DownloadItem> = app
            .items
            .iter()
            .filter(|i| {
                matches!(i.status, DlStatus::Paused | DlStatus::Queued) && !i.status.is_done()
            })
            .cloned()
            .collect();
        for mut it in to_start {
            it.status = DlStatus::Queued;
            let _ = app.cmd_tx.try_send(EngineCmd::Start { item: it });
        }
    }
    app.apply_effective_limits();
    // Publish capture rules to the bridge immediately (it starts
    // before the UI and must not answer /capture with stale rules).
    crate::theme::set_zoom(app.settings.zoom);
    crate::theme::set_font_scale(app.settings.font_scale);
    crate::theme::set_font_family(&app.settings.font_family);
    {
        let mut shared = app.bridge_shared.lock().unwrap();
        shared.capture_enabled = app.settings.capture_enabled;
        shared.capture_rules = app.settings.capture_rules.clone();
    }
    let update_task = if app.settings.check_updates && !app.settings.update_url.trim().is_empty() {
        let url = app.settings.update_url.trim().to_string();
        Task::perform(fetch_latest_version(url), Message::UpdateCheckDone)
    } else {
        Task::none()
    };
    (app, update_task)
}

// ------------------------------------------------------------------ helpers

impl App {
    /// Theme fields currently in effect. While Settings is open this
    /// is the *form* being edited (live preview: colours, custom
    /// hex values etc. apply to the whole window immediately);
    /// otherwise the saved settings.
    fn theme_fields(&self) -> (&str, &str, &str) {
        if matches!(self.modal, Some(Modal::Settings)) {
            (
                &self.settings_form.theme_preset,
                &self.settings_form.custom_bg,
                &self.settings_form.custom_accent,
            )
        } else {
            (
                &self.settings.theme_preset,
                &self.settings.custom_bg,
                &self.settings.custom_accent,
            )
        }
    }
    pub fn colors(&self) -> Colors {
        let (preset, bg, accent) = self.theme_fields();
        match preset {
            "dark" => Colors::dark(),
            "light" => Colors::light(),
            "midnight" | "ocean" | "forest" | "sunset" => {
                Colors::preset(preset).unwrap_or_else(Colors::dark)
            }
            "custom" => Colors::custom(bg, accent),
            _ => Colors::for_mode(self.is_dark()),
        }
    }
    /// Title bar colours derived from the active theme (panels are
    /// alpha-composited over the window background so the native
    /// caption matches the in-app header seamlessly).
    fn chrome_spec(&self) -> (bool, (u8, u8, u8), (u8, u8, u8), (u8, u8, u8)) {
        let c = self.colors();
        let bg = c.bg;
        let blend = |fg: iced::Color| -> (u8, u8, u8) {
            let a = fg.a.clamp(0.0, 1.0);
            let f =
                |f: f32, b: f32| ((f * a + b * (1.0 - a)).clamp(0.0, 1.0) * 255.0).round() as u8;
            (f(fg.r, bg.r), f(fg.g, bg.g), f(fg.b, bg.b))
        };
        let solid = |col: iced::Color| -> (u8, u8, u8) {
            (
                (col.r.clamp(0.0, 1.0) * 255.0).round() as u8,
                (col.g.clamp(0.0, 1.0) * 255.0).round() as u8,
                (col.b.clamp(0.0, 1.0) * 255.0).round() as u8,
            )
        };
        (
            self.is_dark(),
            blend(c.panel),
            solid(c.text),
            blend(c.border),
        )
    }
    pub fn is_dark(&self) -> bool {
        let (preset, bg, _) = self.theme_fields();
        match preset {
            "dark" | "midnight" | "ocean" | "forest" | "sunset" => true,
            "light" => false,
            "custom" => crate::theme::Colors::luminance(bg)
                .map(|l| l < 0.35)
                .unwrap_or(true),
            _ => match self.settings.theme {
                crate::settings::ThemeMode::Dark => true,
                crate::settings::ThemeMode::Light => false,
                crate::settings::ThemeMode::System => platform::os_dark_mode(),
            },
        }
    }
    /// Re-apply saved font/zoom globals (live-preview rollback on
    /// cancelling Settings).
    fn restore_theme_setters(&self) {
        crate::theme::set_zoom(self.settings.zoom);
        crate::theme::set_font_scale(self.settings.font_scale);
        crate::theme::set_font_family(&self.settings.font_family);
    }
    /// Effective sidebar mode: 0 hidden, 1 compact, 2 full.
    pub fn sidebar_mode(&self) -> u8 {
        self.settings.sidebar_mode.min(2)
    }
    pub fn now(&self) -> Instant {
        self.last_tick
    }
    pub fn animations_on(&self) -> bool {
        self.settings.animations && !self.settings.reduce_motion && self.os_animations
    }
    pub fn modal_entrance(&self) -> f32 {
        if !self.animations_on() {
            return 1.0;
        }
        ease_out(
            self.last_tick
                .duration_since(self.modal_opened_at)
                .as_secs_f32()
                / 0.20,
        )
    }
    pub fn page_transition(&self) -> f32 {
        if !self.animations_on() {
            return 1.0;
        }
        ease_out(
            self.last_tick
                .duration_since(self.page_changed_at)
                .as_secs_f32()
                / 0.20,
        )
    }
    pub fn row_entrance(&self, id: &str) -> f32 {
        if !self.animations_on() {
            return 1.0;
        }
        match self.born.get(id) {
            Some(t) => ease_out(self.last_tick.duration_since(*t).as_secs_f32() / 0.26),
            None => 1.0,
        }
    }
    pub fn session_started(&self) -> Instant {
        self.session_start
    }
    pub fn graph_phase(&self) -> f32 {
        (self
            .last_tick
            .duration_since(self.session_start)
            .as_secs_f32()
            * 4.0)
            .sin()
            .abs()
            * 3.0
    }
    pub fn animating(&self) -> bool {
        if self.modal.is_some() && self.modal_entrance() < 1.0 {
            return true;
        }
        if self.page_transition() < 1.0 {
            return true;
        }
        if self
            .born
            .values()
            .any(|t| self.last_tick.duration_since(*t).as_secs_f32() < 0.30)
        {
            return true;
        }
        if !self.toasts.is_empty() {
            return true;
        }
        if self.items.iter().any(|i| i.status.is_active()) {
            return true;
        }
        if self.hover_anim.values().any(|v| *v > 0.02 && *v < 0.98) {
            return true;
        }
        if self
            .items
            .iter()
            .any(|i| (i.display_progress - i.progress()).abs() > 0.002)
        {
            return true;
        }
        if self.add_state.probing || self.add_state.torrent_busy || self.add_state.site_loading {
            return true;
        }
        false
    }
    pub fn effective_down_limit(&self) -> u64 {
        if self.settings.scheduler.enabled && self.settings.scheduler.current_mode() == SCHED_LIMIT
        {
            let l = self.settings.scheduler.limit_bps;
            if l > 0 {
                return l;
            }
        }
        self.settings.global_speed_limit
    }
    pub fn effective_up_limit(&self) -> u64 {
        if self.settings.scheduler.enabled && self.settings.scheduler.current_mode() == SCHED_LIMIT
        {
            let l = self.settings.scheduler.upload_limit_bps;
            if l > 0 {
                return l;
            }
        }
        self.settings.global_upload_limit
    }
    fn apply_effective_limits(&self) {
        self.engine_shared
            .global_down
            .set_rate(self.effective_down_limit());
        self.engine_shared
            .global_up
            .set_rate(self.effective_up_limit());
    }
    pub fn focused_item(&self) -> Option<&DownloadItem> {
        if let Some(id) = &self.focused {
            if let Some(it) = self.items.iter().find(|i| &i.id == id) {
                return Some(it);
            }
        }
        for id in &self.selected {
            if let Some(it) = self.items.iter().find(|i| &i.id == id) {
                return Some(it);
            }
        }
        None
    }
    pub fn visible_items(&self) -> Vec<&DownloadItem> {
        let q = self.search.trim().to_ascii_lowercase();
        let mut out: Vec<&DownloadItem> = self
            .items
            .iter()
            .filter(|i| {
                let nav_ok = match self.filter {
                    NavFilter::All => true,
                    NavFilter::Active => i.status.is_active(),
                    NavFilter::Completed => i.status.is_done(),
                    NavFilter::Paused => matches!(i.status, DlStatus::Paused | DlStatus::Queued),
                    NavFilter::Failed => i.status == DlStatus::Failed,
                };
                if !nav_ok {
                    return false;
                }
                if let Some(cat) = &self.category_filter {
                    if &i.category != cat {
                        return false;
                    }
                }
                if let Some(tag) = &self.tag_filter {
                    if !i.tags.contains(tag) {
                        return false;
                    }
                }
                if !q.is_empty() {
                    let hay = format!(
                        "{} {} {} {}",
                        i.filename,
                        i.url,
                        i.category,
                        i.tags.join(" ")
                    )
                    .to_ascii_lowercase();
                    if !hay.contains(&q) {
                        return false;
                    }
                }
                true
            })
            .collect();
        let asc = self.sort_asc;
        out.sort_by(|a, b| {
            let ord = match self.sort_field {
                SortField::Name => a
                    .filename
                    .to_ascii_lowercase()
                    .cmp(&b.filename.to_ascii_lowercase()),
                SortField::Size => a.total_size.cmp(&b.total_size),
                SortField::Progress => a
                    .progress()
                    .partial_cmp(&b.progress())
                    .unwrap_or(std::cmp::Ordering::Equal),
                SortField::Downloaded => a.downloaded.cmp(&b.downloaded),
                SortField::Speed => a
                    .display_speed
                    .partial_cmp(&b.display_speed)
                    .unwrap_or(std::cmp::Ordering::Equal),
                SortField::Eta => {
                    let ea = a.eta_secs();
                    let eb = b.eta_secs();
                    match (ea.is_finite(), eb.is_finite()) {
                        (true, true) => ea.partial_cmp(&eb).unwrap_or(std::cmp::Ordering::Equal),
                        (true, false) => std::cmp::Ordering::Less,
                        (false, true) => std::cmp::Ordering::Greater,
                        (false, false) => std::cmp::Ordering::Equal,
                    }
                }
                SortField::Status => (a.status.label()).cmp(b.status.label()),
                SortField::Added => a
                    .added_at
                    .cmp(&b.added_at)
                    .then_with(|| a.order.cmp(&b.order)),
                SortField::Category => a
                    .category
                    .to_ascii_lowercase()
                    .cmp(&b.category.to_ascii_lowercase()),
            };
            if asc { ord } else { ord.reverse() }
        });
        out
    }
    pub fn torrent_meta_for(&self, id: &str) -> Option<TorrentMeta> {
        self.torrent_meta_cache.get(id).cloned()
    }
    fn item_mut(&mut self, id: &str) -> Option<&mut DownloadItem> {
        self.items.iter_mut().find(|i| i.id == id)
    }
    fn toast(
        &mut self,
        title: impl Into<String>,
        body: impl Into<String>,
        action: Option<ToastAction>,
    ) {
        self.toast_kind(ToastKind::Info, title, body, action);
    }
    fn toast_kind(
        &mut self,
        kind: ToastKind,
        title: impl Into<String>,
        body: impl Into<String>,
        action: Option<ToastAction>,
    ) {
        self.toasts.push(Toast {
            id: util::new_id(),
            kind,
            title: title.into(),
            body: body.into(),
            action,
            born: Instant::now(),
        });
        if self.toasts.len() > 4 {
            self.toasts.remove(0);
        }
    }
    fn clipboard_get(&mut self) -> Option<String> {
        if let Some(cb) = &mut self.clipboard {
            return cb.get_text().ok();
        }
        let mut cb = arboard::Clipboard::new().ok()?;
        let t = cb.get_text().ok();
        self.clipboard = Some(cb);
        t
    }
    fn clipboard_set(&mut self, text: &str) -> bool {
        if let Some(cb) = &mut self.clipboard {
            return cb.set_text(text.to_string()).is_ok();
        }
        match arboard::Clipboard::new() {
            Ok(mut cb) => {
                let ok = cb.set_text(text.to_string()).is_ok();
                self.clipboard = Some(cb);
                ok
            }
            Err(_) => false,
        }
    }
    fn ensure_torrent_cache(&mut self) {
        // Parse .torrent metadata lazily, only for the focused /
        // selected item (the bottom panel is the only consumer).
        // Previously every torrent item was (re)tried on every tick
        // — including missing/corrupt files, which re-read the same
        // failing path at 60fps forever. Failures are now negatively
        // cached in torrent_meta_miss.
        let targets: Vec<String> = self
            .items
            .iter()
            .filter(|i| {
                matches!(i.kind, SourceKind::Torrent | SourceKind::Magnet)
                    && !i.torrent_file.is_empty()
                    && !self.torrent_meta_cache.contains_key(&i.id)
                    && !self.torrent_meta_miss.contains(&i.id)
                    && (self.focused.as_deref() == Some(i.id.as_str())
                        || self.selected.contains(&i.id))
            })
            .map(|i| i.id.clone())
            .collect();
        for id in targets {
            let path = self
                .items
                .iter()
                .find(|i| i.id == id)
                .map(|i| i.torrent_file.clone())
                .unwrap_or_default();
            let parsed = std::fs::read(&path).ok().and_then(|data| {
                torrent::parse_torrent_bytes(&data)
                    .ok()
                    .map(|(meta, _)| meta)
            });
            match parsed {
                Some(meta) => {
                    self.torrent_meta_cache.insert(id, meta);
                }
                None => {
                    self.torrent_meta_miss.insert(id);
                }
            }
        }
    }
}

// ------------------------------------------------------------------ view / subscription

pub fn view(app: &App) -> Element<'_, Message> {
    crate::ui::main_view(app)
}

fn map_event(event: Event, status: Status, _window: WindowId) -> Option<Message> {
    match event {
        Event::Keyboard(KeyEvent::KeyPressed { key, modifiers, .. }) => {
            let mods = Message::ModifiersChanged {
                control: modifiers.control(),
                shift: modifiers.shift(),
            };
            if status == Status::Captured {
                return Some(mods);
            }
            let sc = match &key {
                Key::Character(ch) => {
                    let lower = ch
                        .chars()
                        .next()
                        .map(|c| c.to_ascii_lowercase())
                        .unwrap_or(' ');
                    if modifiers.control() && modifiers.shift() && lower == 'c' {
                        Some(Shortcut::CopyPaths)
                    } else if modifiers.control() {
                        match lower {
                            'n' => Some(Shortcut::AddNew),
                            'f' => Some(Shortcut::FocusSearch),
                            ',' => Some(Shortcut::OpenSettings),
                            'a' => Some(Shortcut::SelectAll),
                            'c' => Some(Shortcut::CopyUrls),
                            'p' => Some(Shortcut::PauseSel),
                            'q' => Some(Shortcut::QuitApp),
                            'r' => Some(Shortcut::ResumeSel),
                            _ => None,
                        }
                    } else {
                        None
                    }
                }
                Key::Named(n) => match n {
                    iced::keyboard::key::Named::Delete => Some(Shortcut::Delete),
                    iced::keyboard::key::Named::Escape => Some(Shortcut::Escape),
                    iced::keyboard::key::Named::Enter => Some(Shortcut::Enter),
                    iced::keyboard::key::Named::F2 => Some(Shortcut::F2),
                    _ => None,
                },
                _ => None,
            };
            match sc {
                Some(s) => Some(Message::Shortcut(s)),
                None => Some(mods),
            }
        }
        Event::Keyboard(KeyEvent::KeyReleased { modifiers, .. }) => {
            Some(Message::ModifiersChanged {
                control: modifiers.control(),
                shift: modifiers.shift(),
            })
        }
        Event::Mouse(iced::mouse::Event::ButtonReleased(_)) => Some(Message::MouseReleased),
        Event::Window(window::Event::FileDropped(p)) => Some(Message::DroppedPath(p)),
        Event::Window(window::Event::Resized(size)) => Some(Message::WindowResized(size)),
        _ => None,
    }
}

pub fn subscription(app: &App) -> Subscription<Message> {
    // 16ms while animating; 250ms idle (clipboard/scheduler/tray
    // checks are duration-gated inside the tick, so they still fire
    // on time); 500ms while hidden in the tray, where no pixels are
    // being produced at all. Each idle wakeup rebuilds the whole
    // view, so this is the main idle-CPU lever.
    let every = if app.window_hidden || (!app.animating() && app.items.len() > 150) {
        // Hidden, or a large static list: nothing on screen changes
        // at idle, so rebuild at 2Hz instead of 4Hz.
        500
    } else if app.animating() {
        16
    } else {
        250
    };
    Subscription::batch([
        iced::time::every(Duration::from_millis(every)).map(Message::Tick),
        iced::event::listen_with(map_event),
        window::close_requests().map(Message::CloseRequested),
    ])
}

// ------------------------------------------------------------------ update

pub fn update(app: &mut App, msg: Message) -> Task<Message> {
    let was_open = app.modal.is_some();
    let task = update_inner(app, msg);
    if !was_open && app.modal.is_some() {
        // Fresh dialog: forget any previous drag position.
        app.modal_offset = (0.0, 0.0);
        app.modal_dragging = false;
    }
    task
}

fn update_inner(app: &mut App, msg: Message) -> Task<Message> {
    match msg {
        Message::Tick(now) => return app.on_tick(now),
        Message::CloseRequested(id) => {
            // Close behaviour (Settings > General):
            // - Auto: hide to tray only while something is still
            //   downloading/queued; exit cleanly when idle.
            // - AlwaysTray: always hide (tray icon permitting).
            // - AlwaysExit: always quit (state is flushed to disk).
            if app.quitting {
                return window::close(id);
            }
            let still_downloading = app
                .items
                .iter()
                .any(|i| i.status.is_active() || i.status == DlStatus::Queued);
            let hide_to_tray = app.tray.is_some()
                && match app.settings.close_behavior {
                    CloseBehavior::AlwaysTray => true,
                    CloseBehavior::AlwaysExit => false,
                    CloseBehavior::Auto => still_downloading,
                };
            crate::settings::append_debug_log(&format!(
                "close requested: behavior={:?} tray={} still_downloading={} -> {}",
                app.settings.close_behavior,
                app.tray.is_some(),
                still_downloading,
                if hide_to_tray { "hide to tray" } else { "exit" }
            ));
            if hide_to_tray {
                app.window_hidden = true;
                app.update_tray_and_bridge();
                return window::set_mode(id, window::Mode::Hidden);
            }
            crate::settings::save_downloads(&app.items);
            crate::settings::save_settings(&app.settings);
            return window::close(id);
        }
        Message::WindowGot(id_opt) => {
            if let Some(id) = id_opt {
                match app.pending_window_action.take() {
                    Some(WinAction::Show) => {
                        app.window_hidden = false;
                        return Task::batch([
                            window::set_mode(id, window::Mode::Windowed),
                            window::minimize(id, false),
                            window::gain_focus(id),
                        ]);
                    }
                    Some(WinAction::Hide) => {
                        app.window_hidden = true;
                        return window::set_mode(id, window::Mode::Hidden);
                    }
                    Some(WinAction::Close) => {
                        app.quitting = true;
                        return window::close(id);
                    }
                    None => {}
                }
            }
            return Task::none();
        }
        Message::WindowResized(size) => {
            app.window_size = (size.width, size.height);
            if size.width >= 700.0 && size.height >= 460.0 {
                app.settings.window_width = size.width.clamp(780.0, 3840.0);
                app.settings.window_height = size.height.clamp(520.0, 2160.0);
                app.settings_dirty = true;
            }
        }
        Message::ModifiersChanged { control, shift } => {
            app.ctrl_down = control;
            app.shift_down = shift;
        }
        Message::MouseMoved(p) => {
            if let Some(target) = app.resize_target {
                match target {
                    "sidebar" => {
                        app.settings.sidebar_width = p.x.clamp(150.0, 360.0);
                    }
                    "settingsnav" => {
                        let eff_w = 880.0f32.min((app.window_size.0 - 24.0).max(280.0));
                        let left = (app.window_size.0 - eff_w) / 2.0 + app.modal_offset.0 + 20.0;
                        let w = (p.x - left).clamp(140.0, 300.0);
                        app.settings_form.settings_nav_width = w;
                        app.settings.settings_nav_width = w;
                    }
                    "bottom" => {
                        let status_h = 34.0;
                        let max_h = (app.window_size.1 * 0.68).max(180.0);
                        let h = (app.window_size.1 - p.y - status_h).clamp(170.0, max_h);
                        app.settings.bottom_panel_height = h;
                    }
                    _ => {}
                }
            }
            if app.modal_dragging {
                let max_x = (app.window_size.0 / 2.0 - 160.0).max(0.0);
                let max_y = (app.window_size.1 / 2.0 - 110.0).max(0.0);
                app.modal_offset = (
                    (app.modal_drag_start_offset.0 + (p.x - app.modal_drag_start_mouse.0))
                        .clamp(-max_x, max_x),
                    (app.modal_drag_start_offset.1 + (p.y - app.modal_drag_start_mouse.1))
                        .clamp(-max_y, max_y),
                );
            }
            // The full-window mouse_area reports every pixel; storing
            // each one forces a full view rebuild per mouse-move event
            // (a major jank source while dragging over the list).
            // The position is only used to place the context menu, so
            // quantise to a 4px grid.
            let q = (p.x.round(), p.y.round());
            if (q.0 - app.mouse_pos.0).abs() >= 4.0 || (q.1 - app.mouse_pos.1).abs() >= 4.0 {
                app.mouse_pos = q;
            }
        }
        Message::Shortcut(sc) => return app.on_shortcut(sc),
        Message::DroppedPath(p) => return app.on_dropped_path(p),
        Message::OpenAddModal(tab) => app.open_add_modal(tab),
        Message::OpenSettings => app.open_settings(SettingsPage::General),
        Message::OpenSettingsPage(page) => app.open_settings(page),
        Message::OpenScheduler => app.open_settings(SettingsPage::Scheduler),
        Message::OpenSpeedLimit => {
            app.settings_form.global_down =
                util::format_rate_input(app.settings.global_speed_limit);
            app.settings_form.global_up = util::format_rate_input(app.settings.global_upload_limit);
            app.modal = Some(Modal::SpeedLimit);
            app.modal_opened_at = Instant::now();
        }
        Message::ApplySpeedLimit => {
            let parse = |text: &str| -> Result<u64, String> {
                let t = text.trim();
                if t.is_empty() {
                    return Ok(0);
                }
                util::parse_rate(t)
                    .map(|v| v.max(0.0) as u64)
                    .ok_or_else(|| format!("Invalid speed limit: “{t}”"))
            };
            match (
                parse(&app.settings_form.global_down),
                parse(&app.settings_form.global_up),
            ) {
                (Ok(down), Ok(up)) => {
                    app.settings.global_speed_limit = down;
                    app.settings.global_upload_limit = up;
                    app.settings_form.global_down = util::format_rate_input(down);
                    app.settings_form.global_up = util::format_rate_input(up);
                    app.apply_effective_limits();
                    crate::settings::save_settings(&app.settings);
                    app.modal = None;
                    let down_s = if down > 0 {
                        format!("↓ {}", util::format_speed(down as f64))
                    } else {
                        "↓ unlimited".to_string()
                    };
                    let up_s = if up > 0 {
                        format!("↑ {}", util::format_speed(up as f64))
                    } else {
                        "↑ unlimited".to_string()
                    };
                    app.toast("Speed limit applied", format!("{down_s} · {up_s}"), None);
                }
                (Err(e), _) | (_, Err(e)) => {
                    app.toast_kind(ToastKind::Error, "Speed limit not applied", e, None);
                }
            }
        }
        Message::OpenAbout => {
            app.modal = Some(Modal::About);
            app.modal_opened_at = Instant::now();
        }
        Message::PauseSelected => {
            let ids: Vec<String> = app.selected.iter().cloned().collect();
            for id in ids {
                app.pause_item(&id);
            }
        }
        Message::ResumeSelected => {
            let ids: Vec<String> = app.selected.iter().cloned().collect();
            for id in ids {
                app.resume_item(&id);
            }
        }
        Message::DeleteSelectedClicked => app.delete_selected_flow(),
        Message::SearchChanged(s) => {
            app.search = s;
        }
        Message::SearchSubmit => {}
        Message::ListScrolled(y) => {
            if (y - app.list_scroll).abs() > 0.5 {
                app.list_scroll = y;
            }
        }
        Message::NavSelected(nav) => {
            app.filter = nav;
        }
        Message::CategoryClicked(name) => {
            if app.category_filter.as_deref() == Some(name.as_str()) {
                app.category_filter = None;
            } else {
                app.category_filter = Some(name);
            }
        }
        Message::TagClicked(name) => {
            if app.tag_filter.as_deref() == Some(name.as_str()) {
                app.tag_filter = None;
            } else {
                app.tag_filter = Some(name);
            }
        }
        Message::SortClicked(field) => {
            if app.sort_field == field {
                app.sort_asc = !app.sort_asc;
            } else {
                app.sort_field = field;
                app.sort_asc = field != SortField::Added;
            }
        }
        Message::RowClicked(id) => return app.on_row_clicked(id),
        Message::RowRightClicked(id) => {
            if !app.selected.contains(&id) {
                app.selected = HashSet::from([id.clone()]);
                app.anchor = Some(id.clone());
            }
            app.focused = Some(id.clone());
            app.context_menu = Some(ContextMenuState {
                x: app.mouse_pos.0,
                y: app.mouse_pos.1,
                item: Some(id),
            });
        }
        Message::RowHover(id) => {
            app.hover_id = id.clone();
            if let Some(id) = &id {
                app.hover_anim.entry(id.clone()).or_insert(0.0);
            }
        }
        Message::BackgroundRightClicked => {
            // Empty-area menu (Add / Pause all / Resume all / …).
            // This branch existed but was unreachable: only rows
            // ever opened the context menu.
            app.context_menu = Some(ContextMenuState {
                x: app.mouse_pos.0,
                y: app.mouse_pos.1,
                item: None,
            });
        }
        Message::BackgroundClicked => {
            app.selected.clear();
            app.focused = None;
            app.context_menu = None;
        }
        Message::CloseContextMenu => {
            app.context_menu = None;
        }
        Message::ContextAction(action) => {
            let target = app.context_menu.as_ref().and_then(|m| m.item.clone());
            app.context_menu = None;
            return app.on_context_action(target, action);
        }
        Message::ItemAction(id, action) => {
            return app.on_context_action(Some(id), action);
        }
        Message::CloseModal => {
            if matches!(app.modal, Some(Modal::Settings)) {
                app.restore_theme_setters();
            }
            app.modal = None;
            app.rename = None;
            app.confirm_delete = None;
            app.modal_dragging = false;
        }
        Message::BackdropClicked => {
            // Clicking the dimmed area around a dialog must not
            // dismiss data-entry dialogs (Settings/Add) — users lost
            // edits that way. Simple confirmations still close.
            match app.modal {
                Some(Modal::Settings) | Some(Modal::Add) | None => {}
                Some(_) => {
                    app.modal = None;
                    app.rename = None;
                    app.confirm_delete = None;
                    app.modal_dragging = false;
                }
            }
        }
        Message::ModalDragPress => {
            app.modal_dragging = true;
            app.modal_drag_start_mouse = app.mouse_pos;
            app.modal_drag_start_offset = app.modal_offset;
        }
        Message::MouseReleased => {
            app.modal_dragging = false;
            if app.resize_target.take().is_some() {
                crate::settings::save_settings(&app.settings);
            }
        }
        Message::SidebarResizePress(target) => {
            app.resize_target = Some(target);
            app.modal_dragging = false;
        }
        Message::OpenTextMenu(target) => {
            app.text_menu = Some(TextMenuState {
                target,
                x: app.mouse_pos.0,
                y: app.mouse_pos.1,
            });
            app.context_menu = None;
        }
        Message::CloseTextMenu => {
            app.text_menu = None;
        }
        Message::TextMenuAction(action) => app.on_text_menu_action(action),
        Message::BottomTabSelected(tab) => {
            app.settings.bottom_tab = tab;
            crate::settings::save_settings(&app.settings);
        }
        Message::HideBottomPanel => {
            app.settings.show_bottom_panel = false;
            crate::settings::save_settings(&app.settings);
        }
        Message::ClearLogClicked(id) => {
            if let Some(it) = app.item_mut(&id) {
                it.log.clear();
            }
            app.dirty = true;
        }
        Message::ToastClicked(id) => return app.on_toast_clicked(id),
        Message::ToastDismissed(id) => {
            app.toasts.retain(|t| t.id != id);
        }
        Message::TorrentFileToggleBottom(id, idx, v) => {
            app.on_torrent_file_toggle_bottom(id, idx, v)
        }
        // ----- Add dialog -----
        Message::AddTabSelected(tab) => {
            app.add_state.tab = tab;
        }
        Message::AddUrlEdited(a) => {
            app.add_state.url_editor.perform(a);
        }
        Message::AddMirrorsEdited(a) => {
            app.add_state.mirrors_editor.perform(a);
        }
        Message::BatchEdited(a) => {
            app.add_state.batch_editor.perform(a);
        }
        Message::AddFilenameChanged(s) => app.add_state.filename = s,
        Message::AddFolderChanged(s) => app.add_state.folder = s,
        Message::AddTagsChanged(s) => app.add_state.tags = s,
        Message::AddCommentChanged(s) => app.add_state.comment = s,
        Message::AddCategorySelected(s) => app.add_state.category = s,
        Message::AddPrioritySelected(p) => app.add_state.priority = p,
        Message::AddAutoStartToggled(b) => app.add_state.auto_start = b,
        Message::AddAdvancedToggled => app.add_state.advanced_open = !app.add_state.advanced_open,
        Message::AddConnectionsChanged(s) => app.add_state.connections = s,
        Message::AddSpeedLimitChanged(s) => app.add_state.speed_limit = s,
        Message::AddUsernameChanged(s) => app.add_state.username = s,
        Message::AddPasswordChanged(s) => app.add_state.password = s,
        Message::AddUserAgentChanged(s) => app.add_state.user_agent = s,
        Message::AddRefererChanged(s) => app.add_state.referer = s,
        Message::AddCookiesChanged(s) => app.add_state.cookies = s,
        Message::AddHeadersChanged(s) => app.add_state.headers = s,
        Message::AddChecksumAlgoChanged(s) => app.add_state.checksum_algo = s,
        Message::AddChecksumValueChanged(s) => app.add_state.checksum_value = s,
        Message::AddBrowseFolder => {
            if let Some(p) = rfd::FileDialog::new()
                .set_title("Destination folder")
                .pick_folder()
            {
                app.add_state.folder = p.to_string_lossy().into_owned();
            }
        }
        Message::AddBrowseInPane => {
            let folder = PathBuf::from(&app.add_state.folder);
            let _ = std::fs::create_dir_all(&folder);
            if !platform::open_in_pane(&folder, &app.settings.pane_exe) {
                platform::open_path(&folder);
                app.toast_kind(ToastKind::Warn, "Pane not found", "Opened the folder in Explorer instead. Set the Pane path in Settings ▸ Capture & Browser.", None);
            }
        }
        Message::AddPasteClicked => {
            if let Some(text) = app.clipboard_get() {
                let t = text.trim().to_string();
                if t.is_empty() {
                    app.toast(
                        "Clipboard is empty",
                        "Copy a link first, then press Paste.",
                        None,
                    );
                } else {
                    app.add_state.tab = AddTab::Url;
                    app.add_state.url_editor = text_editor::Content::with_text(&t);
                }
            } else {
                app.toast(
                    "Clipboard is empty",
                    "Copy a link first, then press Paste.",
                    None,
                );
            }
        }
        Message::AddProbeClicked => return app.on_probe_clicked(),
        Message::ProbeDone(res) => {
            app.add_state.probing = false;
            match res {
                Ok(info) => {
                    let size_s = if info.total_size > 0 {
                        util::format_bytes(info.total_size)
                    } else {
                        "unknown size".to_string()
                    };
                    let file_s = info.filename.clone().unwrap_or_default();
                    app.add_state.probe_summary = format!(
                        "{size_s} · range {} · {}{}",
                        if info.supports_range {
                            "supported"
                        } else {
                            "single-stream"
                        },
                        if info.filename.is_some() {
                            "filename: "
                        } else {
                            ""
                        },
                        file_s
                    );
                    if app.add_state.filename.is_empty() {
                        if let Some(f) = info.filename {
                            app.add_state.filename = f;
                        }
                    }
                }
                Err(e) => {
                    app.add_state.probe_summary = format!("Probe failed: {e}");
                }
            }
        }
        Message::AddDownloadClicked => app.on_add_download_clicked(),
        Message::BatchDownloadClicked => app.on_batch_download_clicked(),
        Message::BatchLoadFileClicked => {
            if let Some(p) = rfd::FileDialog::new()
                .set_title("URL list file")
                .add_filter("Text/Lists", &["txt", "m3u", "m3u8", "url"])
                .pick_file()
            {
                match std::fs::read_to_string(&p) {
                    Ok(text) => {
                        app.add_state.batch_editor = text_editor::Content::with_text(&text);
                        app.toast(
                            "Loaded",
                            format!(
                                "{} URLs queued in the batch editor",
                                crate::engine::parse::parse_url_list(&text).len()
                            ),
                            None,
                        );
                    }
                    Err(e) => app.toast("Could not read file", e.to_string(), None),
                }
            }
        }
        // ----- Torrent tab -----
        Message::AddTorrentPathChanged(s) => {
            app.add_state.torrent_path = s;
            app.add_state.torrent_meta = None;
            app.add_state.torrent_files.clear();
            app.add_state.torrent_name.clear();
            app.add_state.torrent_error.clear();
        }
        Message::AddMagnetChanged(s) => {
            app.add_state.magnet = s;
            app.add_state.torrent_meta = None;
            app.add_state.torrent_files.clear();
            app.add_state.torrent_name.clear();
            app.add_state.torrent_error.clear();
        }
        Message::TorrentBrowseClicked => {
            if let Some(p) = rfd::FileDialog::new()
                .set_title("Torrent file")
                .add_filter("Torrent files", &["torrent"])
                .pick_file()
            {
                app.add_state.torrent_path = p.to_string_lossy().into_owned();
                app.add_state.torrent_meta = None;
                return app.on_torrent_parse_clicked();
            }
        }
        Message::TorrentParseClicked => return app.on_torrent_parse_clicked(),
        Message::TorrentMetaLoaded(res) => {
            app.add_state.torrent_busy = false;
            match res {
                Ok(out) => {
                    let meta = out.meta.clone();
                    app.add_state.torrent_name =
                        format!("{} · {}", meta.name, util::format_bytes(meta.total));
                    app.add_state.torrent_hash = out.hash.clone();
                    app.add_state.torrent_info_bytes = out.info_bytes;
                    app.add_state.torrent_files = meta
                        .files
                        .iter()
                        .enumerate()
                        .map(|(i, f)| TorrentFileRow {
                            idx: i,
                            path: f.rel_path.to_string_lossy().into_owned(),
                            size: f.length,
                            selected: true,
                        })
                        .collect();
                    app.add_state.torrent_meta = Some(meta);
                    app.add_state.torrent_error.clear();
                }
                Err(e) => {
                    app.add_state.torrent_error = e;
                    app.add_state.torrent_meta = None;
                    app.add_state.torrent_files.clear();
                }
            }
        }
        Message::TorrentFileToggled(idx, v) => {
            if let Some(row) = app
                .add_state
                .torrent_files
                .iter_mut()
                .find(|r| r.idx == idx)
            {
                row.selected = v;
            }
        }
        Message::TorrentDownloadClicked => app.on_torrent_download_clicked(),
        // ----- Site tab -----
        Message::SiteUrlChanged(s) => app.add_state.site_url = s,
        Message::SiteFilterChanged(s) => app.add_state.site_filter = s,
        Message::SiteProbeClicked => return app.on_site_probe_clicked(),
        Message::SiteLoaded(res) => {
            app.add_state.site_loading = false;
            match res {
                Ok(links) => {
                    app.add_state.site_error.clear();
                    app.add_state.site_links = links
                        .into_iter()
                        .map(|u| {
                            let ext = util::ext_of(&u);
                            let selected = matches!(
                                ext.as_str(),
                                "zip"
                                    | "rar"
                                    | "7z"
                                    | "tar"
                                    | "gz"
                                    | "bz2"
                                    | "xz"
                                    | "iso"
                                    | "mp4"
                                    | "mkv"
                                    | "mov"
                                    | "avi"
                                    | "wmv"
                                    | "webm"
                                    | "mp3"
                                    | "flac"
                                    | "wav"
                                    | "ogg"
                                    | "pdf"
                                    | "exe"
                                    | "msi"
                                    | "jpg"
                                    | "jpeg"
                                    | "png"
                                    | "gif"
                                    | "webp"
                                    | "dmg"
                                    | "apk"
                                    | "torrent"
                            );
                            SiteLink { url: u, selected }
                        })
                        .collect();
                }
                Err(e) => {
                    app.add_state.site_error = e;
                    app.add_state.site_links.clear();
                }
            }
        }
        Message::SiteLinkToggled(idx, v) => {
            if let Some(l) = app.add_state.site_links.get_mut(idx) {
                l.selected = v;
            }
        }
        Message::SiteSelectAllShown => {
            let f = app.add_state.site_filter.trim().to_ascii_lowercase();
            for l in app.add_state.site_links.iter_mut() {
                if f.is_empty() || l.url.to_ascii_lowercase().contains(&f) {
                    l.selected = true;
                }
            }
        }
        Message::SiteClearSelection => {
            for l in app.add_state.site_links.iter_mut() {
                l.selected = false;
            }
        }
        Message::SiteDownloadClicked => app.on_site_download_clicked(),
        // ----- Import tab -----
        Message::ImportPathChanged(s) => app.add_state.import_path = s,
        Message::ImportBrowseClicked => app.on_import_browse_clicked(),
        Message::ImportEntryToggled(idx, v) => {
            if let Some(e) = app.add_state.import_entries.get_mut(idx) {
                e.selected = v;
            }
        }
        Message::ImportDownloadClicked => app.on_import_download_clicked(),
        // ----- Settings -----
        Message::SettingsPageSelected(page) => {
            app.settings_form.page = page;
            app.page_changed_at = Instant::now();
        }
        Message::FormText(field, v) => app.on_form_text(field, v),
        Message::FormToggle(field, v) => app.on_form_toggle(field, v),
        Message::FormSelect(field, v) => match field {
            "delete_action" => app.settings_form.delete_action = v.parse().unwrap_or(0),
            "zoom_preset" => {
                if let Ok(p) = v.parse::<f32>() {
                    crate::theme::set_zoom(p / 100.0);
                }
                app.settings_form.zoom = v;
            }
            "theme_preset" => app.settings_form.theme_preset = v,
            "font_family" => {
                app.settings_form.font_family = v;
                crate::theme::set_font_family(&app.settings_form.font_family.clone());
            }
            "font_scale" => {
                app.settings_form.font_scale = v.parse().unwrap_or(1.0);
                crate::theme::set_font_scale(app.settings_form.font_scale);
            }
            "custom_accent" => app.settings_form.custom_accent = v,
            "custom_bg" => app.settings_form.custom_bg = v,
            "sidebar_mode" => app.settings_form.sidebar_mode = v.parse().unwrap_or(2),
            _ => {}
        },

        Message::FormCloseBehaviorSelected(b) => app.settings_form.close_behavior = b,
        Message::RuleSelectClicked(idx) => app.settings_form.load_rule_draft(idx),
        Message::RuleSaveClicked => {
            let draft = app.settings_form.draft_rule();
            if draft.site.trim().is_empty()
                && draft.extensions.trim().is_empty()
                && draft.folder.trim().is_empty()
                && draft.min_size_mb == 0.0
            {
                app.toast_kind(
                    ToastKind::Warn,
                    "Empty capture rule",
                    "Enter at least a website pattern or a destination folder first.",
                    None,
                );
            } else if let Some(idx) = app.settings_form.rule_selected {
                if idx < app.settings_form.capture_rules.len() {
                    app.settings_form.capture_rules[idx] = draft;
                }
                app.toast("Capture rule saved", "", None);
            } else {
                app.settings_form.capture_rules.push(draft);
                let last = app.settings_form.capture_rules.len() - 1;
                app.settings_form.load_rule_draft(last);
                app.toast(
                    "Capture rule added",
                    "Press Save settings to persist it.",
                    None,
                );
            }
        }
        Message::RuleRemoveClicked => {
            if let Some(idx) = app.settings_form.rule_selected {
                if idx < app.settings_form.capture_rules.len() {
                    app.settings_form.capture_rules.remove(idx);
                }
                app.settings_form.clear_rule_draft();
                app.toast(
                    "Capture rule removed",
                    "Press Save settings to persist.",
                    None,
                );
            }
        }
        Message::RuleClearClicked => app.settings_form.clear_rule_draft(),
        Message::RuleBrowseFolderClicked => {
            if let Some(p) = rfd::FileDialog::new()
                .set_title("Capture-rule destination folder")
                .pick_folder()
            {
                app.settings_form.rule_folder = p.to_string_lossy().into_owned();
            }
        }
        Message::ToggleSidebar => {
            // Cycle Full → Compact → Hidden → Full.
            let next = match app.settings.sidebar_mode.min(2) {
                2 => 1,
                1 => 0,
                _ => 2,
            };
            app.settings.sidebar_mode = next;
            app.settings.show_sidebar = next != 0;
            app.settings_form.sidebar_mode = next;
            app.settings_form.show_sidebar = next != 0;
            crate::settings::save_settings(&app.settings);
        }
        Message::UpdateCheckDone(version) => {
            if let Some(v) = version {
                app.toast(
                    "Update available",
                    format!(
                        "Diffract {v} is available (you have {}).",
                        env!("CARGO_PKG_VERSION")
                    ),
                    None,
                );
            }
        }
        Message::FormFileManagerSelected(choice) => app.settings_form.file_manager = choice,
        Message::FormColumnToggled(col, on) => {
            let list = &mut app.settings_form.visible_columns;
            if on {
                if !list.contains(&col) {
                    list.push(col);
                }
            } else {
                list.retain(|c| c != &col);
            }
        }
        Message::SettingsBrowseFolder => {
            if let Some(p) = rfd::FileDialog::new()
                .set_title("Default download folder")
                .pick_folder()
            {
                app.settings_form.folder = p.to_string_lossy().into_owned();
            }
        }
        Message::SettingsSaveClicked => app.on_settings_save_clicked(),
        Message::ResetSettingsClicked => {
            app.settings = Settings::default();
            app.settings_form = SettingsForm::from_settings(&app.settings);
            app.page_changed_at = Instant::now();
            let old = Settings::default();
            app.apply_settings_effects(&old);
            crate::settings::save_settings(&app.settings);
            app.toast("Settings reset", "Defaults restored and saved.", None);
        }
        Message::RegisterAssocsClicked => match platform::register_associations() {
            Ok(()) => app.toast(
                "Associations registered",
                "magnet:, .torrent and folder verbs now route to Diffract.",
                None,
            ),
            Err(e) => app.toast_kind(ToastKind::Error, "Registration failed", e, None),
        },
        Message::UnregisterAssocsClicked => {
            platform::unregister_associations();
            app.toast(
                "Associations removed",
                "Diffract shell registrations were cleared.",
                None,
            );
        }
        Message::BridgePingClicked => {
            let port = app
                .settings_form
                .bridge_port
                .trim()
                .parse::<u16>()
                .unwrap_or(app.settings.bridge_port);
            return Task::perform(bridge_ping_async(port), Message::BridgePingDone);
        }
        Message::BridgePingDone(ok) => {
            if ok {
                app.toast(
                    "Bridge reachable",
                    "The localhost bridge answered /ping.",
                    None,
                );
            } else {
                app.toast_kind(
                    ToastKind::Warn,
                    "Bridge not reachable",
                    "No Diffract bridge on that port (it may need a restart after a port change).",
                    None,
                );
            }
        }
        Message::OpenDataFolderClicked => {
            let dir = util::data_dir();
            let mode = platform::open_download_location(
                app.settings.file_manager,
                &app.settings.pane_exe,
                &dir,
                None,
            );
            if mode == "none" {
                app.toast_kind(
                    ToastKind::Error,
                    "Could not open folder",
                    dir.to_string_lossy().into_owned(),
                    None,
                );
            }
        }
        Message::ExportSettingsClicked => {
            if let Some(p) = rfd::FileDialog::new()
                .set_title("Export settings")
                .set_file_name("diffract-settings.json")
                .save_file()
            {
                let mut s = app.settings.clone();
                app.settings_form.apply(&mut s);
                match serde_json::to_string_pretty(&s)
                    .map_err(|e| e.to_string())
                    .and_then(|t| std::fs::write(&p, t).map_err(|e| e.to_string()))
                {
                    Ok(()) => {
                        app.toast("Settings exported", p.to_string_lossy().into_owned(), None)
                    }
                    Err(e) => app.toast_kind(ToastKind::Error, "Export failed", e, None),
                }
            }
        }
        Message::ImportSettingsClicked => {
            if let Some(p) = rfd::FileDialog::new()
                .set_title("Import settings")
                .add_filter("JSON", &["json"])
                .pick_file()
            {
                match std::fs::read_to_string(&p)
                    .map_err(|e| e.to_string())
                    .and_then(|t| serde_json::from_str::<Settings>(&t).map_err(|e| e.to_string()))
                {
                    Ok(s) => {
                        let old = app.settings.clone();
                        app.settings = s;
                        app.settings_form = SettingsForm::from_settings(&app.settings);
                        app.apply_settings_effects(&old);
                        crate::settings::save_settings(&app.settings);
                        app.toast(
                            "Settings imported",
                            "Review and Save to apply everywhere.",
                            None,
                        );
                    }
                    Err(e) => app.toast_kind(ToastKind::Error, "Import failed", e, None),
                }
            }
        }
        Message::SchedBrushSelected(mode) => {
            app.settings_form.sched_brush = mode;
        }
        Message::SchedCellClicked(day, hour) => {
            let brush = app.settings_form.sched_brush;
            app.settings_form.scheduler.set(day, hour, brush);
        }
        Message::SchedDayClicked(day) => {
            let brush = app.settings_form.sched_brush;
            for h in 0..24 {
                app.settings_form.scheduler.set(day, h, brush);
            }
        }
        Message::CatFieldChanged(idx, field, v) => {
            app.settings_form.cat_selected = Some(idx);
            if let Some(cat) = app.settings_form.categories.get_mut(idx) {
                match field {
                    0 => cat.name = v,
                    1 => cat.folder = v,
                    _ => cat.extensions = v,
                }
            }
        }
        Message::CatColorClicked(idx) => {
            app.settings_form.cat_selected = Some(idx);
            const PALETTE: [&str; 10] = [
                "#38BDF8", "#34D399", "#F472B6", "#FBBF24", "#A78BFA", "#FB923C", "#F87171",
                "#2DD4BF", "#60A5FA", "#E879F9",
            ];
            if let Some(cat) = app.settings_form.categories.get_mut(idx) {
                let cur = PALETTE
                    .iter()
                    .position(|c| c.eq_ignore_ascii_case(&cat.color))
                    .unwrap_or(0);
                cat.color = PALETTE[(cur + 1) % PALETTE.len()].to_string();
            }
        }
        Message::CatAddClicked => {
            app.settings_form.categories.push(crate::model::Category {
                name: "New category".to_string(),
                color: "#38BDF8".to_string(),
                folder: String::new(),
                extensions: String::new(),
            });
            app.settings_form.cat_selected = Some(app.settings_form.categories.len() - 1);
        }
        Message::CatDeleteClicked(idx) => {
            if idx < app.settings_form.categories.len() {
                app.settings_form.categories.remove(idx);
            }
            app.settings_form.cat_selected = None;
        }
        // ----- Rename / delete confirm -----
        Message::RenameChanged(s) => {
            if let Some((_, t)) = &mut app.rename {
                *t = s;
            }
        }
        Message::RenameConfirmClicked => app.on_rename_confirm(),
        Message::DeleteConfirmListOnly => {
            if let Some(ids) = app.confirm_delete.take() {
                app.delete_items(ids, false);
            }
            app.modal = None;
        }
        Message::DeleteConfirmWithFiles => {
            if let Some(ids) = app.confirm_delete.take() {
                app.delete_items(ids, true);
            }
            app.modal = None;
        }
        Message::ChecksumVerified(id, res) => match res {
            Ok(()) => {
                if let Some(it) = app.item_mut(&id) {
                    it.push_log("Checksum verified OK".to_string());
                }
                app.toast(
                    "Checksum OK",
                    "The file matches its expected checksum.",
                    None,
                );
            }
            Err(e) => {
                if let Some(it) = app.item_mut(&id) {
                    it.push_log(format!("Checksum verification failed: {e}"));
                }
                app.toast_kind(ToastKind::Error, "Checksum mismatch", e, None);
            }
        },
    }
    Task::none()
}

// ------------------------------------------------------------------ tick

impl App {
    fn on_tick(&mut self, now: Instant) -> Task<Message> {
        let dt = now
            .duration_since(self.last_tick)
            .as_secs_f32()
            .clamp(0.001, 1.0);
        self.last_tick = now;
        let mut tasks: Vec<Task<Message>> = Vec::new();
        let anim = self.animations_on();

        // Keep the native Windows title bar in sync with the active
        // theme (including the live Settings preview). Retried until
        // the OS window exists at startup.
        {
            let (dark, cap, fg, bd) = self.chrome_spec();
            let pack = |(r, g, b): (u8, u8, u8)| ((r as u32) << 16) | ((g as u32) << 8) | b as u32;
            let key = (dark, pack(cap), pack(fg), pack(bd));
            if self.chrome_applied != Some(key) && platform::apply_window_chrome(dark, cap, fg, bd)
            {
                self.chrome_applied = Some(key);
            }
        }

        // --- engine events ---
        while let Ok(ev) = self.events_rx.try_recv() {
            self.apply_engine_event(ev);
        }
        // --- bridge events ---
        while let Ok(ev) = self.bridge_rx.try_recv() {
            match ev {
                BridgeEvent::Add(mut req) => {
                    if req.filename.is_empty() {
                        req.filename = crate::util::guess_filename(if req.url.is_empty() {
                            &req.magnet
                        } else {
                            &req.url
                        });
                    }
                    // Route (never filter) explicit adds through a
                    // matching capture rule; /capture filtering already
                    // happened in the bridge before it answered.
                    if self.settings.capture_enabled {
                        let rule = crate::settings::matching_capture_rule(
                            &self.settings,
                            &req.url,
                            &req.filename,
                            req.size,
                        )
                        .cloned();
                        if let Some(rule) = rule {
                            rule.apply_to(&mut req);
                        }
                    }
                    // De-duplicate automatic browser captures: the
                    // extension/bridge can legitimately retry, but one
                    // URL+file must not spawn twin downloads.
                    let duplicate = req.source == "browser"
                        && self.items.iter().any(|i| {
                            i.url == req.url
                                && i.filename == req.filename
                                && !i.status.is_done()
                                && i.status != DlStatus::Failed
                        });
                    if !duplicate {
                        let item = crate::add::item_from_add_request(&req, &self.settings);
                        let auto = req.auto_start;
                        self.add_item(item, auto);
                    }
                }
                BridgeEvent::Command { action, id } => {
                    self.on_bridge_command(&action, &id);
                }
                BridgeEvent::Raise => {
                    self.pending_window_action = Some(WinAction::Show);
                    tasks.push(window::oldest().map(Message::WindowGot));
                }
            }
        }
        // --- tray commands ---
        let tray_cmds: Vec<TrayCmd> = self
            .tray_rx
            .as_ref()
            .map(|rx| rx.try_iter().collect())
            .unwrap_or_default();
        {
            for cmd in tray_cmds {
                match cmd {
                    TrayCmd::ToggleWindow => {
                        self.pending_window_action = Some(if self.window_hidden {
                            WinAction::Show
                        } else {
                            WinAction::Hide
                        });
                        tasks.push(window::oldest().map(Message::WindowGot));
                    }
                    TrayCmd::PauseAll => self.pause_all(),
                    TrayCmd::ResumeAll => self.resume_all(),
                    TrayCmd::Exit => {
                        self.quitting = true;
                        self.pending_window_action = Some(WinAction::Close);
                        crate::settings::save_downloads(&self.items);
                        crate::settings::save_settings(&self.settings);
                        tasks.push(window::oldest().map(Message::WindowGot));
                    }
                }
            }
        }
        // --- converter results ---
        while let Ok((id, line)) = self.convert_rx.try_recv() {
            if let Some(it) = self.item_mut(&id) {
                it.push_log(line.clone());
            }
            self.toast("Conversion finished", line, None);
        }
        // --- torrent metadata cache for visible torrent items ---
        self.ensure_torrent_cache();

        // --- speed smoothing + history ---
        let mut inst_down_sum = 0.0f64;
        let mut inst_up_sum = 0.0f64;
        for item in self.items.iter_mut() {
            // get_mut first: entry() would clone the id String on
            // every tick for every item even when present.
            if !self.samples.contains_key(&item.id) {
                self.samples
                    .insert(item.id.clone(), (item.downloaded, item.uploaded, now));
            }
            let entry = self.samples.get_mut(&item.id).unwrap();
            // Instantaneous speed is measured over a fixed 250ms
            // window, NOT per tick: byte counters only change when
            // the engine reports (every 250ms), so a 16ms sampling
            // window produced huge spikes alternating with zeros —
            // the main source of jagged speed readouts and graph.
            let elapsed = now.duration_since(entry.2).as_secs_f64();
            if elapsed >= 0.25 {
                let inst_down = item.downloaded.saturating_sub(entry.0) as f64 / elapsed;
                let inst_up = item.uploaded.saturating_sub(entry.1) as f64 / elapsed;
                if item.status.is_active() {
                    item.speed_bps =
                        approach(item.speed_bps as f32, inst_down as f32, elapsed as f32, 2.0)
                            as f64;
                    item.upload_bps =
                        approach(item.upload_bps as f32, inst_up as f32, elapsed as f32, 2.0)
                            as f64;
                    inst_down_sum += inst_down;
                    inst_up_sum += inst_up;
                }
                entry.0 = item.downloaded;
                entry.1 = item.uploaded;
                entry.2 = now;
            } else if item.status.is_active() {
                inst_down_sum += item.speed_bps;
                inst_up_sum += item.upload_bps;
            }
            if !item.status.is_active() {
                item.speed_bps = approach(item.speed_bps as f32, 0.0, dt, 7.0) as f64;
                item.upload_bps = approach(item.upload_bps as f32, 0.0, dt, 7.0) as f64;
            }
            let target_disp = item.speed_bps;
            item.display_speed = if anim {
                approach(item.display_speed as f32, target_disp as f32, dt, 9.0) as f64
            } else {
                item.speed_bps
            };
            let prog = item.progress();
            item.display_progress = if anim {
                approach(item.display_progress as f32, prog as f32, dt, 11.0) as f64
            } else {
                prog
            };
            if (item.display_progress - prog).abs() < 0.0005 {
                item.display_progress = prog;
            }
        }
        let raw_down: f64 = self.items.iter().map(|i| i.speed_bps).sum();
        let raw_up: f64 = self.items.iter().map(|i| i.upload_bps).sum();
        self.total_down_display = if anim {
            approach(self.total_down_display as f32, raw_down as f32, dt, 6.0) as f64
        } else {
            raw_down
        };
        self.total_up_display = if anim {
            approach(self.total_up_display as f32, raw_up as f32, dt, 6.0) as f64
        } else {
            raw_up
        };
        if now.duration_since(self.last_hist_sample) >= Duration::from_millis(250) {
            self.last_hist_sample = now;
            // Push instantaneous sums (not smoothed) for a lively graph.
            self.speed_down_hist.push(inst_down_sum.max(raw_down * 0.5));
            self.speed_up_hist
                .push(inst_up_sum.max(self.speed_up_hist.last().copied().unwrap_or(0.0) * 0.0));
            if self.speed_down_hist.len() > 240 {
                self.speed_down_hist.remove(0);
            }
            if self.speed_up_hist.len() > 240 {
                self.speed_up_hist.remove(0);
            }
        }
        // hover animation approach
        let hovered = self.hover_id.clone();
        let keys: Vec<String> = self.hover_anim.keys().cloned().collect();
        for k in keys {
            let target = if Some(&k) == hovered.as_ref() {
                1.0
            } else {
                0.0
            };
            let cur = self.hover_anim.get(&k).copied().unwrap_or(0.0);
            let next = if anim {
                approach(cur, target, dt, 16.0)
            } else {
                target
            };
            if next < 0.01 && target == 0.0 {
                self.hover_anim.remove(&k);
            } else {
                self.hover_anim.insert(k, next);
            }
        }
        // Prune per-item caches for removed items. Borrowed ids
        // (no String clones of every id on every tick).
        let live: HashSet<&str> = self.items.iter().map(|i| i.id.as_str()).collect();
        self.samples.retain(|id, _| live.contains(id.as_str()));
        self.hover_anim.retain(|id, _| live.contains(id.as_str()));
        self.born.retain(|id, _| live.contains(id.as_str()));
        self.torrent_meta_miss
            .retain(|id| live.contains(id.as_str()));
        // toast expiry (6.5s matches Toast::entrance fade-out)
        self.toasts
            .retain(|t| now.duration_since(t.born) < Duration::from_millis(6500));

        // --- periodic: scheduler (1s) ---
        if now.duration_since(self.last_scheduler_check) >= Duration::from_secs(1) {
            self.last_scheduler_check = now;
            self.scheduler_tick();
        }
        // --- periodic: clipboard (900ms) ---
        if self.settings.monitor_clipboard
            && now.duration_since(self.last_clipboard_check) >= Duration::from_millis(900)
        {
            self.last_clipboard_check = now;
            if let Some(text) = self.clipboard_get() {
                let text = text.trim().to_string();
                let looks = !text.is_empty()
                    && !text.contains(char::is_whitespace)
                    && (text.starts_with("http://")
                        || text.starts_with("https://")
                        || text.starts_with("ftp://")
                        || text.to_ascii_lowercase().starts_with("magnet:?"));
                if looks && text != self.last_clipboard {
                    self.last_clipboard = text.clone();
                    // Capture rules gate clipboard links too: with
                    // rules configured, only matching links are
                    // caught (size unknown here, so the size gate
                    // passes optimistically).
                    let fname = crate::util::guess_filename(&text);
                    let rule = if self.settings.capture_enabled {
                        crate::settings::matching_capture_rule(&self.settings, &text, &fname, 0)
                            .cloned()
                    } else {
                        None
                    };
                    let rules_active =
                        self.settings.capture_enabled && !self.settings.capture_rules.is_empty();
                    if rules_active && rule.is_none() {
                        // Not caught: ignore silently (it stays in the
                        // clipboard for whatever else needs it).
                    } else if self.settings.clipboard_prompt {
                        self.toast(
                            "Link copied",
                            fname,
                            Some(ToastAction::AddFromClipboard(text)),
                        );
                    } else {
                        self.open_add_modal(AddTab::Url);
                        self.add_state.url_editor = text_editor::Content::with_text(&text);
                        if let Some(rule) = &rule {
                            if !rule.folder.trim().is_empty() {
                                self.add_state.folder = rule.folder.trim().to_string();
                            }
                            if !rule.category.trim().is_empty() {
                                self.add_state.category = rule.category.trim().to_string();
                            }
                            if !rule.tags.trim().is_empty() {
                                self.add_state.tags = rule.tags.trim().to_string();
                            }
                        }
                    }
                }
            }
        }
        // --- Add-dialog clipboard auto-fill (700ms) ---
        // When the Add dialog's URL tab is open with an empty input
        // and a fresh link is on the clipboard, fill it in
        // automatically. Never overwrites typed/pasted text, and
        // never re-fills a link it already filled (so clearing the
        // field or submitting it sticks).
        if matches!(self.modal, Some(Modal::Add))
            && self.add_state.tab == AddTab::Url
            && now.duration_since(self.last_autopaste_check) >= Duration::from_millis(700)
        {
            self.last_autopaste_check = now;
            if self.add_state.url_editor.text().trim().is_empty() {
                if let Some(text) = self.clipboard_get() {
                    let t = text.trim().to_string();
                    let looks = !t.is_empty()
                        && !t.contains(char::is_whitespace)
                        && (t.starts_with("http://")
                            || t.starts_with("https://")
                            || t.starts_with("ftp://")
                            || t.to_ascii_lowercase().starts_with("magnet:?"));
                    if looks && t != self.last_auto_pasted {
                        self.last_auto_pasted = t.clone();
                        self.add_state.url_editor = text_editor::Content::with_text(&t);
                    }
                }
            }
        }
        // --- periodic: tray + bridge shared (600ms) ---
        if now.duration_since(self.last_tray_check) >= Duration::from_millis(600) {
            self.last_tray_check = now;
            self.update_tray_and_bridge();
        }
        // --- periodic: Pane status cache (3s) ---
        if now.duration_since(self.last_pane_check) >= Duration::from_secs(3) {
            self.last_pane_check = now;
            self.pane_status = compute_pane_status(&self.settings.pane_exe.clone());
        }
        // --- debounced persistence ---
        // 8s debounce: serializing the whole list every 3s while
        // downloading caused a periodic hitch on the UI thread.
        // Structural changes save immediately where they happen;
        // progress-only saves can lag a few seconds (the .part
        // file + chunk map resume correctly regardless).
        if self.dirty && now.duration_since(self.last_save) >= Duration::from_secs(8) {
            self.last_save = now;
            self.dirty = false;
            crate::settings::save_downloads(&self.items);
        }
        // Window/panel sizes are captured during resize drags; persist
        // them shortly after the drag settles instead of on every px.
        if self.settings_dirty
            && now.duration_since(self.last_settings_save) >= Duration::from_millis(900)
        {
            self.last_settings_save = now;
            self.settings_dirty = false;
            crate::settings::save_settings(&self.settings);
        }

        if tasks.is_empty() {
            Task::none()
        } else {
            Task::batch(tasks)
        }
    }

    fn scheduler_tick(&mut self) {
        if !self.settings.scheduler.enabled {
            if self.sched_pause_active {
                self.resume_scheduler_paused();
            }
            if self.sched_mode != SCHED_NORMAL {
                self.sched_mode = SCHED_NORMAL;
                self.apply_effective_limits();
            }
            return;
        }
        let mode = self.settings.scheduler.current_mode();
        if mode == SCHED_PAUSE && !self.sched_pause_active {
            let mut paused: Vec<String> = Vec::new();
            for item in self.items.iter_mut() {
                if item.status.is_active() {
                    paused.push(item.id.clone());
                    item.status = DlStatus::Paused;
                }
            }
            for id in &paused {
                let _ = self.cmd_tx.try_send(EngineCmd::Pause { id: id.clone() });
            }
            self.sched_paused_ids = paused.into_iter().collect();
            self.sched_pause_active = true;
            self.dirty = true;
            self.toast_kind(
                ToastKind::Warn,
                "Scheduler",
                "Paused all downloads (schedule). They will resume automatically.",
                None,
            );
        } else if mode != SCHED_PAUSE && self.sched_pause_active {
            self.resume_scheduler_paused();
        }
        if mode != self.sched_mode {
            self.sched_mode = mode;
            self.apply_effective_limits();
        }
    }

    fn resume_scheduler_paused(&mut self) {
        self.sched_pause_active = false;
        let ids: Vec<String> = self.sched_paused_ids.drain().collect();
        for id in ids {
            self.resume_item(&id);
        }
    }

    fn update_tray_and_bridge(&mut self) {
        let active_items: Vec<&DownloadItem> =
            self.items.iter().filter(|i| i.status.is_active()).collect();
        let active_n = active_items.len();
        // bridge shared
        {
            let mut shared = self.bridge_shared.lock().unwrap();
            shared.down_bps = self.total_down_display;
            shared.up_bps = self.total_up_display;
            shared.active = active_n;
            shared.capture_enabled = self.settings.capture_enabled;
            shared.capture_rules = self.settings.capture_rules.clone();
            shared.downloads = self
                .items
                .iter()
                .map(|i| crate::bridge::DownloadSummary {
                    id: i.id.clone(),
                    name: i.filename.clone(),
                    status: i.status.label().to_string(),
                    progress: i.progress(),
                    speed_bps: i.display_speed,
                    size: i.total_size,
                    downloaded: i.downloaded,
                })
                .collect();
        }
        // tray
        if let Some(handle) = &self.tray {
            let (mut prog_num, mut prog_den) = (0u64, 0u64);
            for i in &active_items {
                prog_num += i.downloaded;
                prog_den += i.total_size;
            }
            let progress = if prog_den > 0 {
                prog_num as f32 / prog_den as f32
            } else if active_n > 0 {
                0.25
            } else if !self.items.is_empty() && self.items.iter().all(|i| i.status.is_done()) {
                1.0
            } else {
                0.0
            };
            let all_done = !self.items.is_empty() && self.items.iter().all(|i| i.status.is_done());
            let tooltip = if active_n > 0 {
                format!(
                    "Diffract · ↓ {} · {} active",
                    util::format_speed(self.total_down_display),
                    active_n
                )
            } else if all_done {
                "Diffract · all downloads complete".to_string()
            } else {
                "Diffract".to_string()
            };
            handle.update(TrayState {
                tooltip,
                progress: progress.clamp(0.0, 1.0),
                all_done,
                down_bps: self.total_down_display,
                up_bps: self.total_up_display,
            });
        }
    }
}

// ------------------------------------------------------------------ engine events & item ops

impl App {
    fn apply_engine_event(&mut self, ev: EngineEvent) {
        match ev {
            EngineEvent::Progress {
                id,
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
            } => {
                if let Some(it) = self.item_mut(&id) {
                    let changed = it.downloaded != downloaded || it.uploaded != uploaded;
                    it.downloaded = downloaded;
                    it.uploaded = uploaded;
                    if total_size > 0 {
                        it.total_size = total_size;
                    }
                    it.chunks = chunks;
                    it.hls_done = hls_done;
                    it.peers = peers;
                    it.seeds = seeds;
                    if !filename.is_empty() {
                        it.filename = filename;
                    }
                    if !final_url.is_empty() {
                        it.final_url = final_url;
                    }
                    it.supports_range = supports_range;
                    if changed {
                        self.dirty = true;
                    }
                }
            }
            EngineEvent::StatusChanged { id, status, error } => {
                let is_restart_pending = self.pending_restarts.contains(&id);
                if let Some(it) = self.item_mut(&id) {
                    it.status = status;
                    if !error.is_empty() {
                        it.error = error;
                    }
                    if status == DlStatus::Downloading
                        || status == DlStatus::Probing
                        || status == DlStatus::Checking
                    {
                        it.error.clear();
                    }
                }
                self.dirty = true;
                if is_restart_pending && status == DlStatus::Paused {
                    self.pending_restarts.remove(&id);
                    self.restart_item_now(&id);
                }
            }
            EngineEvent::Log { id, line } => {
                if let Some(it) = self.item_mut(&id) {
                    it.push_log(line);
                }
            }
            EngineEvent::Finished { id } => {
                let mut notify_info: Option<(String, PathBuf, String)> = None;
                if let Some(it) = self.item_mut(&id) {
                    it.status = DlStatus::Completed;
                    it.completed_at = Some(util::now_unix());
                    if it.total_size > 0 {
                        it.downloaded = it.total_size;
                    }
                    it.error.clear();
                    notify_info = Some((
                        it.filename.clone(),
                        it.final_path(),
                        it.folder.to_string_lossy().into_owned(),
                    ));
                }
                self.dirty = true;
                if let Some((name, final_path, _folder)) = notify_info {
                    if self.settings.notify_on_complete {
                        platform::notify("Download complete", &name);
                    }
                    if self.settings.sound_on_complete {
                        platform::completion_sound();
                    }
                    self.toast_kind(
                        ToastKind::Success,
                        "Download complete",
                        name.clone(),
                        Some(ToastAction::OpenItem(id.clone())),
                    );
                    self.maybe_convert(&id, &final_path);
                }
            }
            EngineEvent::Failed { id, error } => {
                if let Some(it) = self.item_mut(&id) {
                    it.status = DlStatus::Failed;
                    it.error = error.clone();
                    it.push_log(error);
                }
                self.dirty = true;
            }
        }
    }

    fn maybe_convert(&self, id: &str, final_path: &Path) {
        let ext = util::ext_of(&final_path.to_string_lossy()).to_ascii_lowercase();
        let is_audio = matches!(
            ext.as_str(),
            "mp3" | "flac" | "wav" | "ogg" | "aac" | "m4a" | "opus" | "wma"
        );
        let is_video = matches!(
            ext.as_str(),
            "mp4" | "mkv" | "mov" | "avi" | "wmv" | "webm" | "mpg" | "mpeg" | "flv" | "m4v" | "3gp"
        );
        let mode: Option<&'static str> = if is_audio && self.settings.mp3_convert {
            Some("mp3")
        } else if is_video && self.settings.mp4_convert {
            Some("mp4")
        } else {
            None
        };
        let Some(mode) = mode else { return };
        let Some(ffmpeg) = platform::find_ffmpeg() else {
            return;
        };
        let out_path = final_path.with_extension(mode);
        if out_path.exists() {
            return;
        }
        let tx = self.convert_tx.clone();
        let id = id.to_string();
        let src = final_path.to_path_buf();
        let bitrate = self.settings.mp3_bitrate_kbps;
        std::thread::spawn(move || {
            let result = if mode == "mp3" {
                let st = std::process::Command::new(&ffmpeg)
                    .args(["-y", "-i"])
                    .arg(&src)
                    .args([
                        "-vn",
                        "-codec:a",
                        "libmp3lame",
                        "-b:a",
                        &format!("{bitrate}k"),
                    ])
                    .arg(&out_path)
                    .status();
                match st {
                    Ok(s) if s.success() => format!(
                        "Converted to {}",
                        out_path.file_name().unwrap_or_default().to_string_lossy()
                    ),
                    _ => "MP3 conversion failed".to_string(),
                }
            } else {
                let st = std::process::Command::new(&ffmpeg)
                    .args(["-y", "-i"])
                    .arg(&src)
                    .args(["-c:v", "libx264", "-preset", "veryfast", "-c:a", "aac"])
                    .arg(&out_path)
                    .status();
                let ok = matches!(st, Ok(s) if s.success());
                if ok {
                    format!(
                        "Converted to {}",
                        out_path.file_name().unwrap_or_default().to_string_lossy()
                    )
                } else {
                    let st2 = std::process::Command::new(&ffmpeg)
                        .args(["-y", "-i"])
                        .arg(&src)
                        .args(["-c:v", "mpeg4", "-c:a", "libmp3lame"])
                        .arg(&out_path)
                        .status();
                    match st2 {
                        Ok(s) if s.success() => format!(
                            "Converted to {}",
                            out_path.file_name().unwrap_or_default().to_string_lossy()
                        ),
                        _ => "MP4 conversion failed".to_string(),
                    }
                }
            };
            let _ = tx.send((id, result));
        });
    }

    pub(crate) fn add_item(&mut self, mut item: DownloadItem, auto_start: bool) {
        self.order_counter += 1;
        item.order = self.order_counter;
        let id = item.id.clone();
        self.items.push(item.clone());
        self.born.insert(id.clone(), Instant::now());
        self.selected = HashSet::from([id.clone()]);
        self.focused = Some(id.clone());
        self.anchor = Some(id.clone());
        self.dirty = true;
        crate::settings::save_downloads(&self.items);
        if auto_start {
            item.status = DlStatus::Queued;
            let _ = self.cmd_tx.try_send(EngineCmd::Start { item });
        }
        self.ensure_torrent_cache();
    }

    fn send_start(&mut self, id: &str) {
        if let Some(it) = self.items.iter().find(|i| i.id == id) {
            let mut snap = it.clone();
            snap.status = DlStatus::Queued;
            snap.speed_bps = 0.0;
            snap.display_speed = 0.0;
            let _ = self.cmd_tx.try_send(EngineCmd::Start { item: snap });
        }
    }

    pub(crate) fn pause_item(&mut self, id: &str) {
        let _ = self
            .cmd_tx
            .try_send(EngineCmd::Pause { id: id.to_string() });
        if let Some(it) = self.item_mut(id) {
            if it.status.is_active() || it.status == DlStatus::Queued {
                it.status = DlStatus::Paused;
            }
        }
        self.dirty = true;
    }

    pub(crate) fn resume_item(&mut self, id: &str) {
        let status = self.items.iter().find(|i| i.id == id).map(|i| i.status);
        let Some(status) = status else { return };
        if status == DlStatus::Completed {
            self.restart_item(id);
            return;
        }
        if status.is_active() {
            return;
        }
        if let Some(it) = self.item_mut(id) {
            it.status = DlStatus::Queued;
            it.resumed_count = it.resumed_count.saturating_add(1);
            it.error.clear();
        }
        self.dirty = true;
        self.send_start(id);
    }

    fn restart_item(&mut self, id: &str) {
        let is_active = self
            .items
            .iter()
            .find(|i| i.id == id)
            .map(|i| i.status.is_active())
            .unwrap_or(false);
        if is_active {
            self.pending_restarts.insert(id.to_string());
            self.pause_item(id);
            return;
        }
        self.restart_item_now(id);
    }

    fn restart_item_now(&mut self, id: &str) {
        let mut part: Option<PathBuf> = None;
        let mut parts_dir: Option<PathBuf> = None;
        if let Some(it) = self.item_mut(id) {
            part = Some(it.part_path());
            if it.kind == SourceKind::Hls {
                parts_dir = Some(it.folder.join(format!("{}.dfparts", it.filename)));
            }
            it.downloaded = 0;
            it.uploaded = 0;
            it.chunks.clear();
            it.hls_done.clear();
            it.hls_total = 0;
            it.status = DlStatus::Queued;
            it.error.clear();
            it.completed_at = None;
            it.peers = 0;
            it.seeds = 0;
            it.push_log("Restarted".to_string());
        }
        if let Some(p) = part {
            let _ = std::fs::remove_file(p);
        }
        if let Some(d) = parts_dir {
            let _ = std::fs::remove_dir_all(d);
        }
        self.dirty = true;
        self.send_start(id);
    }

    pub(crate) fn pause_all(&mut self) {
        let ids: Vec<String> = self
            .items
            .iter()
            .filter(|i| i.status.is_active() || i.status == DlStatus::Queued)
            .map(|i| i.id.clone())
            .collect();
        for id in ids {
            self.pause_item(&id);
        }
    }

    pub(crate) fn resume_all(&mut self) {
        let ids: Vec<String> = self
            .items
            .iter()
            .filter(|i| {
                matches!(
                    i.status,
                    DlStatus::Paused | DlStatus::Queued | DlStatus::Failed
                )
            })
            .map(|i| i.id.clone())
            .collect();
        for id in ids {
            self.resume_item(&id);
        }
    }

    fn delete_items(&mut self, ids: Vec<String>, delete_files: bool) {
        let id_set: HashSet<String> = ids.iter().cloned().collect();
        for id in &ids {
            let _ = self.cmd_tx.try_send(EngineCmd::Cancel { id: id.clone() });
        }
        if delete_files {
            for it in self.items.iter().filter(|i| id_set.contains(&i.id)) {
                let _ = std::fs::remove_file(it.part_path());
                let _ = std::fs::remove_file(it.final_path());
                if it.kind == SourceKind::Hls {
                    let _ =
                        std::fs::remove_dir_all(it.folder.join(format!("{}.dfparts", it.filename)));
                }
                if matches!(it.kind, SourceKind::Torrent | SourceKind::Magnet) {
                    // Torrent root dir (multi-file) or single file path.
                    let root = it.folder.join(&it.filename);
                    if root.is_dir() {
                        let _ = std::fs::remove_dir_all(&root);
                    }
                }
            }
        }
        self.items.retain(|i| !id_set.contains(&i.id));
        for id in &ids {
            self.selected.remove(id);
            self.samples.remove(id);
            self.born.remove(id);
            if self.focused.as_deref() == Some(id.as_str()) {
                self.focused = None;
            }
        }
        self.dirty = true;
        crate::settings::save_downloads(&self.items);
    }

    fn delete_selected_flow(&mut self) {
        let ids: Vec<String> = if !self.selected.is_empty() {
            self.selected.iter().cloned().collect()
        } else if let Some(f) = &self.focused {
            vec![f.clone()]
        } else {
            Vec::new()
        };
        if ids.is_empty() {
            return;
        }
        match self.settings.delete_action {
            1 => self.delete_items(ids, false),
            2 => self.delete_items(ids, true),
            _ => {
                if self.settings.confirm_delete {
                    self.confirm_delete = Some(ids);
                    self.modal = Some(Modal::ConfirmDelete);
                    self.modal_opened_at = Instant::now();
                } else {
                    self.delete_items(ids, false);
                }
            }
        }
    }

    fn on_bridge_command(&mut self, action: &str, id: &str) {
        match action {
            "pause_all" => self.pause_all(),
            "resume_all" => self.resume_all(),
            "pause" => {
                if !id.is_empty() {
                    self.pause_item(id);
                }
            }
            "resume" => {
                if !id.is_empty() {
                    self.resume_item(id);
                }
            }
            "delete" => {
                if !id.is_empty() {
                    self.delete_items(vec![id.to_string()], false);
                }
            }
            _ => {}
        }
    }
}

// ------------------------------------------------------------------ interactions

impl App {
    fn on_shortcut(&mut self, sc: Shortcut) -> Task<Message> {
        match sc {
            Shortcut::QuitApp => {
                // Same path as tray ▸ Exit: close for real (the
                // close-to-tray Auto logic only applies to the
                // window's ✕ button, not an explicit quit command).
                self.quitting = true;
                self.pending_window_action = Some(WinAction::Close);
                return window::oldest().map(Message::WindowGot);
            }
            Shortcut::Escape => {
                if self.text_menu.is_some() {
                    self.text_menu = None;
                } else if self.context_menu.is_some() {
                    self.context_menu = None;
                } else if self.modal.is_some() {
                    if matches!(self.modal, Some(Modal::Settings)) {
                        self.restore_theme_setters();
                    }
                    self.modal = None;
                    self.rename = None;
                    self.confirm_delete = None;
                } else {
                    self.selected.clear();
                    self.focused = None;
                }
            }
            Shortcut::Delete => self.delete_selected_flow(),
            Shortcut::Enter => {
                if let Some(id) = self
                    .focused
                    .clone()
                    .or_else(|| self.selected.iter().next().cloned())
                {
                    let _ = self.on_context_action(Some(id), ContextAction::Open);
                }
            }
            Shortcut::F2 => {
                if let Some(id) = self.focused.clone() {
                    let _ = self.on_context_action(Some(id), ContextAction::Rename);
                }
            }
            Shortcut::SelectAll => {
                self.selected = self.visible_items().iter().map(|i| i.id.clone()).collect();
            }
            Shortcut::CopyUrls => {
                let ids = self.target_ids();
                let text = self
                    .items
                    .iter()
                    .filter(|i| ids.contains(&i.id))
                    .map(|i| i.url.clone())
                    .collect::<Vec<_>>()
                    .join("\n");
                if !text.is_empty() {
                    self.clipboard_set(&text);
                }
            }
            Shortcut::CopyPaths => {
                let ids = self.target_ids();
                let text = self
                    .items
                    .iter()
                    .filter(|i| ids.contains(&i.id))
                    .map(|i| i.final_path().to_string_lossy().into_owned())
                    .collect::<Vec<_>>()
                    .join("\n");
                if !text.is_empty() {
                    self.clipboard_set(&text);
                }
            }
            Shortcut::AddNew => self.open_add_modal(AddTab::Url),
            Shortcut::FocusSearch => {
                return iced::widget::operation::focus(iced::widget::Id::new("search"));
            }
            Shortcut::OpenSettings => self.open_settings(SettingsPage::General),
            Shortcut::PauseSel => {
                let ids = self.target_ids();
                for id in ids {
                    self.pause_item(&id);
                }
            }
            Shortcut::ResumeSel => {
                let ids = self.target_ids();
                for id in ids {
                    self.resume_item(&id);
                }
            }
        }
        Task::none()
    }

    fn target_ids(&self) -> Vec<String> {
        if !self.selected.is_empty() {
            self.selected.iter().cloned().collect()
        } else if let Some(f) = &self.focused {
            vec![f.clone()]
        } else {
            Vec::new()
        }
    }

    fn on_row_clicked(&mut self, id: String) -> Task<Message> {
        // double-click detection → open
        let now = Instant::now();
        let is_double = self
            .last_click
            .as_ref()
            .map(|(pid, t)| pid == &id && now.duration_since(*t) < Duration::from_millis(380))
            .unwrap_or(false);
        self.last_click = Some((id.clone(), now));
        if is_double {
            self.last_click = None;
            return self.on_context_action(Some(id), ContextAction::Open);
        }
        if self.ctrl_down {
            if self.selected.contains(&id) {
                self.selected.remove(&id);
            } else {
                self.selected.insert(id.clone());
            }
            self.anchor = Some(id.clone());
        } else if self.shift_down {
            if let Some(anchor) = self.anchor.clone() {
                let visible = self.visible_items();
                let pos: Vec<String> = visible.iter().map(|i| i.id.clone()).collect();
                if let (Some(a), Some(b)) = (
                    pos.iter().position(|x| x == &anchor),
                    pos.iter().position(|x| x == &id),
                ) {
                    let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
                    self.selected = pos[lo..=hi].iter().cloned().collect();
                } else {
                    self.selected = HashSet::from([id.clone()]);
                }
            } else {
                self.selected = HashSet::from([id.clone()]);
            }
            if self.anchor.is_none() {
                self.anchor = Some(id.clone());
            }
        } else {
            self.selected = HashSet::from([id.clone()]);
            self.anchor = Some(id.clone());
        }
        self.focused = Some(id);
        Task::none()
    }

    fn on_dropped_path(&mut self, p: PathBuf) -> Task<Message> {
        if p.is_dir() {
            self.open_add_modal(AddTab::Url);
            self.add_state.folder = p.to_string_lossy().into_owned();
            return Task::none();
        }
        let ext = util::ext_of(&p.to_string_lossy()).to_ascii_lowercase();
        if ext == "torrent" {
            self.open_add_modal(AddTab::Torrent);
            self.add_state.torrent_path = p.to_string_lossy().into_owned();
            return self.on_torrent_parse_clicked();
        }
        if matches!(
            ext.as_str(),
            "txt" | "m3u" | "m3u8" | "meta4" | "metalink" | "xml"
        ) {
            self.open_add_modal(AddTab::Import);
            self.add_state.import_path = p.to_string_lossy().into_owned();
            self.on_import_browse_clicked();
            return Task::none();
        }
        // treat as a file to download from? open its containing folder flow
        self.open_add_modal(AddTab::Url);
        if let Some(parent) = p.parent() {
            self.add_state.folder = parent.to_string_lossy().into_owned();
        }
        Task::none()
    }

    fn on_toast_clicked(&mut self, toast_id: String) -> Task<Message> {
        let toast = self.toasts.iter().find(|t| t.id == toast_id).cloned();
        self.toasts.retain(|t| t.id != toast_id);
        if let Some(t) = toast {
            match t.action {
                Some(ToastAction::OpenItem(id)) => {
                    self.selected = HashSet::from([id.clone()]);
                    self.focused = Some(id);
                    self.settings.bottom_tab = "general".to_string();
                    self.settings.show_bottom_panel = true;
                }
                Some(ToastAction::AddFromClipboard(text)) => {
                    self.open_add_modal(AddTab::Url);
                    self.add_state.url_editor = text_editor::Content::with_text(&text);
                    let fname = crate::util::guess_filename(&text);
                    if let Some(rule) =
                        crate::settings::matching_capture_rule(&self.settings, &text, &fname, 0)
                            .cloned()
                    {
                        if !rule.folder.trim().is_empty() {
                            self.add_state.folder = rule.folder.trim().to_string();
                        }
                        if !rule.category.trim().is_empty() {
                            self.add_state.category = rule.category.trim().to_string();
                        }
                        if !rule.tags.trim().is_empty() {
                            self.add_state.tags = rule.tags.trim().to_string();
                        }
                    }
                }
                None => {}
            }
        }
        Task::none()
    }

    fn on_torrent_file_toggle_bottom(&mut self, id: String, idx: usize, v: bool) {
        let is_active = self
            .items
            .iter()
            .find(|i| i.id == id)
            .map(|i| i.status.is_active())
            .unwrap_or(false);
        if is_active {
            self.toast(
                "Pause first",
                "File selection changes apply when the torrent is paused.",
                None,
            );
            return;
        }
        let Some(meta) = self.torrent_meta_for(&id) else {
            return;
        };
        let total = meta.files.len();
        if let Some(it) = self.item_mut(&id) {
            let mut set: HashSet<usize> = if it.selected_files.is_empty() {
                (0..total).collect()
            } else {
                it.selected_files.iter().copied().collect()
            };
            if v {
                set.insert(idx);
            } else {
                set.remove(&idx);
            }
            if set.len() >= total {
                it.selected_files.clear();
                it.total_size = meta.total;
            } else {
                it.selected_files = set.iter().copied().collect();
                it.total_size = meta
                    .files
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| set.contains(i))
                    .map(|(_, f)| f.length)
                    .sum();
            }
            it.push_log("File selection updated (applies on resume)".to_string());
        }
        self.dirty = true;
    }

    /// Right-click Paste/Copy/Cut for text fields. Editors paste at
    /// the cursor via Edit::Paste; single-line inputs append (their
    /// cursor position isn't tracked by the app).
    fn on_text_menu_action(&mut self, action: &'static str) {
        let Some(menu) = self.text_menu.take() else {
            return;
        };
        let target = menu.target;
        if matches!(target, "url" | "batch" | "mirrors") {
            if action == "paste" {
                let Some(t) = self.clipboard_get() else {
                    return;
                };
                let ed = match target {
                    "url" => &mut self.add_state.url_editor,
                    "batch" => &mut self.add_state.batch_editor,
                    _ => &mut self.add_state.mirrors_editor,
                };
                ed.perform(text_editor::Action::Edit(text_editor::Edit::Paste(
                    std::sync::Arc::new(t),
                )));
            } else {
                let text = {
                    let ed = match target {
                        "url" => &self.add_state.url_editor,
                        "batch" => &self.add_state.batch_editor,
                        _ => &self.add_state.mirrors_editor,
                    };
                    ed.text().to_string()
                };
                if action == "cut" {
                    let ed = match target {
                        "url" => &mut self.add_state.url_editor,
                        "batch" => &mut self.add_state.batch_editor,
                        _ => &mut self.add_state.mirrors_editor,
                    };
                    *ed = text_editor::Content::with_text("");
                }
                self.clipboard_set(&text);
            }
            return;
        }
        // Single-line inputs.
        if action == "paste" {
            let Some(t) = self.clipboard_get() else {
                return;
            };
            let t = t.lines().next().unwrap_or("").trim().to_string();
            match target {
                "folder" => self.add_state.folder.push_str(&t),
                "filename" => self.add_state.filename.push_str(&t),
                "tags" => self.add_state.tags.push_str(&t),
                "comment" => self.add_state.comment.push_str(&t),
                "search" => self.search.push_str(&t),
                _ => {}
            }
        } else {
            let text = match target {
                "folder" => self.add_state.folder.clone(),
                "filename" => self.add_state.filename.clone(),
                "tags" => self.add_state.tags.clone(),
                "comment" => self.add_state.comment.clone(),
                "search" => self.search.clone(),
                _ => String::new(),
            };
            self.clipboard_set(&text);
            if action == "cut" {
                match target {
                    "folder" => self.add_state.folder.clear(),
                    "filename" => self.add_state.filename.clear(),
                    "tags" => self.add_state.tags.clear(),
                    "comment" => self.add_state.comment.clear(),
                    "search" => self.search.clear(),
                    _ => {}
                }
            }
        }
    }

    fn on_context_action(
        &mut self,
        target: Option<String>,
        action: ContextAction,
    ) -> Task<Message> {
        use ContextAction::*;
        match action {
            PauseAll => self.pause_all(),
            ResumeAll => self.resume_all(),
            AddFromClipboard => {
                if let Some(text) = self.clipboard_get() {
                    let text = text.trim().to_string();
                    self.open_add_modal(AddTab::Url);
                    self.add_state.url_editor = text_editor::Content::with_text(&text);
                }
            }
            OpenSettings => self.open_settings(SettingsPage::General),
            OpenScheduler => self.open_settings(SettingsPage::Scheduler),
            OpenCategories => self.open_settings(SettingsPage::Categories),
            _ => {
                let Some(id) = target else {
                    return Task::none();
                };
                match action {
                    Pause => self.pause_item(&id),
                    Resume => self.resume_item(&id),
                    Restart => self.restart_item(&id),
                    Open => {
                        if let Some(it) = self.items.iter().find(|i| i.id == id).cloned() {
                            let path = it.final_path();
                            if path.exists() {
                                if !platform::open_path(&path) {
                                    platform::open_download_location(
                                        self.settings.file_manager,
                                        &self.settings.pane_exe,
                                        &it.folder,
                                        None,
                                    );
                                }
                            } else {
                                platform::open_download_location(
                                    self.settings.file_manager,
                                    &self.settings.pane_exe,
                                    &it.folder,
                                    None,
                                );
                            }
                        }
                    }
                    OpenInPane => {
                        if let Some(it) = self.items.iter().find(|i| i.id == id).cloned() {
                            let mode = platform::open_download_location(
                                self.settings.file_manager,
                                &self.settings.pane_exe,
                                &it.folder,
                                Some(&it.final_path()),
                            );
                            if mode == "none" {
                                self.toast(
                                    "Could not open folder",
                                    it.folder.to_string_lossy().into_owned(),
                                    None,
                                );
                            } else if mode == "explorer"
                                && matches!(
                                    self.settings.file_manager,
                                    crate::settings::FileManagerChoice::Pane
                                )
                            {
                                self.toast_kind(ToastKind::Warn, "Pane not found", "Opened Explorer instead. Set the Pane path in Settings ▸ Capture & Browser.", None);
                            }
                        }
                    }
                    OpenFolder => {
                        if let Some(it) = self.items.iter().find(|i| i.id == id).cloned() {
                            platform::open_download_location(
                                self.settings.file_manager,
                                &self.settings.pane_exe,
                                &it.folder,
                                None,
                            );
                        }
                    }
                    CopyUrl => {
                        let ids = self.target_ids();
                        let text = self
                            .items
                            .iter()
                            .filter(|i| ids.contains(&i.id))
                            .map(|i| i.url.clone())
                            .collect::<Vec<_>>()
                            .join("\n");
                        if self.clipboard_set(&text) {
                            self.toast("Link copied", "", None);
                        }
                    }
                    CopyPath => {
                        let ids = self.target_ids();
                        let text = self
                            .items
                            .iter()
                            .filter(|i| ids.contains(&i.id))
                            .map(|i| i.final_path().to_string_lossy().into_owned())
                            .collect::<Vec<_>>()
                            .join("\n");
                        if self.clipboard_set(&text) {
                            self.toast("Path copied", "", None);
                        }
                    }
                    Rename => {
                        let active = self
                            .items
                            .iter()
                            .find(|i| i.id == id)
                            .map(|i| i.status.is_active())
                            .unwrap_or(true);
                        if active {
                            self.toast("Pause first", "Rename is available while a download is paused, queued or finished.", None);
                        } else if let Some(it) = self.items.iter().find(|i| i.id == id) {
                            self.rename = Some((id.clone(), it.filename.clone()));
                            self.modal = Some(Modal::Rename);
                            self.modal_opened_at = Instant::now();
                        }
                    }
                    DeleteAsk => {
                        self.selected = HashSet::from([id.clone()]);
                        self.delete_selected_flow();
                    }
                    RemoveFromList => {
                        self.delete_items(vec![id.clone()], false);
                    }
                    TorrentMode(mode) => {
                        let mode = mode.min(2);
                        if let Some(it) = self.item_mut(&id) {
                            it.torrent_mode = mode;
                            it.push_log(format!(
                                "Transfer mode → {}",
                                match mode {
                                    TORRENT_MODE_UPLOAD_ONLY => "upload only",
                                    TORRENT_MODE_DOWNLOAD_ONLY => "download only",
                                    _ => "normal (upload + download)",
                                }
                            ));
                        }
                        let _ = self.cmd_tx.try_send(EngineCmd::SetTorrentMode {
                            id: id.clone(),
                            mode,
                        });
                        self.dirty = true;
                    }
                    Priority(p) => {
                        if let Some(it) = self.item_mut(&id) {
                            it.priority = p;
                        }
                        self.dirty = true;
                    }
                    SpeedLimit(bps) => {
                        let up = self
                            .items
                            .iter()
                            .find(|i| i.id == id)
                            .map(|i| i.upload_limit)
                            .unwrap_or(0);
                        if let Some(it) = self.item_mut(&id) {
                            it.speed_limit = bps;
                            it.push_log(format!(
                                "Speed limit → {}",
                                if bps == 0 {
                                    "none".to_string()
                                } else {
                                    util::format_speed(bps as f64)
                                }
                            ));
                        }
                        let _ = self.cmd_tx.try_send(EngineCmd::SetItemLimits {
                            id: id.clone(),
                            down_bps: bps,
                            up_bps: up,
                        });
                        self.dirty = true;
                    }
                    Category(name) => {
                        if let Some(it) = self.item_mut(&id) {
                            it.category = name;
                        }
                        self.dirty = true;
                    }
                    VerifyChecksum => {
                        return self.on_verify_checksum(&id);
                    }
                    Properties => {
                        self.focused = Some(id);
                        self.settings.bottom_tab = "general".to_string();
                        self.settings.show_bottom_panel = true;
                        crate::settings::save_settings(&self.settings);
                    }
                    _ => {}
                }
            }
        }
        Task::none()
    }

    fn on_verify_checksum(&mut self, id: &str) -> Task<Message> {
        let Some(it) = self.items.iter().find(|i| i.id == id).cloned() else {
            return Task::none();
        };
        let path = if it.final_path().exists() {
            it.final_path()
        } else {
            it.part_path()
        };
        let checksum = it.checksum.clone();
        let id = id.to_string();
        Task::perform(
            async move {
                tokio::task::spawn_blocking(move || {
                    crate::engine::verify_checksum(&path, &checksum)
                })
                .await
                .unwrap_or_else(|e| Err(format!("hash task failed: {e}")))
            },
            move |res| Message::ChecksumVerified(id.clone(), res),
        )
    }

    fn on_rename_confirm(&mut self) {
        let Some((id, new_name)) = self.rename.take() else {
            self.modal = None;
            return;
        };
        let new_name = util::sanitize_filename(new_name.trim());
        if let Some(it) = self.items.iter().find(|i| i.id == id).cloned() {
            if it.status.is_active() {
                self.toast("Pause first", "Pause the download before renaming.", None);
                self.modal = None;
                return;
            }
            let old_final = it.final_path();
            let old_part = it.part_path();
            let new_final = it.folder.join(&new_name);
            let new_part = it.folder.join(format!("{new_name}.part"));
            let target =
                crate::engine::unique_final_path(&new_final, self.settings.auto_rename_conflicts);
            let final_name = target
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or(&new_name)
                .to_string();
            if old_final.exists() && old_final != target {
                let _ = std::fs::rename(&old_final, &target);
            }
            if old_part.exists() {
                let _ = std::fs::rename(&old_part, &new_part);
            }
            if let Some(slot) = self.items.iter_mut().find(|i| i.id == id) {
                slot.filename = final_name;
                slot.push_log("Renamed".to_string());
            }
            self.dirty = true;
            crate::settings::save_downloads(&self.items);
        }
        self.modal = None;
    }
}

// ------------------------------------------------------------------ dialogs logic

impl App {
    pub(crate) fn open_add_modal(&mut self, tab: AddTab) {
        let preset = if self.add_state.folder.is_empty() {
            None
        } else {
            Some(self.add_state.folder.clone())
        };
        let keep_url = self.add_state.url_editor.text().to_string();
        self.add_state = AddState::new(&self.settings, preset.as_deref());
        self.add_state.tab = tab;
        if !keep_url.trim().is_empty() && tab == AddTab::Url {
            self.add_state.url_editor = text_editor::Content::with_text(&keep_url);
        } else if tab == AddTab::Url {
            // FDM-style one-click flow: opening Add URL immediately uses a
            // link that is already on the clipboard.
            if let Some(text) = self.clipboard_get() {
                let t = text.trim().to_string();
                let looks = !t.is_empty()
                    && !t.contains(char::is_whitespace)
                    && (t.starts_with("http://")
                        || t.starts_with("https://")
                        || t.starts_with("ftp://")
                        || t.to_ascii_lowercase().starts_with("magnet:?"));
                if looks {
                    self.last_auto_pasted = t.clone();
                    self.add_state.url_editor = text_editor::Content::with_text(&t);
                }
            }
        }
        self.modal = Some(Modal::Add);
        self.modal_opened_at = Instant::now();
    }

    pub(crate) fn open_settings(&mut self, page: SettingsPage) {
        self.settings_form = SettingsForm::from_settings(&self.settings);
        self.settings_form.page = page;
        self.modal = Some(Modal::Settings);
        self.modal_opened_at = Instant::now();
        self.page_changed_at = Instant::now();
    }

    fn on_probe_clicked(&mut self) -> Task<Message> {
        let text = self.add_state.url_editor.text().to_string();
        let urls = crate::engine::parse::parse_url_list(&text);
        let Some(url) = urls.into_iter().next() else {
            self.add_state.probe_summary = "Paste a link first.".to_string();
            return Task::none();
        };
        if crate::engine::parse::looks_like_magnet(&url) {
            let (hash, trackers, name) = torrent::parse_magnet(&url)
                .map(|(h, t, n)| (h, t, n))
                .unwrap_or_default();
            self.add_state.probe_summary = format!(
                "magnet · {} · {} trackers{}",
                hash.get(..8).unwrap_or(""),
                trackers.len(),
                name.map(|n| format!(" · {n}")).unwrap_or_default()
            );
            return Task::none();
        }
        self.add_state.probing = true;
        self.add_state.probe_summary = "Probing…".to_string();
        let settings = self.settings.clone();
        let st = &self.add_state;
        let mut item = DownloadItem::new(url.clone(), PathBuf::from(&st.folder), SourceKind::Http);
        item.opts.username = st.username.clone();
        item.opts.password = st.password.clone();
        item.opts.user_agent = st.user_agent.clone();
        item.opts.referer = st.referer.clone();
        item.opts.cookies = st.cookies.clone();
        item.opts.extra_headers = st.headers.clone();
        Task::perform(
            async move {
                let client = crate::engine::build_client(&settings);
                crate::engine::http::probe(&client, &item, &settings.user_agent).await
            },
            Message::ProbeDone,
        )
    }

    fn urls_from_editor(text: &str) -> Vec<String> {
        let filtered: Vec<&str> = text
            .lines()
            .filter(|l| !l.trim().starts_with('#'))
            .collect();
        crate::engine::parse::parse_url_list(&filtered.join("\n"))
    }

    fn on_add_download_clicked(&mut self) {
        let text = self.add_state.url_editor.text().to_string();
        let urls = Self::urls_from_editor(&text);
        if urls.is_empty() {
            self.toast(
                "No links found",
                "Paste at least one http(s), ftp or magnet link.",
                None,
            );
            return;
        }
        let single = urls.len() == 1;
        let state = &self.add_state;
        let auto = state.auto_start;
        let mut added = Vec::new();
        for u in &urls {
            let req = state.to_add_request(u, single);
            added.push(crate::add::item_from_add_request(&req, &self.settings));
        }
        self.modal = None;
        self.filter = NavFilter::All;
        for item in added {
            self.add_item(item, auto);
        }
        // Consume the input: reopening Add must not re-offer the
        // links that were just started.
        self.add_state.url_editor = text_editor::Content::with_text("");
        self.add_state.filename.clear();
        let n = self.selected.len();
        let _ = n;
        self.toast(
            "Download added",
            if auto {
                "Downloading now."
            } else {
                "Queued (auto-start is off)."
            }
            .to_string(),
            None,
        );
    }

    fn on_batch_download_clicked(&mut self) {
        let text = self.add_state.batch_editor.text().to_string();
        let urls = Self::urls_from_editor(&text);
        if urls.is_empty() {
            self.toast(
                "No links found",
                "Paste one URL per line in the batch editor.",
                None,
            );
            return;
        }
        let state = &self.add_state;
        let auto = state.auto_start;
        let mut added = Vec::new();
        for u in &urls {
            let req = state.to_add_request(u, false);
            added.push(crate::add::item_from_add_request(&req, &self.settings));
        }
        self.modal = None;
        self.filter = NavFilter::All;
        let count = added.len();
        for item in added {
            self.add_item(item, auto);
        }
        self.add_state.batch_editor = text_editor::Content::with_text("");
        self.toast(
            format!("Added {count} downloads"),
            if auto { "Downloading now." } else { "Queued." }.to_string(),
            None,
        );
    }

    fn on_torrent_parse_clicked(&mut self) -> Task<Message> {
        let st = &self.add_state;
        if !st.torrent_path.trim().is_empty() {
            let path = PathBuf::from(st.torrent_path.trim());
            self.add_state.torrent_busy = true;
            self.add_state.torrent_error.clear();
            return Task::perform(
                async move {
                    tokio::task::spawn_blocking(move || {
                        let data = std::fs::read(&path)
                            .map_err(|e| format!("Cannot read .torrent file: {e}"))?;
                        let (meta, hash) = torrent::parse_torrent_bytes(&data)?;
                        Ok::<TorrentParseOut, String>(TorrentParseOut {
                            meta,
                            info_bytes: None,
                            hash,
                        })
                    })
                    .await
                    .map_err(|e| format!("parse task failed: {e}"))?
                },
                Message::TorrentMetaLoaded,
            );
        }
        if !st.magnet.trim().is_empty() {
            let magnet = st.magnet.trim().to_string();
            let settings = self.settings.clone();
            self.add_state.torrent_busy = true;
            self.add_state.torrent_error.clear();
            return Task::perform(
                fetch_magnet_meta(magnet, settings),
                Message::TorrentMetaLoaded,
            );
        }
        self.add_state.torrent_error =
            "Choose a .torrent file or paste a magnet link first.".to_string();
        Task::none()
    }

    fn on_torrent_download_clicked(&mut self) {
        let st = &self.add_state;
        let auto = st.auto_start;
        let selected: Vec<usize> = st
            .torrent_files
            .iter()
            .filter(|r| r.selected)
            .map(|r| r.idx)
            .collect();
        let mut req = st.to_add_request("", false);
        if let Some(meta) = &st.torrent_meta {
            req.filename = meta.name.clone();
            if let Some(info_bytes) = &st.torrent_info_bytes {
                // Magnet was resolved to metadata in the dialog: persist a
                // real .torrent file so the engine can start instantly.
                if let Ok(path) = write_meta_torrent_file(meta, info_bytes, &st.torrent_hash) {
                    req.url = path.clone();
                    req.torrent_file = path;
                }
            } else if !st.torrent_path.trim().is_empty() {
                req.torrent_file = st.torrent_path.trim().to_string();
                req.url = req.torrent_file.clone();
            }
            if req.torrent_file.is_empty() && !st.magnet.trim().is_empty() {
                req.magnet = st.magnet.trim().to_string();
                req.url = req.magnet.clone();
            }
        } else if !st.magnet.trim().is_empty() {
            req.magnet = st.magnet.trim().to_string();
            req.url = req.magnet.clone();
        } else if !st.torrent_path.trim().is_empty() {
            req.torrent_file = st.torrent_path.trim().to_string();
            req.url = req.torrent_file.clone();
        } else {
            self.toast(
                "Nothing to download",
                "Parse a .torrent file or magnet link first.",
                None,
            );
            return;
        }
        let mut item = crate::add::item_from_add_request(&req, &self.settings);
        item.selected_files = selected;
        self.modal = None;
        self.filter = NavFilter::All;
        self.add_item(item, auto);
        self.add_state.magnet.clear();
        self.add_state.torrent_path.clear();
        self.add_state.torrent_meta = None;
        self.add_state.torrent_files.clear();
        self.add_state.torrent_info_bytes = None;
        self.add_state.torrent_hash.clear();
    }

    fn on_site_probe_clicked(&mut self) -> Task<Message> {
        let url = self.add_state.site_url.trim().to_string();
        if url.is_empty() {
            self.add_state.site_error = "Enter a page URL first.".to_string();
            return Task::none();
        }
        self.add_state.site_loading = true;
        self.add_state.site_error.clear();
        let settings = self.settings.clone();
        Task::perform(
            async move {
                let client = crate::engine::build_client(&settings);
                let resp = client
                    .get(&url)
                    .timeout(Duration::from_secs(30))
                    .send()
                    .await
                    .map_err(|e| e.to_string())?;
                let final_url = resp.url().to_string();
                if !resp.status().is_success() {
                    return Err(format!("HTTP {}", resp.status().as_u16()));
                }
                let text = resp.text().await.map_err(|e| e.to_string())?;
                Ok(crate::engine::parse::extract_links(&text, &final_url))
            },
            Message::SiteLoaded,
        )
    }

    fn on_site_download_clicked(&mut self) {
        let links: Vec<String> = self
            .add_state
            .site_links
            .iter()
            .filter(|l| l.selected)
            .map(|l| l.url.clone())
            .collect();
        if links.is_empty() {
            self.toast(
                "Nothing selected",
                "Tick at least one link to download.",
                None,
            );
            return;
        }
        let state = &self.add_state;
        let auto = state.auto_start;
        let mut added = Vec::new();
        for u in &links {
            let req = state.to_add_request(u, false);
            added.push(crate::add::item_from_add_request(&req, &self.settings));
        }
        self.modal = None;
        self.filter = NavFilter::All;
        let count = added.len();
        for item in added {
            self.add_item(item, auto);
        }
        self.toast(format!("Added {count} downloads"), "", None);
    }

    fn on_import_browse_clicked(&mut self) {
        let picked = if !self.add_state.import_path.trim().is_empty()
            && Path::new(self.add_state.import_path.trim()).is_file()
        {
            Some(PathBuf::from(self.add_state.import_path.trim()))
        } else {
            rfd::FileDialog::new()
                .set_title("Import list")
                .add_filter(
                    "Lists & playlists",
                    &["txt", "m3u", "m3u8", "metalink", "meta4", "xml"],
                )
                .pick_file()
        };
        let Some(p) = picked else { return };
        self.add_state.import_path = p.to_string_lossy().into_owned();
        let text = match std::fs::read_to_string(&p) {
            Ok(t) => t,
            Err(e) => {
                self.add_state.import_error = format!("Cannot read file: {e}");
                return;
            }
        };
        let ext = util::ext_of(&p.to_string_lossy());
        let mut entries: Vec<ImportEntry> = Vec::new();
        let kind = match ext.as_str() {
            "metalink" | "meta4" | "xml" => {
                self.add_state.import_kind = "Metalink file".to_string();
                for mf in crate::engine::parse::parse_metalink(&text) {
                    if mf.mirrors.is_empty() {
                        continue;
                    }
                    entries.push(ImportEntry {
                        url: mf.mirrors[0].clone(),
                        title: String::new(),
                        filename: mf.name.clone(),
                        size: mf.size,
                        checksum: mf.checksum.clone(),
                        mirrors: mf.mirrors.iter().skip(1).cloned().collect(),
                        selected: true,
                    });
                }
                "Metalink"
            }
            "m3u" | "m3u8" => {
                self.add_state.import_kind = "Playlist (.m3u)".to_string();
                for (title, url) in crate::engine::parse::parse_m3u(&text, None) {
                    entries.push(ImportEntry {
                        url: url.clone(),
                        title: title.clone(),
                        filename: util::guess_filename(&url),
                        size: 0,
                        checksum: None,
                        mirrors: Vec::new(),
                        selected: true,
                    });
                }
                "Playlist"
            }
            _ => {
                self.add_state.import_kind = "URL list".to_string();
                for url in Self::urls_from_editor(&text) {
                    entries.push(ImportEntry {
                        url: url.clone(),
                        title: String::new(),
                        filename: util::guess_filename(&url),
                        size: 0,
                        checksum: None,
                        mirrors: Vec::new(),
                        selected: true,
                    });
                }
                "URL list"
            }
        };
        let _ = kind;
        self.add_state.import_error.clear();
        self.add_state.import_entries = entries;
    }

    fn on_import_download_clicked(&mut self) {
        let entries: Vec<ImportEntry> = self
            .add_state
            .import_entries
            .iter()
            .filter(|e| e.selected)
            .cloned()
            .collect();
        if entries.is_empty() {
            self.toast(
                "Nothing selected",
                "Tick at least one entry to download.",
                None,
            );
            return;
        }
        let state = &self.add_state;
        let auto = state.auto_start;
        let mut added = Vec::new();
        for e in &entries {
            let mut req = state.to_add_request(&e.url, false);
            req.filename = e.filename.clone();
            req.mirrors.clone_from(&e.mirrors);
            req.checksum = e.checksum.clone();
            added.push(crate::add::item_from_add_request(&req, &self.settings));
        }
        self.modal = None;
        self.filter = NavFilter::All;
        let count = added.len();
        for item in added {
            self.add_item(item, auto);
        }
        self.toast(format!("Added {count} downloads"), "", None);
    }

    // ----- settings form -----

    fn on_form_text(&mut self, field: &'static str, v: String) {
        let f = &mut self.settings_form;
        match field {
            "folder" => f.folder = v,
            "simultaneous" => f.simultaneous = v,
            "connections" => f.connections = v,
            "chunk_mb" => f.chunk_mb = v,
            "global_down" => f.global_down = v,
            "global_up" => f.global_up = v,
            "user_agent" => f.user_agent = v,
            "proxy_url" => f.proxy_url = v,
            "retries" => f.retries = v,
            "bridge_port" => f.bridge_port = v,
            "pane_exe" => f.pane_exe = v,
            "zoom" => {
                if let Ok(p) = v.trim().parse::<f32>() {
                    crate::theme::set_zoom(p / 100.0);
                }
                f.zoom = v;
            }
            "language" => f.language = v,
            "bt_port" => f.bt_port = v,
            "bt_peers" => f.bt_peers = v,
            "seed_ratio" => f.seed_ratio = v,
            "seed_minutes" => f.seed_minutes = v,
            "mp3_bitrate" => f.mp3_bitrate = v,
            "sched_limit" => f.sched_limit = v,
            "sched_upload" => f.sched_upload = v,
            "update_url" => f.update_url = v,
            "rule_site" => f.rule_site = v,
            "rule_min" => f.rule_min = v,
            "rule_max" => f.rule_max = v,
            "rule_ext" => f.rule_ext = v,
            "rule_folder" => f.rule_folder = v,
            "rule_category" => f.rule_category = v,
            "rule_tags" => f.rule_tags = v,
            "rule_connections" => f.rule_connections = v,
            "rule_speed" => f.rule_speed = v,
            "custom_accent" => f.custom_accent = v,
            "custom_bg" => f.custom_bg = v,
            _ => {}
        }
    }

    fn on_form_toggle(&mut self, field: &'static str, v: bool) {
        let f = &mut self.settings_form;
        match field {
            "start_with_windows" => f.start_with_windows = v,
            "close_to_tray" => f.close_to_tray = v,
            "minimize_to_tray" => f.minimize_to_tray = v,
            "show_tray_icon" => f.show_tray_icon = v,
            "check_updates" => f.check_updates = v,
            "confirm_delete" => f.confirm_delete = v,
            "notify_on_complete" => f.notify_on_complete = v,
            "sound_on_complete" => f.sound_on_complete = v,
            "auto_category_folder" => f.auto_category_folder = v,
            "auto_start" => f.auto_start = v,
            "auto_rename_conflicts" => f.auto_rename_conflicts = v,
            "resume_on_startup" => f.resume_on_startup = v,
            "verify_checksums" => f.verify_checksums = v,
            "yt_dlp_enabled" => f.yt_dlp_enabled = v,
            "proxy_enabled" => f.proxy_enabled = v,
            "use_system_proxy" => f.use_system_proxy = v,
            "ignore_tls_errors" => f.ignore_tls_errors = v,
            "monitor_clipboard" => f.monitor_clipboard = v,
            "clipboard_prompt" => f.clipboard_prompt = v,
            "bridge_enabled" => f.bridge_enabled = v,
            "browser_integration" => f.browser_integration = v,
            "compact_view" => f.compact_view = v,
            "show_bottom_panel" => f.show_bottom_panel = v,
            "reduce_motion" => f.reduce_motion = v,
            "group_by_category" => f.group_by_category = v,
            "animations" => f.animations = v,
            "bt_enabled" => f.bt_enabled = v,
            "bt_dht" => f.bt_dht = v,
            "bt_persistent_trackers" => f.bt_persistent_trackers = v,
            "scheduler_enabled" => f.scheduler_enabled = v,
            "mp3_convert" => f.mp3_convert = v,
            "mp4_convert" => f.mp4_convert = v,
            "convert_folder_only" => f.convert_folder_only = v,
            "meta_clear_on_complete" => f.meta_clear_on_complete = v,
            "debug_log" => f.debug_log = v,
            "capture_enabled" => f.capture_enabled = v,
            "show_sidebar" => f.show_sidebar = v,
            "rule_enabled" => f.rule_enabled = v,
            "rule_auto_start" => f.rule_auto_start = v,
            _ => {}
        }
    }

    fn on_settings_save_clicked(&mut self) {
        let old = self.settings.clone();
        self.settings_form.apply(&mut self.settings);
        self.apply_settings_effects(&old);
        crate::settings::save_settings(&self.settings);
        // Refresh the form from the saved settings so the capture-rule
        // draft commit in apply() cannot double-add on the next save.
        let page = self.settings_form.page;
        self.settings_form = SettingsForm::from_settings(&self.settings);
        self.settings_form.page = page;
        self.modal = None;
        self.dirty = true;
        self.toast("Settings saved", "", None);
    }

    fn apply_settings_effects(&mut self, old: &Settings) {
        self.apply_effective_limits();
        crate::theme::set_zoom(self.settings.zoom);
        crate::theme::set_font_scale(self.settings.font_scale);
        crate::theme::set_font_family(&self.settings.font_family);
        self.update_tray_and_bridge();
        self.engine_shared
            .set_simultaneous(self.settings.simultaneous_downloads);
        // Start-with-windows registry sync (only on change).
        if self.settings.start_with_windows != old.start_with_windows {
            if let Err(e) = platform::set_start_with_windows(self.settings.start_with_windows) {
                self.toast("Startup registration failed", e, None);
            }
        }
        // Tray icon toggle.
        if self.settings.show_tray_icon && self.tray.is_none() {
            if let Some((h, rx)) = crate::tray::spawn_tray() {
                self.tray = Some(h);
                self.tray_rx = Some(rx);
                self.last_tray_check = Instant::now() - Duration::from_secs(1);
            }
        } else if !self.settings.show_tray_icon {
            if let Some(h) = self.tray.take() {
                h.shutdown();
            }
            self.tray_rx = None;
        }
        if self.settings.bridge_port != old.bridge_port {
            self.toast(
                "Bridge port updated",
                "The new port applies after restarting Diffract.",
                None,
            );
        }
        if !self.settings.scheduler.enabled && self.sched_pause_active {
            self.resume_scheduler_paused();
        }
        self.sched_mode = SCHED_NORMAL;
        self.dirty = true;
    }
}

// ------------------------------------------------------------------ async helpers

/// Fetch `{\"version\":\"x.y.z\"}` from the configured update URL and
/// return the version string only when it is newer than this build.
/// Any failure (offline, bad payload) quietly yields None.
async fn fetch_latest_version(url: String) -> Option<String> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(8))
        .build()
        .ok()?;
    let resp = client.get(&url).send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let body = resp.text().await.ok()?;
    let v: serde_json::Value = serde_json::from_str(&body).ok()?;
    let latest = v.get("version")?.as_str()?.trim().trim_start_matches('v');
    fn parts(s: &str) -> Vec<u64> {
        s.split(['.', '-']).filter_map(|p| p.parse().ok()).collect()
    }
    let a = parts(latest);
    let b = parts(env!("CARGO_PKG_VERSION"));
    if a.len() == b.len() && a > b {
        Some(latest.to_string())
    } else {
        None
    }
}

/// Status-bar Pane text; cached in App and refreshed on a timer
/// (find_pane_exe walks env/registry/paths — too costly per frame).
fn compute_pane_status(pane_exe: &str) -> String {
    match platform::find_pane_exe(pane_exe) {
        Some(_) => {
            if platform::is_pane_running() {
                "Pane ● running".to_string()
            } else {
                "Pane detected".to_string()
            }
        }
        None => "Pane not found".to_string(),
    }
}

async fn bridge_ping_async(port: u16) -> bool {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let Ok(Ok(mut stream)) = tokio::time::timeout(
        Duration::from_secs(2),
        tokio::net::TcpStream::connect(("127.0.0.1", port)),
    )
    .await
    else {
        return false;
    };
    if stream
        .write_all(b"GET /ping HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n")
        .await
        .is_err()
    {
        return false;
    }
    let mut buf = [0u8; 1024];
    match tokio::time::timeout(Duration::from_secs(2), stream.read(&mut buf)).await {
        Ok(Ok(_)) => String::from_utf8_lossy(&buf).contains("\"app\":\"Diffract\""),
        _ => false,
    }
}

fn write_meta_torrent_file(
    meta: &TorrentMeta,
    info_bytes: &[u8],
    hash: &str,
) -> Result<String, String> {
    use std::collections::BTreeMap;
    let mut pos = 0usize;
    let info = torrent::bdecode(info_bytes, &mut pos)?;
    let announce = meta.trackers.first().cloned().unwrap_or_default();
    let tiers: Vec<torrent::BValue> = meta
        .trackers
        .iter()
        .map(|t| torrent::BValue::List(vec![torrent::BValue::Bytes(t.as_bytes().to_vec())]))
        .collect();
    let root = torrent::BValue::Dict(BTreeMap::from([
        (
            b"announce".to_vec(),
            torrent::BValue::Bytes(announce.into_bytes()),
        ),
        (b"announce-list".to_vec(), torrent::BValue::List(tiers)),
        (b"info".to_vec(), info),
    ]));
    let mut out = Vec::new();
    torrent::bencode(&root, &mut out);
    let dir = crate::settings::torrents_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let path = dir.join(format!("{hash}.torrent"));
    std::fs::write(&path, out).map_err(|e| e.to_string())?;
    Ok(path.to_string_lossy().into_owned())
}

async fn fetch_magnet_meta(magnet: String, settings: Settings) -> Result<TorrentParseOut, String> {
    use futures_util::StreamExt;
    let (hex, trackers, _dn) = torrent::parse_magnet(&magnet)?;
    let ih = torrent::hex_to_bytes(&hex).ok_or("invalid info hash")?;
    let peer_id = torrent::make_peer_id_pub();
    let client = crate::engine::build_client(&settings);
    let mut candidates: Vec<std::net::SocketAddr> = Vec::new();
    for tr in trackers.iter().take(6) {
        if let Ok((peers, _)) = torrent::announce_once(
            &client,
            tr,
            &ih,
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
    }
    if candidates.is_empty() {
        return Err(
            "No peers returned by the magnet's trackers (DHT is not available yet).".to_string(),
        );
    }
    let cancel = crate::engine::CancelFlag::new();
    let mut found: Option<Vec<u8>> = None;
    let mut idx = 0;
    while idx < candidates.len() && found.is_none() {
        let batch: Vec<std::net::SocketAddr> =
            candidates[idx..(idx + 4).min(candidates.len())].to_vec();
        idx += batch.len();
        let mut set = futures_util::stream::FuturesUnordered::new();
        for addr in batch {
            let ih = ih.clone();
            let pid = peer_id;
            let cancel = cancel.clone();
            set.push(async move { torrent::fetch_metadata(addr, &ih, &pid, &cancel).await });
        }
        while let Some(res) = set.next().await {
            if res.is_some() {
                found = res;
                break;
            }
        }
    }
    let info_bytes = found.ok_or(
        "Could not fetch metadata from any peer (the torrent may have no seeders right now).",
    )?;
    let mut pos = 0usize;
    let info_val = torrent::bdecode(&info_bytes, &mut pos)?;
    let root_like = torrent::BValue::Dict(std::collections::BTreeMap::from([(
        b"announce-list".to_vec(),
        torrent::BValue::List(
            trackers
                .iter()
                .map(|t| torrent::BValue::List(vec![torrent::BValue::Bytes(t.as_bytes().to_vec())]))
                .collect(),
        ),
    )]));
    let meta = torrent::meta_from_info(&root_like, &info_val, &hex)?;
    Ok(TorrentParseOut {
        meta,
        info_bytes: Some(info_bytes),
        hash: hex,
    })
}

// silencer for the icons import used by context menu code paths via ui::dialogs
#[allow(dead_code)]
fn _icons_used() {
    let _ = icons::icon::<Message>("info", 1.0, iced::Color::WHITE);
    let _ = RunOutcome::Completed;
}
