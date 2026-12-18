//! Modal dialogs: Add download (URL / Torrent / Batch / Site / Import),
//! Settings (all pages incl. scheduler + categories), rename, delete
//! confirmation, about, plus the floating context menu and toasts.

use iced::widget::text_editor::Content;
use iced::widget::{
    Space, button, checkbox, column, container, mouse_area, row, rule, text, text_editor,
    text_input,
};
use iced::{Alignment, Color, Element, Font, Length};

use super::vscroll;
use crate::app::{App, ContextAction, Message, ToastAction, ToastKind};
use crate::bridge::AddRequest;
use crate::engine::torrent::TorrentMeta;
use crate::icons::icon;
use crate::model::Category;
use crate::settings::{
    CaptureRule, CloseBehavior, FileManagerChoice, SCHED_LIMIT, SCHED_NORMAL, SCHED_PAUSE,
    Scheduler, Settings, ThemeMode,
};
use crate::theme::{BtnVariant, Colors, alpha, btn_style, input_style, plain_bg};
use crate::util;

// ------------------------------------------------------------------ helpers

pub fn ui_font(bold: bool) -> Font {
    Font {
        // Globally configured family (Settings ▸ Interface ▸ Font);
        // leaks once per change inside theme::set_font_family.
        family: iced::font::Family::Name(crate::theme::font_family()),
        weight: if bold {
            iced::font::Weight::Bold
        } else {
            iced::font::Weight::Normal
        },
        ..Default::default()
    }
}

pub fn txt(s: impl Into<String>, size: f32, color: Color) -> Element<'static, Message> {
    text(s.into())
        .size(crate::theme::scaled(size))
        .font(ui_font(false))
        .color(color)
        .into()
}

pub fn txtb(s: impl Into<String>, size: f32, color: Color) -> Element<'static, Message> {
    text(s.into())
        .size(crate::theme::scaled(size))
        .font(ui_font(true))
        .color(color)
        .into()
}

pub fn txt_dim(s: impl Into<String>, size: f32, c: Colors) -> Element<'static, Message> {
    txt(s, size, c.text_dim)
}

pub fn hr<'a>(c: Colors) -> Element<'a, Message> {
    rule::horizontal(1.0)
        .style(move |_t: &iced::Theme| rule::Style {
            color: c.border,
            radius: Default::default(),
            fill_mode: rule::FillMode::Full,
            snap: true,
        })
        .into()
}

pub fn vr<'a>(c: Colors) -> Element<'a, Message> {
    rule::vertical(1.0)
        .style(move |_t: &iced::Theme| rule::Style {
            color: c.border,
            radius: Default::default(),
            fill_mode: rule::FillMode::Full,
            snap: true,
        })
        .into()
}

pub fn input<'a>(
    placeholder: &str,
    value: &str,
    colors: Colors,
) -> text_input::TextInput<'a, Message> {
    text_input(placeholder, value)
        .style(input_style(colors))
        .font(ui_font(false))
        .padding([7, 10])
        .size(crate::theme::scaled(13.5))
}

pub fn label<'a>(s: &str, c: Colors) -> Element<'a, Message> {
    txt(s.to_string(), 12.5, c.text_dim).into()
}

/// Themed checkbox (the Iced default renders a stark white box on dark
/// surfaces).
pub fn cbox<'a>(
    value: bool,
    c: Colors,
    on_toggle: impl Fn(bool) -> Message + 'a,
) -> Element<'a, Message> {
    checkbox(value)
        .on_toggle(on_toggle)
        .style(move |_t: &iced::Theme, _s| checkbox::Style {
            background: if value {
                iced::Background::Color(c.accent)
            } else {
                iced::Background::Color(c.input_bg)
            },
            border: iced::Border {
                color: if value { c.accent } else { alpha(c.text, 0.35) },
                width: 1.0,
                radius: 6.0.into(),
            },
            text_color: Some(c.text),
            icon_color: iced::Color::WHITE,
        })
        .into()
}

pub fn chip<'a>(text_s: &str, active: bool, c: Colors, msg: Message) -> Element<'a, Message> {
    let style = move |_t: &iced::Theme, status: button::Status| {
        let mut s = btn_style(
            c,
            if active {
                BtnVariant::Primary
            } else {
                BtnVariant::Ghost
            },
        )(_t, status);
        s.border.radius = 999.0.into();
        s
    };
    button(txt(
        text_s.to_string(),
        12.0,
        if active {
            crate::theme::c(0xFF, 0xFF, 0xFF, 1.0)
        } else {
            c.text_dim
        },
    ))
    .on_press(msg)
    .style(style)
    .padding([5, 12])
    .into()
}

pub fn toggle_row<'a>(
    title: &str,
    desc: &str,
    value: bool,
    c: Colors,
    field: &'static str,
) -> Element<'a, Message> {
    row![
        checkbox(value)
            .on_toggle(move |v| Message::FormToggle(field, v))
            .style(move |_t, _s| checkbox::Style {
                background: if value {
                    iced::Background::Color(c.accent)
                } else {
                    iced::Background::Color(c.input_bg)
                },
                border: iced::Border {
                    color: if value { c.accent } else { alpha(c.text, 0.35) },
                    width: 1.0,
                    radius: 6.0.into()
                },
                text_color: Some(c.text),
                icon_color: iced::Color::WHITE,
            }),
        column![
            txtb(title.to_string(), 13.0, c.text),
            txt_dim(desc.to_string(), 12.5, c)
        ]
        .spacing(1),
    ]
    .spacing(10)
    .align_y(Alignment::Center)
    .into()
}

pub fn btn_primary<'a>(label_s: &str, c: Colors, msg: Message) -> Element<'a, Message> {
    button(txt(
        label_s.to_string(),
        13.0,
        crate::theme::c(0xFF, 0xFF, 0xFF, 1.0),
    ))
    .on_press(msg)
    .style(btn_style(c, BtnVariant::Primary))
    .padding([8, 18])
    .into()
}

pub fn btn_ghost<'a>(label_s: &str, c: Colors, msg: Message) -> Element<'a, Message> {
    button(txt(label_s.to_string(), 13.0, c.text))
        .on_press(msg)
        .style(btn_style(c, BtnVariant::Ghost))
        .padding([8, 16])
        .into()
}

fn section<'a>(title: &str, c: Colors) -> Element<'a, Message> {
    column![txtb(title.to_string(), 13.5, c.text), hr(c),]
        .spacing(8)
        .into()
}

/// Vertical drag divider for resizable sidebar/settings-nav.
/// `target` is "sidebar" or "settingsnav" (see App::on_mouse_moved
/// resize handling in app.rs).
pub fn resize_divider<'a>(c: Colors, target: &'static str) -> Element<'a, Message> {
    // A hairline line centred inside a 7px grab strip — the old solid
    // 7px fill used alpha() on an already-translucent border and
    // rendered as a glaring white bar.
    mouse_area(
        container(
            container(Space::new().width(1.0).height(Length::Fill)).style(plain_bg(c.border)),
        )
        .width(Length::Fixed(7.0))
        .height(Length::Fill)
        .align_x(Alignment::Center),
    )
    .on_press(Message::SidebarResizePress(target))
    .into()
}

fn modal_shell<'a>(
    app: &'a App,
    content: impl Into<Element<'a, Message>>,
    width: f32,
) -> Element<'a, Message> {
    let c = app.colors();
    let e = app.modal_entrance();
    let grow = (1.0 - e) * 26.0;
    // Draggable dialogs: the grip strip on top drags the whole
    // panel (offset applied via asymmetric padding around the
    // centered container). Width clamps to the window so dialogs
    // never overflow small windows.
    let (ox, oy) = app.modal_offset;
    let eff_width = width.min((app.window_size.0 - 24.0).max(280.0));
    let drag_strip = mouse_area(
        container(row![
            Space::new().width(Length::Fill),
            icon("grip", 15.0, c.text_faint),
            Space::new().width(Length::Fill)
        ])
        .height(18.0)
        .align_y(Alignment::Center)
        .width(Length::Fill),
    )
    .on_press(Message::ModalDragPress);
    container(
        container(column![drag_strip, content.into()].spacing(6))
            .width(Length::Fixed(eff_width))
            .style(move |_t: &iced::Theme| container::Style {
                background: Some(iced::Background::Color(c.panel_raised)),
                border: iced::Border {
                    color: c.border,
                    width: 1.0,
                    radius: 16.0.into(),
                },
                shadow: iced::Shadow {
                    color: alpha(crate::theme::c(0, 0, 0, 1.0), 0.45 * e),
                    offset: iced::Vector::new(0.0, 18.0),
                    blur_radius: 50.0,
                },
                ..Default::default()
            })
            .padding(20),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .padding(iced::Padding {
        top: (grow + 18.0 + oy).max(0.0),
        right: (grow + 26.0 - ox).max(0.0),
        bottom: (grow + 18.0 - oy).max(0.0),
        left: (grow + 26.0 + ox).max(0.0),
    })
    .align_x(Alignment::Center)
    .align_y(Alignment::Center)
    .into()
}

// ------------------------------------------------------------------ state

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AddTab {
    Url,
    Torrent,
    Batch,
    Site,
    Import,
}

#[derive(Debug, Clone)]
pub struct TorrentFileRow {
    pub idx: usize,
    pub path: String,
    pub size: u64,
    pub selected: bool,
}

#[derive(Debug, Clone)]
pub struct SiteLink {
    pub url: String,
    pub selected: bool,
}

#[derive(Debug, Clone)]
pub struct ImportEntry {
    pub url: String,
    pub title: String,
    pub filename: String,
    pub size: u64,
    pub checksum: Option<(String, String)>,
    pub mirrors: Vec<String>,
    pub selected: bool,
}

pub struct AddState {
    pub tab: AddTab,
    pub url_editor: Content,
    pub filename: String,
    pub folder: String,
    pub category: String,
    pub tags: String,
    pub comment: String,
    pub mirrors_editor: Content,
    pub advanced_open: bool,
    pub connections: String,
    pub speed_limit: String,
    pub priority: i32,
    pub username: String,
    pub password: String,
    pub user_agent: String,
    pub referer: String,
    pub cookies: String,
    pub headers: String,
    pub checksum_algo: String,
    pub checksum_value: String,
    pub auto_start: bool,
    pub probing: bool,
    pub probe_summary: String,
    // torrent tab
    pub torrent_path: String,
    pub magnet: String,
    pub torrent_name: String,
    pub torrent_meta: Option<TorrentMeta>,
    pub torrent_files: Vec<TorrentFileRow>,
    pub torrent_error: String,
    pub torrent_busy: bool,
    pub torrent_info_bytes: Option<Vec<u8>>,
    pub torrent_hash: String,
    // batch tab
    pub batch_editor: Content,
    // site tab
    pub site_url: String,
    pub site_filter: String,
    pub site_links: Vec<SiteLink>,
    pub site_loading: bool,
    pub site_error: String,
    // import tab
    pub import_path: String,
    pub import_entries: Vec<ImportEntry>,
    pub import_error: String,
    pub import_kind: String,
}

impl AddState {
    pub fn new(settings: &Settings, preset_folder: Option<&str>) -> Self {
        AddState {
            tab: AddTab::Url,
            url_editor: Content::new(),
            filename: String::new(),
            folder: preset_folder
                .map(|s| s.to_string())
                .unwrap_or_else(|| settings.default_folder.clone()),
            category: String::new(),
            tags: String::new(),
            comment: String::new(),
            mirrors_editor: Content::new(),
            advanced_open: false,
            connections: String::new(),
            speed_limit: String::new(),
            priority: 0,
            username: String::new(),
            password: String::new(),
            user_agent: String::new(),
            referer: String::new(),
            cookies: String::new(),
            headers: String::new(),
            checksum_algo: "sha256".to_string(),
            checksum_value: String::new(),
            auto_start: settings.auto_start,
            probing: false,
            probe_summary: String::new(),
            torrent_path: String::new(),
            magnet: String::new(),
            torrent_name: String::new(),
            torrent_meta: None,
            torrent_files: Vec::new(),
            torrent_error: String::new(),
            torrent_busy: false,
            torrent_info_bytes: None,
            torrent_hash: String::new(),
            batch_editor: Content::new(),
            site_url: String::new(),
            site_filter: String::new(),
            site_links: Vec::new(),
            site_loading: false,
            site_error: String::new(),
            import_path: String::new(),
            import_entries: Vec::new(),
            import_error: String::new(),
            import_kind: String::new(),
        }
    }

    pub fn to_add_request(&self, url: &str, single: bool) -> AddRequest {
        AddRequest {
            url: url.to_string(),
            filename: if single {
                self.filename.clone()
            } else {
                String::new()
            },
            folder: self.folder.clone(),
            category: self.category.clone(),
            tags: self
                .tags
                .split(',')
                .map(|t| t.trim().to_string())
                .filter(|t| !t.is_empty())
                .collect(),
            comment: self.comment.clone(),
            mirrors: {
                let text = self.mirrors_editor.text();
                text.lines()
                    .map(|l| l.trim().to_string())
                    .filter(|l| !l.is_empty())
                    .collect()
            },
            auto_start: self.auto_start,
            connections: self.connections.trim().parse().unwrap_or(0),
            speed_limit: crate::util::parse_rate(self.speed_limit.trim())
                .map(|f| f as u64)
                .unwrap_or(0),
            priority: self.priority,
            username: self.username.clone(),
            password: self.password.clone(),
            user_agent: self.user_agent.clone(),
            referer: self.referer.clone(),
            cookies: self.cookies.clone(),
            extra_headers: self.headers.clone(),
            checksum: if self.checksum_value.trim().is_empty() {
                None
            } else {
                Some((
                    self.checksum_algo.clone(),
                    self.checksum_value.trim().to_string(),
                ))
            },
            magnet: if crate::engine::parse::looks_like_magnet(url) {
                url.to_string()
            } else {
                String::new()
            },
            torrent_file: String::new(),
            size: 0,
            explicit: true,
            source: "gui".to_string(),
            force_ytdlp: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsPage {
    General,
    Downloads,
    Network,
    Interface,
    BitTorrent,
    BrowserPane,
    Scheduler,
    Categories,
    Converters,
    Advanced,
}

impl SettingsPage {
    pub fn all() -> [SettingsPage; 10] {
        use SettingsPage::*;
        [
            General,
            Downloads,
            Network,
            Interface,
            BitTorrent,
            BrowserPane,
            Scheduler,
            Categories,
            Converters,
            Advanced,
        ]
    }
    pub fn label(&self) -> &'static str {
        use SettingsPage::*;
        match self {
            General => "General",
            Downloads => "Downloads",
            Network => "Network",
            Interface => "Interface",
            BitTorrent => "BitTorrent",
            BrowserPane => "Capture & Browser",
            Scheduler => "Scheduler",
            Categories => "Categories",
            Converters => "Converters",
            Advanced => "Advanced",
        }
    }
    pub fn icon(&self) -> &'static str {
        use SettingsPage::*;
        match self {
            General => "gear",
            Downloads => "download",
            Network => "globe",
            Interface => "eye",
            BitTorrent => "magnet",
            BrowserPane => "pane",
            Scheduler => "calendar",
            Categories => "tag",
            Converters => "shuffle",
            Advanced => "list",
        }
    }
}

pub struct SettingsForm {
    pub page: SettingsPage,
    pub folder: String,
    pub simultaneous: String,
    pub connections: String,
    pub chunk_mb: String,
    pub global_down: String,
    pub global_up: String,
    pub user_agent: String,
    pub proxy_url: String,
    pub retries: String,
    pub bridge_port: String,
    pub pane_exe: String,
    pub zoom: String,
    pub language: String,
    pub bt_port: String,
    pub bt_peers: String,
    pub seed_ratio: String,
    pub seed_minutes: String,
    pub mp3_bitrate: String,
    pub sched_limit: String,
    pub sched_upload: String,
    pub start_with_windows: bool,
    pub close_to_tray: bool,
    pub minimize_to_tray: bool,
    pub show_tray_icon: bool,
    pub check_updates: bool,
    pub confirm_delete: bool,
    pub notify_on_complete: bool,
    pub sound_on_complete: bool,
    pub auto_category_folder: bool,
    pub auto_start: bool,
    pub auto_rename_conflicts: bool,
    pub resume_on_startup: bool,
    pub verify_checksums: bool,
    pub yt_dlp_enabled: bool,
    pub proxy_enabled: bool,
    pub use_system_proxy: bool,
    pub ignore_tls_errors: bool,
    pub monitor_clipboard: bool,
    pub clipboard_prompt: bool,
    pub bridge_enabled: bool,
    pub browser_integration: bool,
    pub compact_view: bool,
    pub show_bottom_panel: bool,
    pub reduce_motion: bool,
    pub group_by_category: bool,
    pub animations: bool,
    pub bt_enabled: bool,
    pub bt_dht: bool,
    pub bt_persistent_trackers: bool,
    pub scheduler_enabled: bool,
    pub mp3_convert: bool,
    pub mp4_convert: bool,
    pub convert_folder_only: bool,
    pub meta_clear_on_complete: bool,
    pub debug_log: bool,
    pub theme: ThemeMode,
    pub file_manager: FileManagerChoice,
    pub delete_action: u8,
    pub visible_columns: Vec<String>,
    pub scheduler: Scheduler,
    pub sched_brush: u8,
    pub categories: Vec<Category>,
    pub cat_selected: Option<usize>,
    pub close_behavior: CloseBehavior,
    pub update_url: String,
    pub show_sidebar: bool,
    pub sidebar_mode: u8,
    pub settings_nav_width: f32,
    pub theme_preset: String,
    pub custom_accent: String,
    pub custom_bg: String,
    pub font_family: String,
    pub font_scale: f32,
    // Capture rules (Settings > Capture & Browser)
    pub capture_enabled: bool,
    pub capture_rules: Vec<CaptureRule>,
    pub rule_selected: Option<usize>,
    pub rule_site: String,
    pub rule_min: String,
    pub rule_max: String,
    pub rule_ext: String,
    pub rule_folder: String,
    pub rule_category: String,
    pub rule_tags: String,
    pub rule_connections: String,
    pub rule_speed: String,
    pub rule_auto_start: bool,
    pub rule_enabled: bool,
}

impl SettingsForm {
    pub fn from_settings(s: &Settings) -> Self {
        SettingsForm {
            page: SettingsPage::General,
            folder: s.default_folder.clone(),
            simultaneous: s.simultaneous_downloads.to_string(),
            connections: s.max_connections.to_string(),
            chunk_mb: s.chunk_size_mb.to_string(),
            global_down: util::format_rate_input(s.global_speed_limit),
            global_up: util::format_rate_input(s.global_upload_limit),
            user_agent: s.user_agent.clone(),
            proxy_url: s.proxy_url.clone(),
            retries: s.retries.to_string(),
            bridge_port: s.bridge_port.to_string(),
            pane_exe: s.pane_exe.clone(),
            zoom: format!("{:.0}", s.zoom * 100.0),
            language: s.language.clone(),
            bt_port: s.bt_listen_port.to_string(),
            bt_peers: s.bt_max_peers.to_string(),
            seed_ratio: s.bt_seed_ratio.to_string(),
            seed_minutes: s.bt_seed_minutes.to_string(),
            mp3_bitrate: s.mp3_bitrate_kbps.to_string(),
            sched_limit: util::format_rate_input(s.scheduler.limit_bps),
            sched_upload: util::format_rate_input(s.scheduler.upload_limit_bps),
            start_with_windows: s.start_with_windows,
            close_to_tray: s.close_to_tray,
            minimize_to_tray: s.minimize_to_tray,
            show_tray_icon: s.show_tray_icon,
            check_updates: s.check_updates,
            confirm_delete: s.confirm_delete,
            notify_on_complete: s.notify_on_complete,
            sound_on_complete: s.sound_on_complete,
            auto_category_folder: s.auto_category_folder,
            auto_start: s.auto_start,
            auto_rename_conflicts: s.auto_rename_conflicts,
            resume_on_startup: s.resume_on_startup,
            verify_checksums: s.verify_checksums,
            yt_dlp_enabled: s.yt_dlp_enabled,
            proxy_enabled: s.proxy_enabled,
            use_system_proxy: s.use_system_proxy,
            ignore_tls_errors: s.ignore_tls_errors,
            monitor_clipboard: s.monitor_clipboard,
            clipboard_prompt: s.clipboard_prompt,
            bridge_enabled: s.bridge_enabled,
            browser_integration: s.browser_integration,
            compact_view: s.compact_view,
            show_bottom_panel: s.show_bottom_panel,
            reduce_motion: s.reduce_motion,
            group_by_category: s.group_by_category,
            animations: s.animations,
            bt_enabled: s.bt_enabled,
            bt_dht: s.bt_dht,
            bt_persistent_trackers: s.bt_persistent_trackers,
            scheduler_enabled: s.scheduler.enabled,
            mp3_convert: s.mp3_convert,
            mp4_convert: s.mp4_convert,
            convert_folder_only: s.convert_folder_only,
            meta_clear_on_complete: s.meta_clear_on_complete,
            debug_log: s.debug_log,
            theme: s.theme,
            file_manager: s.file_manager,
            delete_action: s.delete_action,
            visible_columns: s
                .visible_columns
                .split(',')
                .map(|x| x.trim().to_string())
                .collect(),
            scheduler: s.scheduler.clone(),
            sched_brush: SCHED_NORMAL,
            categories: s.categories.clone(),
            cat_selected: None,
            close_behavior: s.close_behavior,
            update_url: s.update_url.clone(),
            show_sidebar: s.show_sidebar,
            sidebar_mode: s.sidebar_mode,
            settings_nav_width: s.settings_nav_width,
            theme_preset: s.theme_preset.clone(),
            custom_accent: s.custom_accent.clone(),
            custom_bg: s.custom_bg.clone(),
            font_family: s.font_family.clone(),
            font_scale: s.font_scale,
            capture_enabled: s.capture_enabled,
            capture_rules: s.capture_rules.clone(),
            rule_selected: None,
            rule_site: String::new(),
            rule_min: String::new(),
            rule_max: String::new(),
            rule_ext: String::new(),
            rule_folder: String::new(),
            rule_category: String::new(),
            rule_tags: String::new(),
            rule_connections: String::new(),
            rule_speed: String::new(),
            rule_auto_start: true,
            rule_enabled: true,
        }
    }

    /// Build a CaptureRule from the editor draft fields.
    pub fn draft_rule(&self) -> CaptureRule {
        CaptureRule {
            enabled: self.rule_enabled,
            name: String::new(),
            site: self.rule_site.trim().to_string(),
            min_size_mb: crate::util::parse_size_mib(&self.rule_min).unwrap_or(0.0),
            max_size_mb: crate::util::parse_size_mib(&self.rule_max).unwrap_or(0.0),
            extensions: self.rule_ext.trim().to_string(),
            folder: self.rule_folder.trim().to_string(),
            category: self.rule_category.trim().to_string(),
            tags: self.rule_tags.trim().to_string(),
            connections: self.rule_connections.trim().parse().unwrap_or(0),
            speed_limit_bps: crate::util::parse_rate(&self.rule_speed)
                .map(|f| f as u64)
                .unwrap_or(0),
            auto_start: self.rule_auto_start,
        }
    }

    /// Load a stored rule into the editor draft.
    pub fn load_rule_draft(&mut self, idx: usize) {
        if let Some(r) = self.capture_rules.get(idx).cloned() {
            self.rule_selected = Some(idx);
            self.rule_site = r.site.clone();
            self.rule_min = crate::util::format_size_mib(r.min_size_mb);
            self.rule_max = crate::util::format_size_mib(r.max_size_mb);
            self.rule_ext = r.extensions.clone();
            self.rule_folder = r.folder.clone();
            self.rule_category = r.category.clone();
            self.rule_tags = r.tags.clone();
            self.rule_connections = if r.connections == 0 {
                String::new()
            } else {
                r.connections.to_string()
            };
            self.rule_speed = crate::util::format_rate_input(r.speed_limit_bps);
            self.rule_auto_start = r.auto_start;
            self.rule_enabled = r.enabled;
        }
    }

    pub fn clear_rule_draft(&mut self) {
        self.rule_selected = None;
        self.rule_site.clear();
        self.rule_min.clear();
        self.rule_max.clear();
        self.rule_ext.clear();
        self.rule_folder.clear();
        self.rule_category.clear();
        self.rule_tags.clear();
        self.rule_connections.clear();
        self.rule_speed.clear();
        self.rule_auto_start = true;
        self.rule_enabled = true;
    }

    pub fn apply(&self, s: &mut Settings) {
        let num = |text: &str, fallback: u64| -> u64 { text.trim().parse().unwrap_or(fallback) };
        s.default_folder = self.folder.clone();
        s.simultaneous_downloads =
            num(&self.simultaneous, s.simultaneous_downloads as u64).clamp(1, 64) as usize;
        s.max_connections = num(&self.connections, s.max_connections as u64).clamp(1, 64) as usize;
        s.chunk_size_mb = num(&self.chunk_mb, s.chunk_size_mb).clamp(1, 64);
        s.global_speed_limit = util::parse_rate(&self.global_down)
            .map(|f| f as u64)
            .unwrap_or(0);
        s.global_upload_limit = util::parse_rate(&self.global_up)
            .map(|f| f as u64)
            .unwrap_or(0);
        s.user_agent = self.user_agent.clone();
        s.proxy_url = self.proxy_url.clone();
        s.retries = num(&self.retries, s.retries as u64) as u32;
        let bp = num(&self.bridge_port, s.bridge_port as u64);
        s.bridge_port = if bp == 0 { s.bridge_port } else { bp as u16 };
        s.pane_exe = self.pane_exe.clone();
        s.zoom = (num(&self.zoom, (s.zoom * 100.0) as u64) as f32 / 100.0).clamp(0.7, 1.6);
        s.language = self.language.clone();
        s.bt_listen_port = num(&self.bt_port, s.bt_listen_port as u64) as u16;
        s.bt_max_peers = num(&self.bt_peers, s.bt_max_peers as u64) as usize;
        s.bt_seed_ratio = self.seed_ratio.trim().parse().unwrap_or(s.bt_seed_ratio);
        s.bt_seed_minutes = num(&self.seed_minutes, s.bt_seed_minutes);
        s.mp3_bitrate_kbps = num(&self.mp3_bitrate, s.mp3_bitrate_kbps as u64) as u32;
        s.start_with_windows = self.start_with_windows;
        s.close_to_tray = self.close_to_tray;
        s.minimize_to_tray = self.minimize_to_tray;
        s.show_tray_icon = self.show_tray_icon;
        s.check_updates = self.check_updates;
        s.confirm_delete = self.confirm_delete;
        s.notify_on_complete = self.notify_on_complete;
        s.sound_on_complete = self.sound_on_complete;
        s.auto_category_folder = self.auto_category_folder;
        s.auto_start = self.auto_start;
        s.auto_rename_conflicts = self.auto_rename_conflicts;
        s.resume_on_startup = self.resume_on_startup;
        s.verify_checksums = self.verify_checksums;
        s.yt_dlp_enabled = self.yt_dlp_enabled;
        s.proxy_enabled = self.proxy_enabled;
        s.use_system_proxy = self.use_system_proxy;
        s.ignore_tls_errors = self.ignore_tls_errors;
        s.monitor_clipboard = self.monitor_clipboard;
        s.clipboard_prompt = self.clipboard_prompt;
        s.bridge_enabled = self.bridge_enabled;
        s.browser_integration = self.browser_integration;
        s.compact_view = self.compact_view;
        s.show_bottom_panel = self.show_bottom_panel;
        s.reduce_motion = self.reduce_motion;
        s.group_by_category = self.group_by_category;
        s.animations = self.animations;
        s.bt_enabled = self.bt_enabled;
        s.bt_dht = self.bt_dht;
        s.bt_persistent_trackers = self.bt_persistent_trackers;
        s.mp3_convert = self.mp3_convert;
        s.mp4_convert = self.mp4_convert;
        s.convert_folder_only = self.convert_folder_only;
        s.meta_clear_on_complete = self.meta_clear_on_complete;
        s.debug_log = self.debug_log;
        s.theme = self.theme;
        s.file_manager = self.file_manager;
        s.delete_action = self.delete_action.min(2);
        let cols: Vec<&str> = self.visible_columns.iter().map(|x| x.as_str()).collect();
        if !cols.is_empty() {
            s.visible_columns = cols.join(",");
        }
        let mut sched = self.scheduler.clone();
        sched.enabled = self.scheduler_enabled;
        sched.limit_bps = util::parse_rate(&self.sched_limit)
            .map(|f| f as u64)
            .unwrap_or(0);
        sched.upload_limit_bps = util::parse_rate(&self.sched_upload)
            .map(|f| f as u64)
            .unwrap_or(0);
        s.scheduler = sched;
        s.categories = self.categories.clone();
        s.close_behavior = self.close_behavior;
        s.close_to_tray = self.close_behavior != CloseBehavior::AlwaysExit;
        s.update_url = self.update_url.trim().to_string();
        s.sidebar_mode = self.sidebar_mode.min(2);
        s.settings_nav_width = self.settings_nav_width.clamp(140.0, 300.0);
        s.show_sidebar = self.sidebar_mode != 0;
        s.theme_preset = self.theme_preset.clone();
        if s.theme_preset.is_empty() {
            s.theme = ThemeMode::System;
        }
        s.custom_accent = self.custom_accent.trim().to_string();
        s.custom_bg = self.custom_bg.trim().to_string();
        s.font_family = self.font_family.trim().to_string();
        s.font_scale = self.font_scale.clamp(0.8, 1.6);
        s.capture_enabled = self.capture_enabled;
        // Commit the rule draft: update the selected rule, or append
        // a new one if something was typed without pressing Add.
        let mut rules = self.capture_rules.clone();
        let draft = self.draft_rule();
        let draft_blank = draft.site.trim().is_empty()
            && draft.min_size_mb == 0.0
            && draft.max_size_mb == 0.0
            && draft.extensions.trim().is_empty()
            && draft.folder.trim().is_empty();
        if let Some(idx) = self.rule_selected {
            if idx < rules.len() && !draft_blank {
                rules[idx] = draft.clone();
            }
        } else if !draft_blank {
            rules.push(draft);
        }
        s.capture_rules = rules;
    }
}

// ------------------------------------------------------------------ Add modal

pub fn add_modal<'a>(app: &'a App) -> Element<'a, Message> {
    let c = app.colors();
    let st = &app.add_state;
    // header tabs
    let tab_btn = |label_s: &str, tab: AddTab, ic: &'static str| -> Element<'a, Message> {
        let active = st.tab == tab;
        button(
            row![
                icon(
                    ic,
                    15.0,
                    if active {
                        crate::theme::c(0xFF, 0xFF, 0xFF, 1.0)
                    } else {
                        c.text_dim
                    }
                ),
                txt(
                    label_s.to_string(),
                    12.5,
                    if active {
                        crate::theme::c(0xFF, 0xFF, 0xFF, 1.0)
                    } else {
                        c.text_dim
                    }
                )
            ]
            .spacing(6)
            .align_y(Alignment::Center),
        )
        .on_press(Message::AddTabSelected(tab))
        .style(btn_style(
            c,
            if active {
                BtnVariant::Primary
            } else {
                BtnVariant::Ghost
            },
        ))
        .padding([6, 12])
        .into()
    };
    let header = row![
        txtb("Add download", 17.0, c.text),
        Space::new().width(Length::Fill),
        tab_btn("URL", AddTab::Url, "link"),
        tab_btn("Torrent", AddTab::Torrent, "magnet"),
        tab_btn("Batch", AddTab::Batch, "list"),
        tab_btn("Site", AddTab::Site, "globe"),
        tab_btn("Import", AddTab::Import, "folder_open"),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    let body_raw: Element<'a, Message> = match st.tab {
        AddTab::Url => url_tab(app, c),
        AddTab::Torrent => torrent_tab(app, c),
        AddTab::Batch => batch_tab(app, c),
        AddTab::Site => site_tab(app, c),
        AddTab::Import => import_tab(app, c),
    };
    // Keep the dialog inside small windows and when Advanced options
    // are expanded: only wrap in a scrollable when it would overflow.
    let available = (app.window_size.1 - 250.0).max(200.0);
    let natural = match st.tab {
        AddTab::Url => {
            if st.advanced_open {
                600.0
            } else {
                365.0
            }
        }
        AddTab::Torrent | AddTab::Batch => {
            if st.advanced_open {
                620.0
            } else {
                410.0
            }
        }
        AddTab::Site | AddTab::Import => 450.0,
    };
    let body: Element<'a, Message> = if natural > available {
        vscroll(body_raw)
            .style(crate::theme::scrollable_style(c))
            .height(Length::Fixed(available))
            .into()
    } else {
        body_raw
    };

    let footer = {
        let (primary_label, primary_msg) = match st.tab {
            AddTab::Url => (
                if st.auto_start {
                    "Download now"
                } else {
                    "Add to list"
                },
                Message::AddDownloadClicked,
            ),
            AddTab::Torrent => ("Download torrent", Message::TorrentDownloadClicked),
            AddTab::Batch => ("Download all", Message::BatchDownloadClicked),
            AddTab::Site => ("Download selected", Message::SiteDownloadClicked),
            AddTab::Import => ("Download selected", Message::ImportDownloadClicked),
        };
        row![
            txt_dim("Esc to cancel", 12.5, c),
            Space::new().width(Length::Fill),
            btn_ghost("Cancel", c, Message::CloseModal),
            btn_primary(primary_label, c, primary_msg),
        ]
        .spacing(10)
        .align_y(Alignment::Center)
    };

    modal_shell(app, column![header, body, footer].spacing(14), 760.0)
}

fn folder_row<'a>(app: &'a App, c: Colors) -> Element<'a, Message> {
    let st = &app.add_state;
    column![
        label("Destination folder", c),
        row![
            container(mouse_area(input("C:\\Users\\you\\Downloads", &st.folder, c).on_input(Message::AddFolderChanged)).on_right_press(Message::OpenTextMenu("folder")))
                .width(Length::Fill),
            button(icon("folder", 16.0, c.text_dim))
                .on_press(Message::AddBrowseFolder)
                .style(btn_style(c, BtnVariant::Ghost))
                .padding([7, 10]),
            button(icon("pane", 16.0, c.accent))
                .on_press(Message::AddBrowseInPane)
                .style(btn_style(c, BtnVariant::Ghost))
                .padding([7, 10]),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
        txt_dim("Folder button picks with a dialog; the Pane button opens the folder in Pane so you can navigate there first.", 12.0, c),
    ]
    .spacing(5)
    .into()
}

fn category_chips<'a>(app: &'a App, c: Colors) -> Element<'a, Message> {
    let st = &app.add_state;
    let mut chips: Vec<Element<'a, Message>> = vec![chip(
        "Auto",
        st.category.is_empty(),
        c,
        Message::AddCategorySelected(String::new()),
    )];
    for cat in &app.settings.categories {
        let active = st.category == cat.name;
        chips.push(chip(
            &cat.name,
            active,
            c,
            Message::AddCategorySelected(cat.name.clone()),
        ));
    }
    column![label("Category", c), row(chips).spacing(6).wrap(),]
        .spacing(5)
        .into()
}

fn common_fields<'a>(app: &'a App, c: Colors, with_filename: bool) -> Element<'a, Message> {
    let st = &app.add_state;
    let mut col = column![folder_row(app, c), category_chips(app, c)];
    if with_filename {
        col = col.push(
            column![
                label("Filename (empty = auto)", c),
                mouse_area(
                    input("auto-detected name", &st.filename, c)
                        .on_input(Message::AddFilenameChanged)
                )
                .on_right_press(Message::OpenTextMenu("filename")),
            ]
            .spacing(5),
        );
    }
    col = col.push(
        row![
            column![
                label("Tags (comma separated)", c),
                mouse_area(
                    input("video, important", &st.tags, c).on_input(Message::AddTagsChanged)
                )
                .on_right_press(Message::OpenTextMenu("tags"))
            ]
            .spacing(5)
            .width(Length::Fill),
            column![
                label("Comment", c),
                mouse_area(input("", &st.comment, c).on_input(Message::AddCommentChanged))
                    .on_right_press(Message::OpenTextMenu("comment"))
            ]
            .spacing(5)
            .width(Length::Fill),
        ]
        .spacing(10),
    );
    col.spacing(10).into()
}

fn advanced_block<'a>(app: &'a App, c: Colors) -> Element<'a, Message> {
    let st = &app.add_state;
    if !st.advanced_open {
        return button(
            row![
                icon("chev_right", 14.0, c.text_dim),
                txt("Advanced options", 12.5, c.text_dim)
            ]
            .spacing(6)
            .align_y(Alignment::Center),
        )
        .on_press(Message::AddAdvancedToggled)
        .style(btn_style(c, BtnVariant::Ghost))
        .padding([4, 6])
        .into();
    }
    let prio = row![
        txt_dim("Priority:", 12.0, c),
        chip("Low", st.priority < 0, c, Message::AddPrioritySelected(-1)),
        chip(
            "Normal",
            st.priority == 0,
            c,
            Message::AddPrioritySelected(0)
        ),
        chip("High", st.priority > 0, c, Message::AddPrioritySelected(1)),
    ]
    .spacing(6)
    .align_y(Alignment::Center);
    column![
        button(
            row![
                icon("chev_down", 14.0, c.text_dim),
                txt("Advanced options", 12.5, c.text_dim)
            ]
            .spacing(6)
            .align_y(Alignment::Center)
        )
        .on_press(Message::AddAdvancedToggled)
        .style(btn_style(c, BtnVariant::Ghost))
        .padding([4, 6]),
        row![
            column![
                label("Connections (empty = default)", c),
                input("8", &st.connections, c).on_input(Message::AddConnectionsChanged)
            ]
            .spacing(5)
            .width(Length::Fill),
            column![
                label("Speed limit (e.g. 10MiB/s)", c),
                input("", &st.speed_limit, c).on_input(Message::AddSpeedLimitChanged)
            ]
            .spacing(5)
            .width(Length::Fill),
            column![label("Priority", c), prio]
                .spacing(5)
                .width(Length::Fill),
        ]
        .spacing(10),
        label("Mirror URLs (one per line)", c),
        mouse_area(container(
            text_editor(&st.mirrors_editor)
                .font(ui_font(false))
                .on_action(Message::AddMirrorsEdited)
                .style(
                    move |_t: &iced::Theme, _s: text_editor::Status| text_editor::Style {
                        background: iced::Background::Color(c.input_bg),
                        border: iced::Border {
                            color: c.border,
                            width: 1.0,
                            radius: 9.0.into()
                        },
                        placeholder: c.text_faint,
                        value: c.text,
                        selection: alpha(c.accent, 0.35)
                    }
                )
                .height(52.0)
                .padding(8),
        ))
        .on_right_press(Message::OpenTextMenu("mirrors")),
        row![
            column![
                label("Username", c),
                input("", &st.username, c).on_input(Message::AddUsernameChanged)
            ]
            .spacing(5)
            .width(Length::Fill),
            column![
                label("Password", c),
                input("", &st.password, c).on_input(Message::AddPasswordChanged)
            ]
            .spacing(5)
            .width(Length::Fill),
            column![
                label("User-Agent", c),
                input("", &st.user_agent, c).on_input(Message::AddUserAgentChanged)
            ]
            .spacing(5)
            .width(Length::Fill),
        ]
        .spacing(10),
        row![
            column![
                label("Referer", c),
                input("", &st.referer, c).on_input(Message::AddRefererChanged)
            ]
            .spacing(5)
            .width(Length::Fill),
            column![
                label("Cookies", c),
                input("", &st.cookies, c).on_input(Message::AddCookiesChanged)
            ]
            .spacing(5)
            .width(Length::Fill),
        ]
        .spacing(10),
        column![
            label("Extra headers (Name: value, one per line)", c),
            input("X-Custom: value", &st.headers, c).on_input(Message::AddHeadersChanged),
        ]
        .spacing(5),
        row![
            column![
                label("Checksum algorithm", c),
                input("sha256", &st.checksum_algo, c).on_input(Message::AddChecksumAlgoChanged)
            ]
            .spacing(5)
            .width(Length::Fixed(170.0)),
            column![
                label("Expected checksum (optional)", c),
                input("", &st.checksum_value, c).on_input(Message::AddChecksumValueChanged)
            ]
            .spacing(5)
            .width(Length::Fill),
        ]
        .spacing(10),
    ]
    .spacing(8)
    .into()
}

fn url_tab<'a>(app: &'a App, c: Colors) -> Element<'a, Message> {
    let st = &app.add_state;
    column![
        column![
            label("Download link(s) — one per line; right-click or Ctrl+V to paste; magnet:, ftp://, .m3u8 and Metalink URLs are detected", c),
            mouse_area(container(
                text_editor(&st.url_editor)
                    .font(ui_font(false))
                    .placeholder("https://example.com/file.iso")
                    .on_action(Message::AddUrlEdited)
                    .style(move |_t: &iced::Theme, _s: text_editor::Status| text_editor::Style { background: iced::Background::Color(c.input_bg), border: iced::Border { color: c.border, width: 1.0, radius: 9.0.into() }, placeholder: c.text_faint, value: c.text, selection: alpha(c.accent, 0.35) })
                    .height(64.0)
                    .padding(8),
            )).on_right_press(Message::OpenTextMenu("url")),
        ].spacing(5),
        row![
            btn_ghost("Paste", c, Message::AddPasteClicked),
            btn_ghost(if st.probing { "Probing…" } else { "Probe link" }, c, Message::AddProbeClicked),
            if st.probe_summary.is_empty() { txt("", 12.0, c.text_dim) } else { txt(st.probe_summary.clone(), 12.0, c.text_dim) },
            Space::new().width(Length::Fill),
            row![cbox(st.auto_start, c, Message::AddAutoStartToggled), txt("Start immediately", 12.5, c.text)].spacing(7).align_y(Alignment::Center),
        ].spacing(10).align_y(Alignment::Center),
        common_fields(app, c, true),
        advanced_block(app, c),
    ]
    .spacing(10)
    .into()
}

fn torrent_tab<'a>(app: &'a App, c: Colors) -> Element<'a, Message> {
    let st = &app.add_state;
    let mut file_rows: Vec<Element<'a, Message>> = Vec::new();
    if st.torrent_files.is_empty() {
        file_rows.push(
            txt_dim(
                "Parse a .torrent file or paste a magnet link to choose files.",
                12.0,
                c,
            )
            .into(),
        );
    } else {
        for f in &st.torrent_files {
            file_rows.push(
                row![
                    cbox(f.selected, c, move |v| Message::TorrentFileToggled(
                        f.idx, v
                    )),
                    txt(f.path.clone(), 12.5, c.text),
                    Space::new().width(Length::Fill),
                    txt_dim(util::format_bytes(f.size), 12.0, c),
                ]
                .spacing(8)
                .align_y(Alignment::Center)
                .into(),
            );
        }
    }
    column![
        row![
            column![
                label(".torrent file", c),
                input("C:\\path\\file.torrent", &st.torrent_path, c)
                    .on_input(Message::AddTorrentPathChanged)
            ]
            .spacing(5)
            .width(Length::Fill),
            button(txt("Browse…", 12.5, c.text))
                .on_press(Message::TorrentBrowseClicked)
                .style(btn_style(c, BtnVariant::Ghost))
                .padding([8, 12]),
        ]
        .spacing(8)
        .align_y(Alignment::End),
        column![
            label("Or magnet link", c),
            input("magnet:?xt=urn:btih:…", &st.magnet, c).on_input(Message::AddMagnetChanged)
        ]
        .spacing(5),
        row![
            btn_ghost(
                if st.torrent_busy {
                    "Parsing…"
                } else {
                    "Parse"
                },
                c,
                Message::TorrentParseClicked
            ),
            if st.torrent_name.is_empty() {
                txt("", 12.0, c.text_dim)
            } else {
                txtb(st.torrent_name.clone(), 12.5, c.text).into()
            },
            if st.torrent_error.is_empty() {
                txt("", 12.0, c.danger)
            } else {
                txt(st.torrent_error.clone(), 12.0, c.danger).into()
            },
        ]
        .spacing(10)
        .align_y(Alignment::Center),
        vscroll(column(file_rows).spacing(5))
            .style(crate::theme::scrollable_style(c))
            .height(150.0),
        common_fields(app, c, false),
        advanced_block(app, c),
    ]
    .spacing(10)
    .into()
}

fn batch_tab<'a>(app: &'a App, c: Colors) -> Element<'a, Message> {
    let st = &app.add_state;
    column![
        column![
            label("One URL per line (http, https, ftp, magnet:). Blank lines and # comments are ignored.", c),
            mouse_area(container(
                text_editor(&st.batch_editor)
                    .font(ui_font(false))
                    .placeholder("https://example.com/a.iso\nhttps://example.com/b.zip")
                    .on_action(Message::BatchEdited)
                    .style(move |_t: &iced::Theme, _s: text_editor::Status| text_editor::Style { background: iced::Background::Color(c.input_bg), border: iced::Border { color: c.border, width: 1.0, radius: 9.0.into() }, placeholder: c.text_faint, value: c.text, selection: alpha(c.accent, 0.35) })
                    .height(120.0)
                    .padding(8),
            )).on_right_press(Message::OpenTextMenu("batch")),
        ].spacing(5),
        row![
            btn_ghost("Load URLs from file…", c, Message::BatchLoadFileClicked),
            txt_dim("Each link becomes its own download with the settings below.", 12.5, c),
        ].spacing(10).align_y(Alignment::Center),
        common_fields(app, c, false),
        advanced_block(app, c),
    ]
    .spacing(10)
    .into()
}

fn site_tab<'a>(app: &'a App, c: Colors) -> Element<'a, Message> {
    let st = &app.add_state;
    let mut rows: Vec<Element<'a, Message>> = Vec::new();
    let filter = st.site_filter.trim().to_ascii_lowercase();
    let mut shown = 0usize;
    for (i, l) in st.site_links.iter().enumerate() {
        if !filter.is_empty() && !l.url.to_ascii_lowercase().contains(&filter) {
            continue;
        }
        shown += 1;
        if shown > 300 {
            break;
        }
        rows.push(
            row![
                cbox(l.selected, c, move |v| Message::SiteLinkToggled(i, v)),
                txt(l.url.clone(), 12.0, c.text),
            ]
            .spacing(8)
            .align_y(Alignment::Center)
            .into(),
        );
    }
    if rows.is_empty() {
        rows.push(
            txt_dim(
                if st.site_links.is_empty() {
                    "Enter a page URL and probe it — links to files on the page will appear here."
                } else {
                    "No links match the filter."
                },
                12.0,
                c,
            )
            .into(),
        );
    }
    column![
        row![
            column![
                label("Web page URL", c),
                input("https://example.com/downloads/", &st.site_url, c)
                    .on_input(Message::SiteUrlChanged)
            ]
            .spacing(5)
            .width(Length::Fill),
            button(txt(
                if st.site_loading {
                    "Loading…"
                } else {
                    "Probe page"
                },
                12.5,
                c.text
            ))
            .on_press(Message::SiteProbeClicked)
            .style(btn_style(c, BtnVariant::Ghost))
            .padding([8, 12]),
        ]
        .spacing(8)
        .align_y(Alignment::End),
        if st.site_error.is_empty() {
            txt("", 12.0, c.danger)
        } else {
            txt(st.site_error.clone(), 12.0, c.danger).into()
        },
        row![
            column![
                label("Filter (extension or text)", c),
                input(".zip", &st.site_filter, c).on_input(Message::SiteFilterChanged)
            ]
            .spacing(5)
            .width(Length::Fill),
            btn_ghost("Select all shown", c, Message::SiteSelectAllShown),
            btn_ghost("Clear", c, Message::SiteClearSelection),
            txtb(format!("{} links", st.site_links.len()), 12.0, c.text_dim),
        ]
        .spacing(8)
        .align_y(Alignment::End),
        vscroll(column(rows).spacing(4))
            .style(crate::theme::scrollable_style(c))
            .height(150.0),
        common_fields(app, c, false),
    ]
    .spacing(10)
    .into()
}

fn import_tab<'a>(app: &'a App, c: Colors) -> Element<'a, Message> {
    let st = &app.add_state;
    let mut rows: Vec<Element<'a, Message>> = Vec::new();
    if st.import_entries.is_empty() {
        rows.push(txt_dim("Choose a .txt URL list, .m3u playlist, or .metalink/.meta4 file to preview its downloads.", 12.0, c).into());
    } else {
        for (i, e) in st.import_entries.iter().enumerate() {
            rows.push(
                row![
                    cbox(e.selected, c, move |v| Message::ImportEntryToggled(i, v)),
                    column![
                        txt(
                            if e.title.is_empty() {
                                e.filename.clone()
                            } else {
                                e.title.clone()
                            },
                            12.5,
                            c.text,
                        ),
                        txt_dim(
                            format!(
                                "{}{}",
                                e.url,
                                if e.mirrors.is_empty() {
                                    String::new()
                                } else {
                                    format!("  (+{} mirrors)", e.mirrors.len())
                                }
                            ),
                            12.5,
                            c
                        ),
                    ]
                    .spacing(1),
                    Space::new().width(Length::Fill),
                    txt_dim(
                        if e.size > 0 {
                            util::format_bytes(e.size)
                        } else {
                            String::new()
                        },
                        12.0,
                        c
                    ),
                ]
                .spacing(8)
                .align_y(Alignment::Center)
                .into(),
            );
        }
    }
    column![
        row![
            column![
                label("List file", c),
                input(
                    "C:\\path\\links.txt | playlist.m3u | file.meta4",
                    &st.import_path,
                    c
                )
                .on_input(Message::ImportPathChanged)
            ]
            .spacing(5)
            .width(Length::Fill),
            button(txt("Browse…", 12.5, c.text))
                .on_press(Message::ImportBrowseClicked)
                .style(btn_style(c, BtnVariant::Ghost))
                .padding([8, 12]),
        ]
        .spacing(8)
        .align_y(Alignment::End),
        if st.import_kind.is_empty() {
            txt("", 12.0, c.text_dim)
        } else {
            txt_dim(st.import_kind.clone(), 12.0, c).into()
        },
        if st.import_error.is_empty() {
            txt("", 12.0, c.danger)
        } else {
            txt(st.import_error.clone(), 12.0, c.danger).into()
        },
        vscroll(column(rows).spacing(5))
            .style(crate::theme::scrollable_style(c))
            .height(170.0),
        common_fields(app, c, false),
    ]
    .spacing(10)
    .into()
}

// ------------------------------------------------------------------ Settings

pub fn settings_modal<'a>(app: &'a App) -> Element<'a, Message> {
    let c = app.colors();
    let form = &app.settings_form;
    let mut nav_items: Vec<Element<'a, Message>> = Vec::new();
    for page in SettingsPage::all() {
        let active = form.page == page;
        nav_items.push(
            button(
                row![
                    icon(
                        page.icon(),
                        16.0,
                        if active { c.accent } else { c.text_dim }
                    ),
                    txt(
                        page.label().to_string(),
                        13.0,
                        if active { c.text } else { c.text_dim }
                    )
                ]
                .spacing(9)
                .align_y(Alignment::Center),
            )
            .on_press(Message::SettingsPageSelected(page))
            .style(move |_t: &iced::Theme, status: button::Status| {
                let mut s = btn_style(c, BtnVariant::Ghost)(_t, status);
                if active {
                    s.background = Some(iced::Background::Color(c.accent_soft));
                }
                s.border.radius = 10.0.into();
                s
            })
            .padding([8, 12])
            .width(Length::Fill)
            .into(),
        );
    }
    let nav_w = form.settings_nav_width.clamp(140.0, 300.0);
    let nav = vscroll(column(nav_items).spacing(3))
        .style(crate::theme::scrollable_style(c))
        .width(Length::Fixed(nav_w))
        .height(Length::Fill);
    let page_body: Element<'a, Message> = match form.page {
        SettingsPage::General => settings_general(app, c),
        SettingsPage::Downloads => settings_downloads(app, c),
        SettingsPage::Network => settings_network(app, c),
        SettingsPage::Interface => settings_interface(app, c),
        SettingsPage::BitTorrent => settings_bittorrent(app, c),
        SettingsPage::BrowserPane => settings_browser_pane(app, c),
        SettingsPage::Scheduler => settings_scheduler(app, c),
        SettingsPage::Categories => settings_categories(app, c),
        SettingsPage::Converters => settings_converters(app, c),
        SettingsPage::Advanced => settings_advanced(app, c),
    };
    let transition = app.page_transition();
    let content = row![
        column![
            txtb("Settings", 17.0, c.text),
            nav,
            txt_dim("Changes apply on Save.", 12.0, c),
        ]
        .spacing(10)
        .height(Length::Fill),
        resize_divider(c, "settingsnav"),
        container(
            vscroll(container(page_body).padding(iced::Padding {
                top: (1.0 - transition) * 10.0,
                right: 6.0,
                bottom: 6.0,
                left: 6.0
            }))
            .style(crate::theme::scrollable_style(c))
            .height(Length::Fill),
        )
        .width(Length::Fill),
    ]
    .spacing(2)
    .height(Length::Fill);
    let footer = row![
        btn_ghost("Reset defaults", c, Message::ResetSettingsClicked),
        Space::new().width(Length::Fill),
        btn_ghost("Cancel", c, Message::CloseModal),
        btn_primary("Save settings", c, Message::SettingsSaveClicked),
    ]
    .spacing(10)
    .align_y(Alignment::Center);
    modal_shell(app, column![content, footer].spacing(12), 880.0)
}

fn ftext<'a>(
    field: &'static str,
    placeholder: &str,
    value: &str,
    c: Colors,
    width: Length,
) -> Element<'a, Message> {
    container(input(placeholder, value, c).on_input(move |v| Message::FormText(field, v)))
        .width(width)
        .into()
}

fn field_col<'a>(label_s: &str, control: Element<'a, Message>, c: Colors) -> Element<'a, Message> {
    column![label(label_s, c), control].spacing(5).into()
}

pub fn speed_limit_modal<'a>(app: &'a App) -> Element<'a, Message> {
    let c = app.colors();
    let f = &app.settings_form;
    let rate_chip =
        |field: &'static str, label_s: &str, value: &'static str| -> Element<'a, Message> {
            let cur = if field == "global_down" {
                &f.global_down
            } else {
                &f.global_up
            };
            let parse_or_zero = |s: &str| -> f64 {
                if s.trim().is_empty() {
                    0.0
                } else {
                    util::parse_rate(s).unwrap_or(-1.0)
                }
            };
            let active = (parse_or_zero(cur) - parse_or_zero(value)).abs() < 0.5;
            chip(
                label_s,
                active,
                c,
                Message::FormText(field, value.to_string()),
            )
        };
    let sec = |title: &str| column![txtb(title.to_string(), 13.0, c.text), hr(c)].spacing(6);
    let body = column![
        row![
            icon("gauge", 18.0, c.accent),
            txtb("Speed limiter", 17.0, c.text),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
        txt_dim(
            "Applies globally to every active download immediately. Leave a field empty for no limit.",
            12.0,
            c,
        ),
        sec("Download limit"),
        ftext("global_down", "e.g. 1 MiB/s", &f.global_down, c, Length::Fill),
        row![
            rate_chip("global_down", "Unlimited", ""),
            rate_chip("global_down", "256 KiB/s", "256 KiB/s"),
            rate_chip("global_down", "1 MiB/s", "1 MiB/s"),
            rate_chip("global_down", "5 MiB/s", "5 MiB/s"),
            rate_chip("global_down", "10 MiB/s", "10 MiB/s"),
        ]
        .spacing(6)
        .wrap(),
        Space::new().height(2.0),
        sec("Upload limit"),
        ftext("global_up", "e.g. 256 KiB/s", &f.global_up, c, Length::Fill),
        row![
            rate_chip("global_up", "Unlimited", ""),
            rate_chip("global_up", "64 KiB/s", "64 KiB/s"),
            rate_chip("global_up", "256 KiB/s", "256 KiB/s"),
            rate_chip("global_up", "1 MiB/s", "1 MiB/s"),
        ]
        .spacing(6)
        .wrap(),
        Space::new().height(2.0),
        row![
            txt_dim("Current activity", 12.0, c),
            txt(
                format!(
                    "↓ {}   ↑ {}",
                    util::format_speed(app.total_down_display),
                    util::format_speed(app.total_up_display)
                ),
                12.5,
                c.text
            ),
        ]
        .spacing(10)
        .align_y(Alignment::Center),
    ]
    .spacing(9);
    let footer = row![
        Space::new().width(Length::Fill),
        btn_ghost("Cancel", c, Message::CloseModal),
        btn_primary("Apply limit", c, Message::ApplySpeedLimit),
    ]
    .spacing(10)
    .align_y(Alignment::Center);
    modal_shell(app, column![body, footer].spacing(14), 540.0)
}

fn settings_general<'a>(app: &'a App, c: Colors) -> Element<'a, Message> {
    let f = &app.settings_form;
    column![
        section("Startup & window behaviour", c),
        toggle_row("Start with Windows", "Registers Diffract in the HKCU Run key.", f.start_with_windows, c, "start_with_windows"),
        field_col("When I close the window", {
            let mut r = row![].spacing(6);
            for (val, lab) in [(CloseBehavior::Auto, "Only while downloading"), (CloseBehavior::AlwaysTray, "Always hide to tray"), (CloseBehavior::AlwaysExit, "Always exit")] {
                r = r.push(chip(lab, f.close_behavior == val, c, Message::FormCloseBehaviorSelected(val)));
            }
            r.into()
        }, c),
        txt_dim("“Only while downloading” keeps Diffract running in the tray (show hidden icons) if a download is still active when the window closes, and exits cleanly otherwise. Tray → Exit always quits for real.", 12.0, c),
        toggle_row("Minimize to tray", "Minimizing sends the window to the tray.", f.minimize_to_tray, c, "minimize_to_tray"),
        toggle_row("Show tray icon", "Live progress + speed in the notification area.", f.show_tray_icon, c, "show_tray_icon"),
        toggle_row("Check for updates", "Checks the update URL configured in Advanced on startup and announces newer versions.", f.check_updates, c, "check_updates"),
        Space::new().height(6.0),
        section("Prompts & feedback", c),
        toggle_row("Confirm before deleting", "Ask what to do with the file when deleting a download.", f.confirm_delete, c, "confirm_delete"),
        toggle_row("Notify on completion", "Windows toast when a download finishes.", f.notify_on_complete, c, "notify_on_complete"),
        toggle_row("Play a sound on completion", "Soft system chime via MessageBeep.", f.sound_on_complete, c, "sound_on_complete"),
        row![
            field_col("Interface language", ftext("language", "English", &f.language, c, Length::Fill), c),
            field_col("Delete button action", {
                let mut r = row![].spacing(6);
                for (val, lab) in [(0u8, "Ask"), (1u8, "List only"), (2u8, "Delete file")] {
                    r = r.push(chip(lab, f.delete_action == val, c, Message::FormSelect("delete_action", val.to_string())));
                }
                r.into()
            }, c),
        ].spacing(12).width(Length::Fill),
    ]
    .spacing(9)
    .into()
}

fn settings_downloads<'a>(app: &'a App, c: Colors) -> Element<'a, Message> {
    let f = &app.settings_form;
    column![
        section("Default behaviour", c),
        row![
            field_col("Default download folder", ftext("folder", "", &f.folder, c, Length::Fill), c),
            button(txt("Browse…", 12.5, c.text)).on_press(Message::SettingsBrowseFolder).style(btn_style(c, BtnVariant::Ghost)).padding([8, 12]),
        ].spacing(8).align_y(Alignment::End),
        toggle_row("Put auto-categorized downloads in category folders", "e.g. Videos under Downloads\\Video when the category has a folder.", f.auto_category_folder, c, "auto_category_folder"),
        toggle_row("Start downloads automatically", "New downloads start right away (subject to the simultaneous limit).", f.auto_start, c, "auto_start"),
        toggle_row("Auto-rename on filename conflicts", "Appends (1), (2)… instead of overwriting an existing file.", f.auto_rename_conflicts, c, "auto_rename_conflicts"),
        toggle_row("Resume downloads on startup", "Re-start paused/incomplete downloads after launching Diffract.", f.resume_on_startup, c, "resume_on_startup"),
        toggle_row("Download site videos with yt-dlp", "YouTube/Vimeo/Twitch/social links use yt-dlp.exe when installed (PATH, next to diffract.exe, or DIFFRACT_YTDLP).", f.yt_dlp_enabled, c, "yt_dlp_enabled"),
        toggle_row("Verify checksums on completion", "When a download carries an MD5/SHA-1/SHA-256 checksum, verify before renaming into place.", f.verify_checksums, c, "verify_checksums"),
        Space::new().height(6.0),
        section("Parallelism", c),
        row![
            field_col("Simultaneous downloads", ftext("simultaneous", "4", &f.simultaneous, c, Length::Fixed(120.0)), c),
            field_col("Max connections per download", ftext("connections", "8", &f.connections, c, Length::Fixed(150.0)), c),
            field_col("Segment size (MiB)", ftext("chunk_mb", "4", &f.chunk_mb, c, Length::Fixed(120.0)), c),
        ].spacing(12),
    ]
    .spacing(9)
    .into()
}

fn settings_network<'a>(app: &'a App, c: Colors) -> Element<'a, Message> {
    let f = &app.settings_form;
    column![
        section("Speed limits", c),
        row![
            field_col(
                "Global download limit (empty = none)",
                ftext(
                    "global_down",
                    "e.g. 10MiB/s",
                    &f.global_down,
                    c,
                    Length::Fill
                ),
                c
            ),
            field_col(
                "Global upload limit (empty = none)",
                ftext("global_up", "e.g. 1MiB/s", &f.global_up, c, Length::Fill),
                c
            ),
        ]
        .spacing(12),
        toggle_row(
            "Use system proxy",
            "Honour Internet Settings / environment proxies (reqwest default).",
            f.use_system_proxy,
            c,
            "use_system_proxy"
        ),
        toggle_row(
            "Custom proxy",
            "Overrides the system proxy for HTTP(S) downloads.",
            f.proxy_enabled,
            c,
            "proxy_enabled"
        ),
        field_col(
            "Proxy URL",
            ftext(
                "proxy_url",
                "http://127.0.0.1:7890",
                &f.proxy_url,
                c,
                Length::Fill
            ),
            c
        ),
        Space::new().height(6.0),
        section("Requests", c),
        field_col(
            "Default User-Agent (empty = browser-like)",
            ftext("user_agent", "", &f.user_agent, c, Length::Fill),
            c
        ),
        toggle_row(
            "Ignore TLS certificate errors",
            "For self-signed servers. Leave off unless you know why you need it.",
            f.ignore_tls_errors,
            c,
            "ignore_tls_errors"
        ),
        field_col(
            "Retries per segment",
            ftext("retries", "5", &f.retries, c, Length::Fixed(120.0)),
            c
        ),
    ]
    .spacing(9)
    .into()
}

fn swatch_row<'a>(field: &'static str, colors: &[&str], c: Colors) -> Element<'a, Message> {
    let mut r = row![].spacing(6);
    for hex in colors {
        let col = crate::theme::parse_hex(hex).unwrap_or(c.accent);
        let hex_owned = (*hex).to_string();
        r = r.push(
            button(
                container(Space::new().width(22.0).height(22.0)).style(crate::theme::plain_bg(col)),
            )
            .on_press(Message::FormSelect(field, hex_owned))
            .style(move |_t: &iced::Theme, status: button::Status| {
                let mut s = btn_style(c, BtnVariant::Ghost)(_t, status);
                s.border.radius = 999.0.into();
                s
            })
            .padding(3),
        );
    }
    r.wrap().into()
}

fn custom_theme_picker<'a>(app: &'a App, c: Colors) -> Element<'a, Message> {
    let f = &app.settings_form;
    if f.theme_preset != "custom" {
        return txt_dim(
            "Pick “Custom” above to build your own theme from an accent + background colour.",
            12.0,
            c,
        );
    }
    const ACCENTS: [&str; 12] = [
        "#3B82F6", "#6366F1", "#8B5CF6", "#EC4899", "#EF4444", "#F97316", "#F59E0B", "#22C55E",
        "#14B8A6", "#06B6D4", "#0EA5E9", "#94A3B8",
    ];
    const BACKGROUNDS: [&str; 12] = [
        "#0B0E14", "#070812", "#04141B", "#0A140E", "#170D0D", "#1E1B4B", "#111827", "#FFFFFF",
        "#F1F5F9", "#FEF3C7", "#ECFDF5", "#FDF2F8",
    ];
    column![
        label("Accent colour", c),
        swatch_row("custom_accent", &ACCENTS, c),
        row![
            ftext(
                "custom_accent",
                "#3B82F6",
                &f.custom_accent,
                c,
                Length::Fixed(150.0)
            ),
            txt_dim("exact hex", 12.0, c),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
        label("Background colour", c),
        swatch_row("custom_bg", &BACKGROUNDS, c),
        row![
            ftext(
                "custom_bg",
                "#0B0E14",
                &f.custom_bg,
                c,
                Length::Fixed(150.0)
            ),
            txt_dim(
                "exact hex — dark backgrounds get light text and vice versa, automatically",
                12.0,
                c
            ),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
    ]
    .spacing(6)
    .into()
}

fn settings_interface<'a>(app: &'a App, c: Colors) -> Element<'a, Message> {
    let f = &app.settings_form;
    let theme_row = {
        let mut r = row![].spacing(6);
        for (preset, lab) in [
            ("", "System"),
            ("dark", "Dark"),
            ("light", "Light"),
            ("midnight", "Midnight"),
            ("ocean", "Ocean"),
            ("forest", "Forest"),
            ("sunset", "Sunset"),
            ("custom", "Custom"),
        ] {
            r = r.push(chip(
                lab,
                f.theme_preset == preset,
                c,
                Message::FormSelect("theme_preset", preset.to_string()),
            ));
        }
        r.wrap().into()
    };
    let font_row = {
        let mut r = row![].spacing(6);
        for fam in [
            "Segoe UI", "Calibri", "Arial", "Verdana", "Tahoma", "Georgia",
        ] {
            let active = if f.font_family.trim().is_empty() {
                fam == "Segoe UI"
            } else {
                f.font_family == fam
            };
            r = r.push(chip(
                fam,
                active,
                c,
                Message::FormSelect("font_family", fam.to_string()),
            ));
        }
        r.wrap().into()
    };
    let font_size_row = {
        let mut r = row![].spacing(6);
        for (val, lab) in [
            ("0.9", "90%"),
            ("1.0", "100%"),
            ("1.1", "110%"),
            ("1.25", "125%"),
            ("1.4", "140%"),
        ] {
            let active = (f.font_scale - val.parse::<f32>().unwrap_or(1.0)).abs() < 0.01;
            r = r.push(chip(
                lab,
                active,
                c,
                Message::FormSelect("font_scale", val.to_string()),
            ));
        }
        r.into()
    };
    let sidebar_row = {
        let mut r = row![].spacing(6);
        for (mode, lab) in [(2u8, "Full"), (1u8, "Compact (icons)"), (0u8, "Hidden")] {
            r = r.push(chip(
                lab,
                f.sidebar_mode.min(2) == mode,
                c,
                Message::FormSelect("sidebar_mode", mode.to_string()),
            ));
        }
        r.into()
    };
    let mut col_checks: Vec<Element<'a, Message>> = Vec::new();
    for col in [
        "progress",
        "size",
        "downloaded",
        "speed",
        "eta",
        "status",
        "added",
        "category",
        "tags",
    ] {
        let on = f.visible_columns.iter().any(|x| x == col);
        let label_s = match col {
            "progress" => "Progress",
            "size" => "Size",
            "downloaded" => "Done / Total",
            "speed" => "Speed",
            "eta" => "Time left",
            "status" => "Status",
            "added" => "Date added",
            "category" => "Category",
            "tags" => "Tags",
            _ => col,
        };
        col_checks.push(
            row![
                cbox(on, c, move |v| Message::FormColumnToggled(
                    col.to_string(),
                    v
                )),
                txt(label_s.to_string(), 12.5, c.text),
            ]
            .spacing(7)
            .align_y(Alignment::Center)
            .into(),
        );
    }
    column![
        section("Appearance & theme", c),
        field_col("Colour theme", theme_row, c),
        custom_theme_picker(app, c),
        field_col("Font", font_row, c),
        field_col("Font size", font_size_row, c),
        txt_dim("Font size is independent of Zoom below; both multiply together.", 12.0, c),
        row![
            field_col(
                "Zoom %",
                ftext("zoom", "100", &f.zoom, c, Length::Fixed(110.0)),
                c
            ),
            btn_ghost(
                "85%",
                c,
                Message::FormSelect("zoom_preset", "85".to_string())
            ),
            btn_ghost(
                "100%",
                c,
                Message::FormSelect("zoom_preset", "100".to_string())
            ),
            btn_ghost(
                "125%",
                c,
                Message::FormSelect("zoom_preset", "125".to_string())
            ),
            btn_ghost(
                "150%",
                c,
                Message::FormSelect("zoom_preset", "150".to_string())
            ),
        ]
        .spacing(8)
        .align_y(Alignment::End),
        field_col("Sidebar (filters & categories)", sidebar_row, c),
        txt_dim("Compact shows icons only; Hidden gives a list-only window. The header panel button cycles Full → Compact → Hidden.", 12.0, c),
        toggle_row(
            "Compact list rows",
            "Denser download list (34px rows).",
            f.compact_view,
            c,
            "compact_view"
        ),
        toggle_row(
            "Group downloads by category",
            "Group headers in the list.",
            f.group_by_category,
            c,
            "group_by_category"
        ),
        Space::new().height(6.0),
        section("Bottom panel & motion", c),
        toggle_row(
            "Show bottom details panel",
            "General / Statistics / Resources / Files / Log for the selected download.",
            f.show_bottom_panel,
            c,
            "show_bottom_panel"
        ),
        toggle_row(
            "Fluid animations",
            "Smooth hover, entrance and progress motion everywhere.",
            f.animations,
            c,
            "animations"
        ),
        toggle_row(
            "Reduce motion",
            "Pins animation to instant (also honours the Windows client-area animation setting).",
            f.reduce_motion,
            c,
            "reduce_motion"
        ),
        Space::new().height(6.0),
        section("List columns", c),
        row(col_checks).spacing(14).wrap(),
        txt_dim("Name is always shown.", 12.0, c),
    ]
    .spacing(9)
    .into()
}

fn settings_bittorrent<'a>(app: &'a App, c: Colors) -> Element<'a, Message> {
    let f = &app.settings_form;
    column![
        section("BitTorrent", c),
        toggle_row("Enable BitTorrent", "Torrent and magnet downloads (BEP 3 + magnet metadata).", f.bt_enabled, c, "bt_enabled"),
        row![
            field_col("Listen port (announced to trackers)", ftext("bt_port", "32146", &f.bt_port, c, Length::Fixed(170.0)), c),
            field_col("Max peers", ftext("bt_peers", "60", &f.bt_peers, c, Length::Fixed(120.0)), c),
        ].spacing(12),
        toggle_row("Keep persistent trackers", "Re-announce to all trackers in the torrent/magnet.", f.bt_persistent_trackers, c, "bt_persistent_trackers"),
        toggle_row("DHT (BEP 5)", "Stored for compatibility — DHT peer discovery is on the roadmap (see README parity matrix). Magnet links currently need tracker-provided peers.", f.bt_dht, c, "bt_dht"),
        Space::new().height(6.0),
        section("Seeding", c),
        row![
            field_col("Stop seeding at ratio (0 = forever)", ftext("seed_ratio", "0", &f.seed_ratio, c, Length::Fixed(190.0)), c),
            field_col("…or after minutes (0 = no limit)", ftext("seed_minutes", "0", &f.seed_minutes, c, Length::Fixed(190.0)), c),
        ].spacing(12),
    ]
    .spacing(9)
    .into()
}

fn capture_rules_editor<'a>(app: &'a App, c: Colors) -> Element<'a, Message> {
    let f = &app.settings_form;
    let mut items: Vec<Element<'a, Message>> = Vec::new();
    items.push(section("Capture rules — website · size · storage", c));
    items.push(txt_dim("Downloads started in your browser (or copied to the clipboard) are caught by Diffract automatically only when they match a rule below. The browser's own download is cancelled and Diffract takes over, saving to the rule's folder. With no rules, everything is caught (legacy behaviour).", 12.0, c));
    items.push(toggle_row("Use capture rules", "When on and at least one rule exists, only matching downloads are caught. Explicit “Download with Diffract…” clicks always catch.", f.capture_enabled, c, "capture_enabled"));
    if f.capture_rules.is_empty() {
        items.push(txt_dim("No rules yet — add one below, e.g. website = videos.example.com, min size = 50 (MiB), folder = D:\\Media.", 12.0, c));
    }
    for (idx, r) in f.capture_rules.iter().enumerate() {
        let selected = f.rule_selected == Some(idx);
        let state_txt = if r.enabled { "on" } else { "off" };
        items.push(
            button(
                row![
                    icon(
                        if r.enabled { "capture" } else { "x" },
                        15.0,
                        if r.enabled { c.accent } else { c.text_faint }
                    ),
                    txtb(r.label(), 13.0, if selected { c.text } else { c.text_dim }),
                    txt(
                        format!(" [{state_txt}] {s}", s = r.summary()),
                        12.0,
                        c.text_faint
                    ),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            )
            .on_press(Message::RuleSelectClicked(idx))
            .style(move |_t: &iced::Theme, status: button::Status| {
                let mut s = btn_style(c, BtnVariant::Ghost)(_t, status);
                if selected {
                    s.background = Some(iced::Background::Color(c.accent_soft));
                }
                s
            })
            .padding([7, 10])
            .width(Length::Fill)
            .into(),
        );
    }
    items.push(
        row![
            field_col(
                "Website / host pattern",
                ftext(
                    "rule_site",
                    "example.com, *.example.com or https://…/path (empty = any)",
                    &f.rule_site,
                    c,
                    Length::Fill
                ),
                c
            ),
            field_col(
                "Min size (MiB, 0 = any)",
                ftext("rule_min", "e.g. 50", &f.rule_min, c, Length::Fixed(120.0)),
                c
            ),
            field_col(
                "Max size (MiB, 0 = none)",
                ftext("rule_max", "e.g. 500", &f.rule_max, c, Length::Fixed(120.0)),
                c
            ),
        ]
        .spacing(10)
        .width(Length::Fill)
        .into(),
    );
    items.push(
        row![
            field_col(
                "Extensions (empty = any)",
                ftext("rule_ext", "zip, iso, mp4", &f.rule_ext, c, Length::Fill),
                c
            ),
            field_col(
                "Connections (0 = default)",
                ftext(
                    "rule_connections",
                    "8",
                    &f.rule_connections,
                    c,
                    Length::Fixed(150.0)
                ),
                c
            ),
            field_col(
                "Speed limit (empty = none)",
                ftext(
                    "rule_speed",
                    "e.g. 5MiB/s",
                    &f.rule_speed,
                    c,
                    Length::Fixed(150.0)
                ),
                c
            ),
        ]
        .spacing(10)
        .width(Length::Fill)
        .into(),
    );
    items.push(
        row![
            field_col(
                "Save to folder (empty = default)",
                ftext(
                    "rule_folder",
                    "D:\\Downloads\\Media",
                    &f.rule_folder,
                    c,
                    Length::Fill
                ),
                c
            ),
            button(txt("Browse…", 12.5, c.text))
                .on_press(Message::RuleBrowseFolderClicked)
                .style(btn_style(c, BtnVariant::Ghost))
                .padding([8, 12]),
        ]
        .spacing(8)
        .align_y(Alignment::End)
        .into(),
    );
    items.push(
        row![
            field_col(
                "Category (empty = auto)",
                ftext("rule_category", "Video", &f.rule_category, c, Length::Fill),
                c
            ),
            field_col(
                "Tags (comma-separated)",
                ftext("rule_tags", "work, media", &f.rule_tags, c, Length::Fill),
                c
            ),
        ]
        .spacing(10)
        .width(Length::Fill)
        .into(),
    );
    items.push(
        row![
            toggle_row("Rule enabled", "", f.rule_enabled, c, "rule_enabled"),
            toggle_row(
                "Start immediately",
                "Off = add paused (queued in the list).",
                f.rule_auto_start,
                c,
                "rule_auto_start"
            ),
        ]
        .spacing(16)
        .align_y(Alignment::Center)
        .into(),
    );
    items.push(
        row![
            btn_primary("Add / save rule", c, Message::RuleSaveClicked),
            btn_ghost("Remove selected", c, Message::RuleRemoveClicked),
            btn_ghost("Clear editor", c, Message::RuleClearClicked),
        ]
        .spacing(10)
        .align_y(Alignment::Center)
        .into(),
    );
    column(items).spacing(8).into()
}

fn settings_browser_pane<'a>(app: &'a App, c: Colors) -> Element<'a, Message> {
    let f = &app.settings_form;
    let pane_path = crate::platform::find_pane_exe(&f.pane_exe)
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Pane not detected".to_string());
    let pane_running = crate::platform::is_pane_running();
    column![
        section("Browser integration (localhost bridge)", c),
        toggle_row("Enable bridge server", &format!("Listens on 127.0.0.1:{} only. Browser extensions and scripts POST captured downloads here.", f.bridge_port), f.bridge_enabled, c, "bridge_enabled"),
        row![
            field_col("Bridge port (applies after restart)", ftext("bridge_port", "32145", &f.bridge_port, c, Length::Fixed(190.0)), c),
            btn_ghost("Ping bridge…", c, Message::BridgePingClicked),
        ].spacing(10).align_y(Alignment::End),
        toggle_row("Browser download capture", "Accepts POST /capture from the companion extension / userscript (see README).", f.browser_integration, c, "browser_integration"),
        Space::new().height(6.0),
        section("Clipboard monitoring", c),
        toggle_row("Watch the clipboard for links", "Detects copied URLs/magnet links (checked ~1×/s).", f.monitor_clipboard, c, "monitor_clipboard"),
        toggle_row("Ask before adding clipboard links", "Shows a toast with an Add action instead of opening the dialog directly.", f.clipboard_prompt, c, "clipboard_prompt"),
        Space::new().height(6.0),
        capture_rules_editor(app, c),
        Space::new().height(6.0),
        section("Pane file manager", c),
        field_col("File manager for “Open folder” actions", {
            let mut r = row![].spacing(6);
            for (choice, lab) in [(FileManagerChoice::Auto, "Auto (Pane if installed)"), (FileManagerChoice::Pane, "Pane"), (FileManagerChoice::Explorer, "Explorer")] {
                r = r.push(chip(lab, f.file_manager == choice, c, Message::FormFileManagerSelected(choice)));
            }
            r.into()
        }, c),
        field_col("Pane executable (empty = auto-detect)", ftext("pane_exe", "auto-detect", &f.pane_exe, c, Length::Fill), c),
        row![
            icon("check", 14.0, if pane_path == "Pane not detected" { c.warn } else { c.success }),
            txt(format!("Detected: {pane_path}{}", if pane_running { "  ·  running now" } else { "" }), 12.0, c.text_dim),
        ].spacing(7).align_y(Alignment::Center),
        Space::new().height(6.0),
        section("Windows associations", c),
        txt_dim("Registers magnet:, .torrent and “Download with Diffract…” folder verbs under HKCU (no elevation, reversible). Pane's ShellExecute-based open then routes .torrent/magnet links to Diffract natively.", 12.0, c),
        row![
            btn_ghost("Register associations", c, Message::RegisterAssocsClicked),
            btn_ghost("Remove associations", c, Message::UnregisterAssocsClicked),
            txt(if crate::platform::associations_registered() { "Registered ✓" } else { "Not registered" }, 12.0, if crate::platform::associations_registered() { c.success } else { c.text_dim }),
        ].spacing(10).align_y(Alignment::Center),
    ]
    .spacing(9)
    .into()
}

fn settings_scheduler<'a>(app: &'a App, c: Colors) -> Element<'a, Message> {
    let f = &app.settings_form;
    let brush_btn = |mode: u8, lab: &str, _col: Color| -> Element<'a, Message> {
        chip(
            lab,
            f.sched_brush == mode,
            c,
            Message::SchedBrushSelected(mode),
        )
        .into()
    };
    let mut grid_rows: Vec<Element<'a, Message>> = Vec::new();
    // Shrink cells on narrow windows so all 24 hours stay visible
    // inside the Settings modal instead of clipping at the right.
    let cell_w = ((app.window_size.0 - 300.0).clamp(360.0, 640.0) - 40.0 - 48.0) / 24.0;
    let cell_w = cell_w.clamp(14.0, 21.0);
    // hour header — each label sits in a cell matching the grid width
    // below, so "0 3 6 …" line up over their columns.
    let mut header_cells: Vec<Element<'a, Message>> = vec![
        container(Space::new().width(Length::Fill))
            .width(40.0)
            .into(),
    ];
    for h in 0..24 {
        header_cells.push(
            container(txt(
                if h % 3 == 0 {
                    format!("{h:02}")
                } else {
                    String::new()
                },
                9.5,
                c.text_faint,
            ))
            .width(Length::Fixed(cell_w))
            .align_x(Alignment::Center)
            .into(),
        );
    }
    grid_rows.push(
        row(header_cells)
            .spacing(2)
            .align_y(Alignment::Center)
            .into(),
    );
    let days = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
    for (day_idx, day_name) in days.iter().enumerate() {
        let mut cells: Vec<Element<'a, Message>> = Vec::new();
        cells.push(
            button(txt(*day_name, 12.0, c.text_dim))
                .on_press(Message::SchedDayClicked(day_idx))
                .style(btn_style(c, BtnVariant::Ghost))
                .padding([2, 4])
                .width(Length::Fixed(40.0))
                .into(),
        );
        for hour in 0..24 {
            let mode = f.scheduler.cell(day_idx, hour);
            let (bg, fg) = match mode {
                SCHED_PAUSE => (
                    alpha(c.danger, 0.55),
                    crate::theme::c(0xFF, 0xFF, 0xFF, 1.0),
                ),
                SCHED_LIMIT => (alpha(c.warn, 0.6), crate::theme::c(0x1A, 0x12, 0x02, 1.0)),
                _ => (alpha(c.text, 0.06), c.text_faint),
            };
            let glyph = match mode {
                SCHED_PAUSE => "‖",
                SCHED_LIMIT => "L",
                _ => "·",
            };
            cells.push(
                button(txt(glyph.to_string(), 10.0, fg))
                    .on_press(Message::SchedCellClicked(day_idx, hour))
                    .style(move |_t: &iced::Theme, status: button::Status| {
                        let mut s = btn_style(c, BtnVariant::Ghost)(_t, status);
                        s.background = Some(iced::Background::Color(bg));
                        s.border.radius = 5.0.into();
                        s.border.width = 0.0;
                        s
                    })
                    .padding([4, 0])
                    .width(Length::Fixed(cell_w))
                    .into(),
            );
        }
        grid_rows.push(row(cells).spacing(2).align_y(Alignment::Center).into());
    }
    column![
        section("Scheduler", c),
        toggle_row(
            "Enable schedule",
            "Pause-all or speed-limited hours, applied automatically every minute.",
            f.scheduler_enabled,
            c,
            "scheduler_enabled"
        ),
        row![
            txt_dim("Brush:", 12.0, c),
            brush_btn(SCHED_NORMAL, "Normal", c.text_dim),
            brush_btn(SCHED_PAUSE, "Pause all", c.danger),
            brush_btn(SCHED_LIMIT, "Limit speed", c.warn),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
        txt_dim(
            "Click cells to paint. Click a day name to paint the whole day.",
            12.5,
            c
        ),
        column(grid_rows).spacing(3),
        row![
            field_col(
                "Speed limit in limited (amber) hours — download (empty = global)",
                ftext("sched_limit", "", &f.sched_limit, c, Length::Fill),
                c
            ),
            field_col(
                "…upload (empty = global)",
                ftext("sched_upload", "", &f.sched_upload, c, Length::Fill),
                c
            ),
        ]
        .spacing(12),
    ]
    .spacing(9)
    .into()
}

fn settings_categories<'a>(app: &'a App, c: Colors) -> Element<'a, Message> {
    let f = &app.settings_form;
    let mut rows: Vec<Element<'a, Message>> = Vec::new();
    for (i, cat) in f.categories.iter().enumerate() {
        let color = crate::theme::tint(&cat.color);
        let selected = f.cat_selected == Some(i);
        rows.push(
            container(
                row![
                    button(
                        container(Space::new().width(14.0).height(14.0))
                            .style(plain_bg(color))
                            .width(22.0)
                            .height(22.0)
                    )
                    .on_press(Message::CatColorClicked(i))
                    .style(btn_style(c, BtnVariant::Ghost))
                    .padding([3, 4]),
                    container(
                        input("Name", &cat.name, c)
                            .on_input(move |v| Message::CatFieldChanged(i, 0, v))
                    )
                    .width(Length::Fixed(115.0)),
                    container(
                        input("Folder (subfolder, optional)", &cat.folder, c)
                            .on_input(move |v| Message::CatFieldChanged(i, 1, v))
                    )
                    .width(Length::Fill),
                    container(
                        input("ext1,ext2,…", &cat.extensions, c)
                            .on_input(move |v| Message::CatFieldChanged(i, 2, v))
                    )
                    .width(Length::Fixed(190.0)),
                    button(icon("trash", 15.0, c.danger))
                        .on_press(Message::CatDeleteClicked(i))
                        .style(btn_style(c, BtnVariant::Ghost))
                        .padding([6, 8]),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            )
            .padding(6)
            .style(move |_t: &iced::Theme| container::Style {
                background: Some(iced::Background::Color(if selected {
                    c.accent_soft
                } else {
                    Color::TRANSPARENT
                })),
                border: iced::Border {
                    color: if selected {
                        alpha(c.accent, 0.5)
                    } else {
                        Color::TRANSPARENT
                    },
                    width: 1.0,
                    radius: 10.0.into(),
                },
                ..Default::default()
            })
            .into(),
        );
    }
    column![
        section("Download categories", c),
        txt_dim("Downloads are auto-categorized by extension. A category folder (relative to the default folder) routes files into subfolders when “auto category folder” is on.", 12.0, c),
        container(
            row![
                container(txtb("Colour", 12.0, c.text_dim)).width(30.0),
                container(txtb("Name", 12.0, c.text_dim)).width(115.0),
                container(txtb("Subfolder", 12.0, c.text_dim)).width(Length::Fill),
                container(txtb("Extensions", 12.0, c.text_dim)).width(190.0),
                Space::new().width(30.0),
            ]
            .spacing(8),
        )
        .padding([0, 6]),
        vscroll(column(rows).spacing(4))
            .style(crate::theme::scrollable_style(c))
            .height(300.0),
        row![
            btn_ghost("Add category", c, Message::CatAddClicked),
            txt_dim("Click a colour dot to cycle colours.", 12.5, c),
        ].spacing(10).align_y(Alignment::Center),
    ]
    .spacing(9)
    .into()
}

fn settings_converters<'a>(app: &'a App, c: Colors) -> Element<'a, Message> {
    let f = &app.settings_form;
    let ffmpeg = crate::platform::find_ffmpeg().map(|p| p.to_string_lossy().into_owned());
    column![
        section("Media converters (ffmpeg)", c),
        row![
            icon(if ffmpeg.is_some() { "check" } else { "warn" }, 15.0, if ffmpeg.is_some() { c.success } else { c.warn }),
            txt(match &ffmpeg {
                Some(p) => format!("ffmpeg found: {p}"),
                None => "ffmpeg not found — put ffmpeg.exe next to diffract.exe, on PATH, or install Free Download Manager (its bundled ffmpeg is detected).".to_string(),
            }, 12.0, c.text_dim),
        ].spacing(8).align_y(Alignment::Center),
        toggle_row("Convert finished audio/video to MP3", "Runs ffmpeg after a media download completes.", f.mp3_convert, c, "mp3_convert"),
        field_col("MP3 constant bitrate (kbps)", ftext("mp3_bitrate", "256", &f.mp3_bitrate, c, Length::Fixed(130.0)), c),
        toggle_row("Convert finished video to MP4", "Transcodes to MP4 (H.264/AAC when available, MPEG-4 fallback).", f.mp4_convert, c, "mp4_convert"),
        toggle_row("Only convert in the download folder", "Writes converted files next to the original (always the case today; kept for parity).", f.convert_folder_only, c, "convert_folder_only"),
    ]
    .spacing(9)
    .into()
}

fn settings_advanced<'a>(app: &'a App, c: Colors) -> Element<'a, Message> {
    let f = &app.settings_form;
    column![
        section("Advanced", c),
        toggle_row("Clear .part metadata on completion", "Removes stale chunk metadata after a successful download.", f.meta_clear_on_complete, c, "meta_clear_on_complete"),
        toggle_row("Debug logging", "Appends engine/bridge diagnostics to diffract.log in the data folder.", f.debug_log, c, "debug_log"),
        field_col("Update-check URL (empty = never check)", ftext("update_url", "https://…/latest.json returning {\"version\":\"x.y.z\"}", &f.update_url, c, Length::Fill), c),
        txt_dim("When “Check for updates” is on (General) and a URL is set, Diffract fetches it at startup and announces a newer version. No URL ships by default — Diffract never phones home unconfigured.", 12.0, c),
        Space::new().height(4.0),
        section("Data & backup", c),
        txt(format!("Data folder: {}", crate::util::data_dir().display()), 12.5, c.text_dim),
        row![
            btn_ghost("Open data folder in Pane/Explorer", c, Message::OpenDataFolderClicked),
            btn_ghost("Export settings…", c, Message::ExportSettingsClicked),
            btn_ghost("Import settings…", c, Message::ImportSettingsClicked),
        ].spacing(10),
        txt_dim("Settings and the download list persist as settings.json / downloads.json in the data folder — back them up or copy them to another machine.", 12.5, c),
        Space::new().height(4.0),
        section("About this build", c),
        txt(format!("Diffract {} · Rust + Iced · Windows", env!("CARGO_PKG_VERSION")), 12.5, c.text_dim),
        txt("BitTorrent: tracker + peer wire (BEP 3), magnet metadata (BEP 9), seeding. DHT/LSD/uTP are roadmap items tracked in README.md.", 12.5, c.text_dim),
    ]
    .spacing(9)
    .into()
}

// ------------------------------------------------------------------ Rename / Confirm / About

pub fn rename_modal<'a>(app: &'a App) -> Element<'a, Message> {
    let c = app.colors();
    let (_id, text_v) = app.rename.clone().unwrap_or_default();
    modal_shell(
        app,
        column![
            txtb("Rename download", 16.0, c.text),
            txt_dim(
                "Renames the target file name. For in-progress downloads, pause first.",
                12.0,
                c
            ),
            input("new name", &text_v, c).on_input(Message::RenameChanged),
            row![
                Space::new().width(Length::Fill),
                btn_ghost("Cancel", c, Message::CloseModal),
                btn_primary("Rename", c, Message::RenameConfirmClicked),
            ]
            .spacing(10)
            .align_y(Alignment::Center),
        ]
        .spacing(12),
        440.0,
    )
}

pub fn confirm_delete_modal<'a>(app: &'a App) -> Element<'a, Message> {
    let c = app.colors();
    let n = app.confirm_delete.as_ref().map(|v| v.len()).unwrap_or(0);
    modal_shell(
        app,
        column![
            txtb("Delete download(s)?", 16.0, c.text),
            txt(format!("Remove {n} download(s) from the list? You can also delete the partial/completed files from disk."), 12.5, c.text_dim),
            row![
                Space::new().width(Length::Fill),
                btn_ghost("Cancel", c, Message::CloseModal),
                btn_ghost("Remove from list", c, Message::DeleteConfirmListOnly),
                button(txt("Delete files too", 13.0, crate::theme::c(0xFF, 0xFF, 0xFF, 1.0)))
                    .on_press(Message::DeleteConfirmWithFiles)
                    .style(btn_style(c, BtnVariant::Danger))
                    .padding([8, 16]),
            ].spacing(10).align_y(Alignment::Center),
        ].spacing(12),
        480.0,
    )
}

pub fn about_modal<'a>(app: &'a App) -> Element<'a, Message> {
    let c = app.colors();
    static LOGO: std::sync::OnceLock<iced::widget::image::Handle> = std::sync::OnceLock::new();
    modal_shell(
        app,
        column![
            row![
                iced::widget::image(
                    LOGO.get_or_init(|| {
                        iced::widget::image::Handle::from_bytes(
                            include_bytes!("../../assets/icons/png/diffract-128.png").to_vec()
                        )
                    })
                    .clone(),
                )
                .width(72.0)
                .height(72.0),
                column![
                    txtb("Diffract", 24.0, c.text),
                    txt(format!("Version {} · Rust + Iced", env!("CARGO_PKG_VERSION")), 13.0, c.text_dim),
                    txt("A fast, fluid download manager for Windows.", 12.5, c.text_dim),
                ].spacing(3),
            ].spacing(14).align_y(Alignment::Center),
            hr(c),
            txt("Segmented HTTP/FTP downloads with resume, mirrors and speed limits · BitTorrent & magnet links with seeding · HLS/M3U8 streams · Metalink · batch & site-explorer imports · scheduler · categories & tags · browser bridge · native Pane integration.", 12.5, c.text_dim),
            txt("Segmented downloads use byte-range chunks persisted alongside the .part file, so pause/resume and restarts never lose progress.", 12.0, c.text_dim),
            row![
                Space::new().width(Length::Fill),
                btn_primary("Close", c, Message::CloseModal),
            ].spacing(10).align_y(Alignment::Center),
        ].spacing(12),
        520.0,
    )
}

// ------------------------------------------------------------------ Context menu

fn menu_row<'a>(
    ic: &'static str,
    label_s: &str,
    shortcut: &str,
    c: Colors,
    msg: Message,
    danger: bool,
) -> Element<'a, Message> {
    button(
        row![
            icon(ic, 15.0, if danger { c.danger } else { c.text_dim }),
            txt(
                label_s.to_string(),
                12.5,
                if danger { c.danger } else { c.text }
            ),
            Space::new().width(Length::Fill),
            txt(shortcut.to_string(), 12.0, c.text_faint),
        ]
        .spacing(9)
        .align_y(Alignment::Center),
    )
    .on_press(msg)
    .style(move |_t: &iced::Theme, status: button::Status| {
        let mut s = btn_style(c, BtnVariant::Ghost)(_t, status);
        s.border = iced::Border::default();
        s.border.radius = 8.0.into();
        s
    })
    .padding([6, 10])
    .width(Length::Fill)
    .into()
}

fn menu_sep<'a>(c: Colors) -> Element<'a, Message> {
    container(hr(c))
        .padding(iced::Padding {
            top: 3.0,
            right: 6.0,
            bottom: 3.0,
            left: 6.0,
        })
        .width(Length::Fill)
        .into()
}

pub fn context_menu<'a>(app: &'a App) -> Option<Element<'a, Message>> {
    let menu = app.context_menu.as_ref()?;
    let c = app.colors();
    let act = |a: ContextAction| Message::ContextAction(a);
    let mut items: Vec<Element<'a, Message>> = Vec::new();
    if let Some(id) = &menu.item {
        if let Some(item) = app.items.iter().find(|i| &i.id == id) {
            use crate::model::DlStatus::*;
            match item.status {
                Downloading | Probing | Checking | Seeding => items.push(menu_row(
                    "pause",
                    "Pause",
                    "Ctrl+P",
                    c,
                    act(ContextAction::Pause),
                    false,
                )),
                Paused | Queued | Failed => items.push(menu_row(
                    "play",
                    "Resume",
                    "Ctrl+R",
                    c,
                    act(ContextAction::Resume),
                    false,
                )),
                Completed => items.push(menu_row(
                    "refresh",
                    "Re-download",
                    "",
                    c,
                    act(ContextAction::Restart),
                    false,
                )),
            }
            if item.status.is_active() {
                items.push(menu_row(
                    "refresh",
                    "Restart",
                    "",
                    c,
                    act(ContextAction::Restart),
                    false,
                ));
            }
            items.push(menu_sep(c));
            items.push(menu_row(
                "external",
                "Open file",
                "Enter",
                c,
                act(ContextAction::Open),
                false,
            ));
            items.push(menu_row(
                "pane",
                "Open containing folder in Pane",
                "",
                c,
                act(ContextAction::OpenInPane),
                false,
            ));
            items.push(menu_row(
                "folder",
                "Open file location",
                "",
                c,
                act(ContextAction::OpenFolder),
                false,
            ));
            items.push(menu_sep(c));
            items.push(menu_row(
                "link",
                "Copy download link",
                "Ctrl+C",
                c,
                act(ContextAction::CopyUrl),
                false,
            ));
            items.push(menu_row(
                "file",
                "Copy file path",
                "Ctrl+Shift+C",
                c,
                act(ContextAction::CopyPath),
                false,
            ));
            let renameable = !item.status.is_active();
            if renameable {
                items.push(menu_row(
                    "file",
                    "Rename…",
                    "F2",
                    c,
                    act(ContextAction::Rename),
                    false,
                ));
            }
            items.push(menu_sep(c));
            items.push(txt_dim("Priority", 12.0, c).into());
            items.push(
                row![
                    chip(
                        "Low",
                        item.priority < 0,
                        c,
                        act(ContextAction::Priority(-1))
                    ),
                    chip(
                        "Normal",
                        item.priority == 0,
                        c,
                        act(ContextAction::Priority(0))
                    ),
                    chip(
                        "High",
                        item.priority > 0,
                        c,
                        act(ContextAction::Priority(1))
                    ),
                ]
                .spacing(6)
                .into(),
            );
            items.push(txt_dim("Speed limit", 12.0, c).into());
            items.push(
                row![
                    chip(
                        "None",
                        item.speed_limit == 0,
                        c,
                        act(ContextAction::SpeedLimit(0))
                    ),
                    chip(
                        "256K",
                        item.speed_limit == 256 * 1024,
                        c,
                        act(ContextAction::SpeedLimit(256 * 1024))
                    ),
                    chip(
                        "1M",
                        item.speed_limit == 1024 * 1024,
                        c,
                        act(ContextAction::SpeedLimit(1024 * 1024))
                    ),
                    chip(
                        "10M",
                        item.speed_limit == 10 * 1024 * 1024,
                        c,
                        act(ContextAction::SpeedLimit(10 * 1024 * 1024))
                    ),
                ]
                .spacing(6)
                .into(),
            );
            if matches!(
                item.kind,
                crate::model::SourceKind::Torrent | crate::model::SourceKind::Magnet
            ) {
                items.push(txt_dim("Torrent mode", 12.0, c).into());
                items.push(
                    row![
                        chip(
                            "Normal",
                            item.torrent_mode == crate::model::TORRENT_MODE_NORMAL,
                            c,
                            act(ContextAction::TorrentMode(
                                crate::model::TORRENT_MODE_NORMAL
                            ))
                        ),
                        chip(
                            "Upload only",
                            item.torrent_mode == crate::model::TORRENT_MODE_UPLOAD_ONLY,
                            c,
                            act(ContextAction::TorrentMode(
                                crate::model::TORRENT_MODE_UPLOAD_ONLY
                            ))
                        ),
                        chip(
                            "Download only",
                            item.torrent_mode == crate::model::TORRENT_MODE_DOWNLOAD_ONLY,
                            c,
                            act(ContextAction::TorrentMode(
                                crate::model::TORRENT_MODE_DOWNLOAD_ONLY
                            ))
                        ),
                    ]
                    .spacing(6)
                    .into(),
                );
            }
            items.push(txt_dim("Category", 12.0, c).into());
            let mut cat_row = row![chip(
                "None",
                item.category.is_empty(),
                c,
                act(ContextAction::Category(String::new()))
            )]
            .spacing(6);
            for cat in &app.settings.categories {
                let on = item.category == cat.name;
                cat_row = cat_row.push(chip(
                    &cat.name,
                    on,
                    c,
                    act(ContextAction::Category(cat.name.clone())),
                ));
            }
            items.push(cat_row.wrap().into());
            if item.checksum.is_some() {
                items.push(menu_sep(c));
                items.push(menu_row(
                    "check",
                    "Verify checksum",
                    "",
                    c,
                    act(ContextAction::VerifyChecksum),
                    false,
                ));
            }
            items.push(menu_sep(c));
            items.push(menu_row(
                "info",
                "Properties",
                "",
                c,
                act(ContextAction::Properties),
                false,
            ));
            items.push(menu_row(
                "trash",
                "Delete… (asks about files)",
                "Del",
                c,
                act(ContextAction::DeleteAsk),
                true,
            ));
            items.push(menu_row(
                "x",
                "Remove from list",
                "",
                c,
                act(ContextAction::RemoveFromList),
                false,
            ));
        }
    } else {
        items.push(menu_row(
            "plus",
            "Add download…",
            "Ctrl+N",
            c,
            Message::OpenAddModal(crate::ui::dialogs::AddTab::Url),
            false,
        ));
        items.push(menu_row(
            "clipboard",
            "Paste link from clipboard",
            "",
            c,
            act(ContextAction::AddFromClipboard),
            false,
        ));
        items.push(menu_sep(c));
        items.push(menu_row(
            "pause",
            "Pause all",
            "",
            c,
            act(ContextAction::PauseAll),
            false,
        ));
        items.push(menu_row(
            "play",
            "Resume all",
            "",
            c,
            act(ContextAction::ResumeAll),
            false,
        ));
        items.push(menu_sep(c));
        items.push(menu_row(
            "calendar",
            "Scheduler…",
            "",
            c,
            act(ContextAction::OpenScheduler),
            false,
        ));
        items.push(menu_row(
            "tag",
            "Categories…",
            "",
            c,
            act(ContextAction::OpenCategories),
            false,
        ));
        items.push(menu_row(
            "gear",
            "Settings…",
            "",
            c,
            act(ContextAction::OpenSettings),
            false,
        ));
    }
    let width = 272.0f32;
    let max_x = (app.window_size.0 - width - 8.0).max(8.0);
    let x = menu.x.min(max_x).max(8.0);
    // Clamp vertically too, otherwise right-clicking a bottom row
    // opened the menu off-screen. If the item menu is taller than a
    // small window, scroll it instead of clipping its bottom actions.
    let est_height = items.len() as f32 * 30.0 + 70.0;
    let avail_h = (app.window_size.1 - 24.0).max(180.0);
    let menu_h = est_height.min(avail_h);
    let max_y = (app.window_size.1 - menu_h - 8.0).max(8.0);
    let y = menu.y.min(max_y).max(8.0);
    let inner = column(items).spacing(2).width(Length::Fixed(width));
    let menu_content: Element<'a, Message> = if est_height > avail_h {
        vscroll(inner)
            .style(crate::theme::scrollable_style(c))
            .height(Length::Fixed(avail_h))
            .into()
    } else {
        inner.into()
    };
    Some(
        container(
            container(menu_content)
                .padding(7)
                .style(move |_t: &iced::Theme| container::Style {
                    background: Some(iced::Background::Color(c.panel_raised)),
                    border: iced::Border {
                        color: c.border,
                        width: 1.0,
                        radius: 13.0.into(),
                    },
                    shadow: iced::Shadow {
                        color: iced::Color::from_rgba(0.0, 0.0, 0.0, 0.32),
                        offset: iced::Vector::new(0.0, 14.0),
                        blur_radius: 36.0,
                    },
                    ..Default::default()
                }),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(iced::Padding {
            top: y,
            right: 0.0,
            bottom: 0.0,
            left: x,
        })
        .into(),
    )
}

/// Right-click Paste/Copy/Cut menu for text fields.
pub fn text_menu<'a>(app: &'a App) -> Option<Element<'a, Message>> {
    let menu = app.text_menu.as_ref()?;
    let c = app.colors();
    let width = 190.0f32;
    let max_x = (app.window_size.0 - width - 8.0).max(8.0);
    let x = menu.x.min(max_x).max(8.0);
    let y = menu.y.min((app.window_size.1 - 140.0).max(8.0)).max(8.0);
    let items: Vec<Element<'a, Message>> = vec![
        menu_row(
            "clipboard",
            "Paste",
            "Ctrl+V",
            c,
            Message::TextMenuAction("paste"),
            false,
        ),
        menu_row(
            "file",
            "Copy all",
            "Ctrl+C",
            c,
            Message::TextMenuAction("copy"),
            false,
        ),
        menu_row(
            "x",
            "Cut all",
            "Ctrl+X",
            c,
            Message::TextMenuAction("cut"),
            false,
        ),
    ];
    Some(
        container(
            container(column(items).spacing(2).width(Length::Fixed(width)))
                .padding(7)
                .style(move |_t: &iced::Theme| container::Style {
                    background: Some(iced::Background::Color(c.panel_raised)),
                    border: iced::Border {
                        color: c.border,
                        width: 1.0,
                        radius: 13.0.into(),
                    },
                    shadow: iced::Shadow {
                        color: iced::Color::from_rgba(0.0, 0.0, 0.0, 0.32),
                        offset: iced::Vector::new(0.0, 14.0),
                        blur_radius: 36.0,
                    },
                    ..Default::default()
                }),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(iced::Padding {
            top: y,
            right: 0.0,
            bottom: 0.0,
            left: x,
        })
        .into(),
    )
}

// ------------------------------------------------------------------ Toasts

pub fn toasts<'a>(app: &'a App) -> Element<'a, Message> {
    let c = app.colors();
    let now = app.now();
    let mut col: Vec<Element<'a, Message>> = Vec::new();
    for t in &app.toasts {
        let e = t.entrance(now).clamp(0.0, 1.0);
        let (ic, tone) = match t.kind {
            ToastKind::Success => ("check", c.success),
            ToastKind::Error => ("warn", c.danger),
            ToastKind::Warn => ("warn", c.warn),
            ToastKind::Info => ("info", c.accent),
        };
        let badge =
            container(icon(ic, 15.0, alpha(tone, e)))
                .padding(6)
                .style(move |_t: &iced::Theme| container::Style {
                    background: Some(iced::Background::Color(alpha(tone, 0.16 * e))),
                    border: iced::Border {
                        radius: 999.0.into(),
                        ..Default::default()
                    },
                    ..Default::default()
                });
        let mut content = row![
            badge,
            column![
                txtb(t.title.clone(), 12.5, alpha(c.text, e)),
                if t.body.is_empty() {
                    Space::new().height(0).into()
                } else {
                    txt(t.body.clone(), 12.0, alpha(c.text_dim, e))
                },
            ]
            .spacing(1)
            .width(Length::Fill),
        ]
        .spacing(10)
        .align_y(Alignment::Center);
        if t.action.is_some() {
            let label_s = if matches!(&t.action, Some(ToastAction::AddFromClipboard(_))) {
                "Add"
            } else {
                "Open"
            };
            content = content.push(
                button(txt(label_s, 12.0, alpha(c.accent, e)))
                    .on_press(Message::ToastClicked(t.id.clone()))
                    .style(btn_style(c, BtnVariant::Ghost))
                    .padding([5, 10]),
            );
        }
        content = content.push(
            button(icon("x", 12.0, alpha(c.text_faint, e)))
                .on_press(Message::ToastDismissed(t.id.clone()))
                .style(btn_style(c, BtnVariant::Icon))
                .padding([4, 5]),
        );
        col.push(
            container(content)
                .width(Length::Fixed(344.0))
                .padding([9, 11])
                .style(move |_t: &iced::Theme| container::Style {
                    background: Some(iced::Background::Color(alpha(c.panel_raised, 0.98 * e))),
                    border: iced::Border {
                        color: crate::theme::scale_alpha(c.border, e),
                        width: 1.0,
                        radius: 13.0.into(),
                    },
                    shadow: iced::Shadow {
                        color: iced::Color::from_rgba(0.0, 0.0, 0.0, 0.34 * e),
                        offset: iced::Vector::new(0.0, 10.0),
                        blur_radius: 28.0,
                    },
                    ..Default::default()
                })
                .into(),
        );
    }
    // Bottom-right, just above the status bar: cards stay out of the
    // header/list columns and the bottom panel's left-side actions.
    container(column(col).spacing(8).align_x(Alignment::End))
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(Alignment::End)
        .align_y(Alignment::End)
        .padding(iced::Padding {
            top: 56.0,
            right: 14.0,
            bottom: 42.0,
            left: 14.0,
        })
        .into()
}
