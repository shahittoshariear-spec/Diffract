//! Main window layout: header toolbar, sidebar, download list,
//! bottom details panel, status bar, plus modal/menu/toast overlays.

pub mod dialogs;
pub mod graph;

use iced::widget::scrollable::{Direction, Scrollbar};
use iced::widget::{Space, button, column, container, mouse_area, row, scrollable, text_input};
use iced::{Alignment, Color, Element, Length};

/// Slim themed vertical scrollable shared by every list/panel.
pub(crate) fn vscroll<'a>(
    content: impl Into<Element<'a, Message>>,
) -> iced::widget::Scrollable<'a, Message> {
    scrollable(content).direction(Direction::Vertical(
        Scrollbar::new().width(8.0).scroller_width(6.0).margin(1.0),
    ))
}

use crate::app::{App, ContextAction, Message, NavFilter, SortField};
use crate::icons::icon;
use crate::model::{DlStatus, DownloadItem};
use crate::theme::{BtnVariant, Colors, alpha, btn_style, input_style, mix, plain_bg};
use crate::util::{self};

use dialogs::{AddTab, SettingsPage, txt, txt_dim, txtb};

fn panel_bg(c: Colors) -> impl Fn(&iced::Theme) -> container::Style {
    move |_t: &iced::Theme| container::Style {
        background: Some(crate::theme::panel_background(c)),
        ..Default::default()
    }
}

pub fn main_view<'a>(app: &'a App) -> Element<'a, Message> {
    let c = app.colors();
    let mut body_row = row![].height(Length::Fill).width(Length::Fill);
    match app.sidebar_mode() {
        1 => body_row = body_row.push(compact_sidebar(app, c)),
        2 => body_row = body_row.push(sidebar(app, c)),
        _ => {}
    }
    body_row = body_row.push(main_column(app, c));
    let content = container(
        column![header(app, c), body_row, status_bar(app, c)]
            .height(Length::Fill)
            .width(Length::Fill),
    )
    .style(move |_t: &iced::Theme| container::Style {
        background: Some(crate::theme::window_background(c)),
        ..Default::default()
    })
    .width(Length::Fill)
    .height(Length::Fill);

    let mut layers: Vec<Element<'a, Message>> = vec![
        mouse_area(content)
            .on_move(|p| Message::MouseMoved(p))
            .on_press(Message::BackgroundClicked)
            .on_right_press(Message::BackgroundRightClicked)
            .into(),
    ];

    if app.context_menu.is_some() {
        layers.push(
            container(
                mouse_area(container(
                    Space::new().width(Length::Fill).height(Length::Fill),
                ))
                .on_press(Message::CloseContextMenu),
            )
            .width(Length::Fill)
            .height(Length::Fill)
            .into(),
        );
        if let Some(menu) = dialogs::context_menu(app) {
            layers.push(menu);
        }
    }

    if let Some(modal) = &app.modal {
        layers.push(
            container(
                mouse_area(
                    container(Space::new().width(Length::Fill).height(Length::Fill))
                        .style(plain_bg(alpha(c.overlay, 0.92))),
                )
                .on_press(Message::BackdropClicked),
            )
            .width(Length::Fill)
            .height(Length::Fill)
            .into(),
        );
        let modal_el: Element<'a, Message> = match modal {
            crate::app::Modal::Add => dialogs::add_modal(app),
            crate::app::Modal::Settings => dialogs::settings_modal(app),
            crate::app::Modal::SpeedLimit => dialogs::speed_limit_modal(app),
            crate::app::Modal::Rename => dialogs::rename_modal(app),
            crate::app::Modal::ConfirmDelete => dialogs::confirm_delete_modal(app),
            crate::app::Modal::About => dialogs::about_modal(app),
        };
        layers.push(modal_el);
    }

    if app.text_menu.is_some() {
        layers.push(
            container(
                mouse_area(container(
                    Space::new().width(Length::Fill).height(Length::Fill),
                ))
                .on_press(Message::CloseTextMenu),
            )
            .width(Length::Fill)
            .height(Length::Fill)
            .into(),
        );
        if let Some(menu) = dialogs::text_menu(app) {
            layers.push(menu);
        }
    }

    if !app.toasts.is_empty() {
        layers.push(dialogs::toasts(app));
    }

    iced::widget::stack(layers)
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

// ------------------------------------------------------------------ header

fn header<'a>(app: &'a App, c: Colors) -> Element<'a, Message> {
    let has_sel = !app.selected.is_empty();
    let clear_search: Element<'a, Message> = if app.search.is_empty() {
        Space::new().width(0).into()
    } else {
        button(icon("x", 12.0, c.text_faint))
            .on_press(Message::SearchChanged(String::new()))
            .style(btn_style(c, BtnVariant::Icon))
            .padding([5, 6])
            .into()
    };
    let has_resumable = app.items.iter().any(|i| {
        app.selected.contains(&i.id)
            && matches!(
                i.status,
                DlStatus::Paused | DlStatus::Queued | DlStatus::Failed
            )
    });
    let compact = app.window_size.0 < 1040.0;
    let very_compact = app.window_size.0 < 880.0;
    let tool = |ic: &'static str,
                label_s: &str,
                msg: Message,
                variant: BtnVariant,
                enabled: bool,
                show_label: bool|
     -> Element<'a, Message> {
        let fg = if enabled { c.text } else { c.text_faint };
        let ink = if variant == BtnVariant::Primary {
            crate::theme::c(0xFF, 0xFF, 0xFF, 1.0)
        } else {
            fg
        };
        let mut content = row![icon(ic, 16.0, ink)]
            .spacing(7)
            .align_y(Alignment::Center);
        if show_label {
            content = content.push(txt(label_s.to_string(), 13.0, ink));
        }
        button(content)
            .on_press_maybe(if enabled { Some(msg) } else { None })
            .style(btn_style(c, variant))
            .padding(if show_label { [6, 12] } else { [6, 9] })
            .into()
    };
    let icon_btn =
        |ic: &'static str, tip_msg: Message, active: bool, enabled: bool| -> Element<'a, Message> {
            let fg = if active {
                c.accent
            } else if enabled {
                c.text_dim
            } else {
                c.text_faint
            };
            button(icon(ic, 18.0, fg))
                .on_press_maybe(if enabled { Some(tip_msg) } else { None })
                .style(move |_t: &iced::Theme, status: button::Status| {
                    let mut s = btn_style(c, BtnVariant::Icon)(_t, status);
                    if active {
                        s.background = Some(iced::Background::Color(c.accent_soft));
                    }
                    s
                })
                .padding([7, 9])
                .into()
        };
    // Cached handle: re-decoding the PNG from bytes on every frame
    // (the view rebuilds at 60fps while animating) was wasted work.
    static BRAND: std::sync::OnceLock<iced::widget::image::Handle> = std::sync::OnceLock::new();
    let brand = iced::widget::image(
        BRAND
            .get_or_init(|| {
                iced::widget::image::Handle::from_bytes(
                    include_bytes!("../../assets/icons/png/diffract-48.png").to_vec(),
                )
            })
            .clone(),
    )
    .width(30.0)
    .height(30.0);
    let brand_text: Element<'a, Message> = if very_compact {
        Space::new().width(0).into()
    } else {
        txtb("Diffract", 16.0, c.text)
    };
    let search_w = if very_compact {
        160.0
    } else if compact {
        170.0
    } else if app.search.is_empty() {
        184.0
    } else {
        154.0
    };
    let info_btn: Element<'a, Message> = if very_compact {
        Space::new().width(0).into()
    } else {
        icon_btn("info", Message::OpenAbout, false, true)
    };
    column![
        container(
            row![
                brand,
                brand_text,
                Space::new().width(if compact { 8.0 } else { 14.0 }),
                // Simpler header: one Add button (Batch/Torrent/Site/
                // Import live as tabs inside the Add dialog), the
                // selection actions, search, and settings. Sidebar
                // visibility toggles via the panel icon. On narrow
                // windows action labels collapse to icons so nothing
                // clips at the 780px minimum width.
                icon_btn(
                    "sidebar",
                    Message::ToggleSidebar,
                    app.sidebar_mode() != 0,
                    true
                ),
                Space::new().width(4.0),
                tool(
                    "plus",
                    "Add URL",
                    Message::OpenAddModal(AddTab::Url),
                    BtnVariant::Primary,
                    true,
                    true
                ),
                Space::new().width(if compact { 4.0 } else { 10.0 }),
                tool(
                    "pause",
                    "Pause",
                    Message::PauseSelected,
                    BtnVariant::Ghost,
                    has_sel,
                    !compact
                ),
                tool(
                    "play",
                    "Resume",
                    Message::ResumeSelected,
                    BtnVariant::Ghost,
                    has_resumable,
                    !compact
                ),
                tool(
                    "trash",
                    "Delete",
                    Message::DeleteSelectedClicked,
                    BtnVariant::Danger,
                    has_sel,
                    !compact
                ),
                Space::new().width(Length::Fill),
                container(
                    row![
                        icon("search", 15.0, c.text_faint),
                        mouse_area(
                            text_input("Search downloads…", &app.search)
                                .id(iced::widget::Id::new("search"))
                                .on_input(Message::SearchChanged)
                                .on_submit(Message::SearchSubmit)
                                .style(input_style(c))
                                .font(dialogs::ui_font(false))
                                .padding([6, 8])
                                .size(crate::theme::scaled(13.5))
                                .width(Length::Fixed(search_w))
                        )
                        .on_right_press(Message::OpenTextMenu("search")),
                        clear_search,
                    ]
                    .spacing(6)
                    .align_y(Alignment::Center),
                ),
                icon_btn(
                    "gauge",
                    Message::OpenSpeedLimit,
                    app.effective_down_limit() > 0 || app.effective_up_limit() > 0,
                    true
                ),
                icon_btn(
                    "calendar",
                    Message::OpenScheduler,
                    app.settings.scheduler.enabled,
                    true
                ),
                icon_btn("gear", Message::OpenSettings, false, true),
                info_btn,
            ]
            .spacing(if compact { 5 } else { 7 })
            .align_y(Alignment::Center),
        )
        .padding([6, 12])
        .style(panel_bg(c))
        .width(Length::Fill),
        dialogs::hr(c),
    ]
    .width(Length::Fill)
    .into()
}

// ------------------------------------------------------------------ sidebar

fn nav_row<'a>(
    _app: &'a App,
    c: Colors,
    ic: &'static str,
    label_s: &str,
    count: usize,
    active: bool,
    msg: Message,
) -> Element<'a, Message> {
    let fg = if active { c.text } else { c.text_dim };
    let dot = if active {
        crate::theme::c(0xFF, 0xFF, 0xFF, 1.0)
    } else {
        c.text_dim
    };
    button(
        row![
            container(Space::new().width(3.0).height(20.0))
                .style(plain_bg(if active { c.accent } else { Color::TRANSPARENT }))
                .width(3.0),
            icon(ic, 16.0, if active { c.accent } else { fg }),
            txt(label_s.to_string(), 13.0, fg),
            Space::new().width(Length::Fill),
            if count > 0 {
                txt(
                    count.to_string(),
                    12.5,
                    if active { c.accent } else { c.text_faint },
                )
            } else {
                txt("", 12.5, c.text_faint)
            },
        ]
        .spacing(9)
        .align_y(Alignment::Center),
    )
    .on_press(msg)
    .style(move |_t: &iced::Theme, status: button::Status| {
        let mut s = btn_style(c, BtnVariant::Ghost)(_t, status);
        if active {
            s.background = Some(iced::Background::Color(c.selected));
            s.border.color = alpha(c.accent, 0.35);
        } else {
            s.border.color = Color::TRANSPARENT;
        }
        s.border.radius = 9.0.into();
        let _ = dot;
        s
    })
    .padding([5, 8])
    .width(Length::Fill)
    .into()
}

/// Compact (icons-only) sidebar: same filters/categories, 56px wide.
fn compact_sidebar<'a>(app: &'a App, c: Colors) -> Element<'a, Message> {
    let mut items: Vec<Element<'a, Message>> = Vec::new();
    items.push(Space::new().height(SIDEBAR_TOP_SPACER).into());
    let navs: [(NavFilter, &'static str); 5] = [
        (NavFilter::All, "layers"),
        (NavFilter::Active, "download"),
        (NavFilter::Completed, "check"),
        (NavFilter::Paused, "pause"),
        (NavFilter::Failed, "warn"),
    ];
    for (nav, ic) in navs {
        let active = app.filter == nav;
        items.push(
            button(
                container(icon(ic, 18.0, if active { c.accent } else { c.text_dim }))
                    .width(Length::Fill)
                    .align_x(Alignment::Center),
            )
            .on_press(Message::NavSelected(nav))
            .style(move |_t: &iced::Theme, status: button::Status| {
                let mut s = btn_style(c, BtnVariant::Ghost)(_t, status);
                if active {
                    s.background = Some(iced::Background::Color(c.selected));
                    s.border.color = alpha(c.accent, 0.35);
                } else {
                    s.border.color = Color::TRANSPARENT;
                }
                s.border.radius = 9.0.into();
                s
            })
            .padding([8, 0])
            .width(Length::Fill)
            .into(),
        );
    }
    items.push(Space::new().height(12.0).into());
    let mut cat_names: Vec<String> = app
        .settings
        .categories
        .iter()
        .map(|x| x.name.clone())
        .collect();
    for it in &app.items {
        if !it.category.is_empty() && !cat_names.contains(&it.category) {
            cat_names.push(it.category.clone());
        }
    }
    for name in &cat_names {
        let active = app.category_filter.as_deref() == Some(name.as_str());
        let cat_color = app
            .settings
            .categories
            .iter()
            .find(|x| &x.name == name)
            .map(|x| crate::theme::tint(&x.color))
            .unwrap_or(c.text_faint);
        items.push(
            button(
                container(icon(crate::icons::category_icon(name), 19.0, cat_color))
                    .width(Length::Fill)
                    .align_x(Alignment::Center),
            )
            .on_press(Message::CategoryClicked(name.clone()))
            .style(move |_t: &iced::Theme, status: button::Status| {
                let mut s = btn_style(c, BtnVariant::Ghost)(_t, status);
                if active {
                    s.background = Some(iced::Background::Color(c.selected));
                } else {
                    s.border.color = Color::TRANSPARENT;
                }
                s.border.radius = 9.0.into();
                s
            })
            .padding([7, 0])
            .width(Length::Fill)
            .into(),
        );
    }
    if app.settings.scheduler.enabled {
        items.push(Space::new().height(Length::Fill).into());
        items.push(
            container(icon("calendar", 16.0, c.accent))
                .width(Length::Fill)
                .align_x(Alignment::Center)
                .into(),
        );
    }
    let inner = column(items).spacing(3).padding(6).width(Length::Fill);
    row![
        vscroll(inner)
            .style(crate::theme::scrollable_style(c))
            .width(Length::Fixed(56.0))
            .height(Length::Fill),
        dialogs::vr(c)
    ]
    .height(Length::Fill)
    .into()
}

fn sidebar<'a>(app: &'a App, c: Colors) -> Element<'a, Message> {
    let count = |pred: &dyn Fn(&DownloadItem) -> bool| app.items.iter().filter(|i| pred(i)).count();
    let mut col_items: Vec<Element<'a, Message>> = Vec::new();
    col_items.push(Space::new().height(SIDEBAR_TOP_SPACER).into());
    col_items.push(txtb("DOWNLOADS", 12.0, c.text_faint).into());
    let navs: [(NavFilter, &'static str, &'static str, usize); 5] = [
        (NavFilter::All, "layers", "All downloads", app.items.len()),
        (
            NavFilter::Active,
            "download",
            "Downloading",
            count(&|i| i.status.is_active()),
        ),
        (
            NavFilter::Completed,
            "check",
            "Completed",
            count(&|i| i.status.is_done()),
        ),
        (
            NavFilter::Paused,
            "pause",
            "Paused",
            count(&|i| i.status == DlStatus::Paused || i.status == DlStatus::Queued),
        ),
        (
            NavFilter::Failed,
            "warn",
            "Failed",
            count(&|i| i.status == DlStatus::Failed),
        ),
    ];
    for (nav, ic, label_s, n) in navs {
        col_items.push(nav_row(
            app,
            c,
            ic,
            label_s,
            n,
            app.filter == nav,
            Message::NavSelected(nav),
        ));
    }
    col_items.push(Space::new().height(10.0).into());
    col_items.push(
        row![
            txtb("CATEGORIES", 12.0, c.text_faint),
            Space::new().width(Length::Fill),
            button(icon("plus", 13.0, c.text_faint))
                .on_press(Message::OpenSettingsPage(SettingsPage::Categories))
                .style(btn_style(c, BtnVariant::Icon))
                .padding([2, 5]),
        ]
        .align_y(Alignment::Center)
        .into(),
    );
    // category counts
    let mut cat_names: Vec<String> = app
        .settings
        .categories
        .iter()
        .map(|x| x.name.clone())
        .collect();
    for it in &app.items {
        if !it.category.is_empty() && !cat_names.contains(&it.category) {
            cat_names.push(it.category.clone());
        }
    }
    for name in &cat_names {
        let n = app.items.iter().filter(|i| &i.category == name).count();
        let active = app.category_filter.as_deref() == Some(name.as_str());
        let cat_color = app
            .settings
            .categories
            .iter()
            .find(|x| &x.name == name)
            .map(|x| crate::theme::tint(&x.color))
            .unwrap_or(c.text_faint);
        col_items.push(
            button(
                row![
                    container(icon(crate::icons::category_icon(name), 16.0, cat_color))
                        .width(18.0)
                        .align_x(Alignment::Center),
                    txt(name.clone(), 13.0, if active { c.text } else { c.text_dim }),
                    Space::new().width(Length::Fill),
                    txt(
                        n.to_string(),
                        12.5,
                        if active { c.accent } else { c.text_faint }
                    ),
                ]
                .spacing(9)
                .align_y(Alignment::Center),
            )
            .on_press(Message::CategoryClicked(name.clone()))
            .style(move |_t: &iced::Theme, status: button::Status| {
                let mut s = btn_style(c, BtnVariant::Ghost)(_t, status);
                if active {
                    s.background = Some(iced::Background::Color(c.selected));
                    s.border.color = alpha(c.accent, 0.35);
                } else {
                    s.border.color = Color::TRANSPARENT;
                }
                s.border.radius = 9.0.into();
                s
            })
            .padding([5, 8])
            .width(Length::Fill)
            .into(),
        );
    }
    // tags
    let mut tags: Vec<String> = Vec::new();
    for it in &app.items {
        for t in &it.tags {
            if !tags.contains(t) {
                tags.push(t.clone());
            }
        }
    }
    tags.sort();
    if !tags.is_empty() {
        col_items.push(Space::new().height(10.0).into());
        col_items.push(txtb("TAGS", 12.0, c.text_faint).into());
        for t in &tags {
            let n = app.items.iter().filter(|i| i.tags.contains(t)).count();
            let active = app.tag_filter.as_deref() == Some(t.as_str());
            col_items.push(nav_row(
                app,
                c,
                "tag",
                t,
                n,
                active,
                Message::TagClicked(t.clone()),
            ));
        }
    }
    col_items.push(Space::new().height(Length::Fill).into());
    if app.settings.scheduler.enabled {
        let mode = app.settings.scheduler.current_mode();
        let (ic, lab) = if mode == crate::settings::SCHED_PAUSE {
            ("pause", "Scheduler: paused hours")
        } else if mode == crate::settings::SCHED_LIMIT {
            ("gauge", "Scheduler: speed limit")
        } else {
            ("calendar", "Scheduler: normal hours")
        };
        col_items.push(
            row![
                icon(ic, 14.0, c.accent),
                txt(lab.to_string(), 12.5, c.text_dim)
            ]
            .spacing(7)
            .align_y(Alignment::Center)
            .into(),
        );
    }
    let inner = column(col_items).spacing(2).padding(8).width(Length::Fill);
    row![
        vscroll(inner)
            .style(crate::theme::scrollable_style(c))
            .width(Length::Fixed(
                app.settings.sidebar_width.clamp(150.0, 360.0)
            ))
            .height(Length::Fill),
        dialogs::resize_divider(c, "sidebar"),
    ]
    .height(Length::Fill)
    .into()
}

// ------------------------------------------------------------------ list

/// Text/layout scale currently in effect (zoom × font size). Fixed
/// column widths and row heights use this so labels and status pills
/// never clip when the user enlarges text or zooms the UI.
fn ui_scale() -> f32 {
    (crate::theme::zoom() * crate::theme::font_scale()).clamp(0.7, 2.6)
}

fn col_base_width(key: &str) -> f32 {
    match key {
        "name" => 0.0,
        "progress" => 116.0,
        "size" => 82.0,
        "downloaded" => 144.0,
        "speed" => 92.0,
        "eta" => 76.0,
        "status" => 112.0,
        "added" => 128.0,
        "category" => 112.0,
        "tags" => 150.0,
        _ => 100.0,
    }
}

fn col_width(key: &str, scale: f32) -> Length {
    // Name is Fill and gets the full remaining width; the fixed columns
    // were trimmed so Name stays comfortably wide.
    if key == "name" {
        Length::Fill
    } else {
        Length::Fixed(col_base_width(key) * scale)
    }
}

fn row_action_width(scale: f32) -> f32 {
    30.0 * scale.clamp(0.9, 1.5)
}

/// Visible columns for the current window width. If the selected columns
/// would squeeze the Name column below a readable width (small windows),
/// lower-priority columns are hidden automatically; explicit ordering/
/// selection from Settings is otherwise respected.
fn layout_columns(app: &App) -> Vec<&'static str> {
    let scale = ui_scale();
    let mut cols = app.settings.visible_column_set();
    let side = match app.sidebar_mode() {
        1 => 56.0 + 7.0,
        2 => app.settings.sidebar_width.clamp(150.0, 360.0) + 7.0,
        _ => 0.0,
    };
    let avail = (app.window_size.0 - side - 16.0).max(220.0);
    let action = row_action_width(scale) + 4.0;
    let fixed_sum = |cols: &[&'static str]| -> f32 {
        cols.iter()
            .filter(|k| **k != "name")
            .map(|k| col_base_width(k) * scale)
            .sum::<f32>()
            + cols.len() as f32 * 4.0
            + action
            + 22.0
    };
    const DROP: [&str; 7] = [
        "tags",
        "category",
        "added",
        "size",
        "eta",
        "downloaded",
        "speed",
    ];
    while cols.len() > 3 && avail - fixed_sum(&cols) < 120.0 * scale {
        match DROP.iter().find_map(|d| cols.iter().position(|c| c == d)) {
            Some(pos) => {
                cols.remove(pos);
            }
            None => break,
        }
    }
    cols
}

fn col_label(key: &str) -> &'static str {
    match key {
        "name" => "Name",
        "progress" => "Progress",
        "size" => "Size",
        "downloaded" => "Done / Total",
        "speed" => "Speed",
        "eta" => "Time left",
        "status" => "Status",
        "added" => "Date added",
        "category" => "Category",
        "tags" => "Tags",
        _ => "",
    }
}

fn col_field(key: &str) -> Option<SortField> {
    match key {
        "name" => Some(SortField::Name),
        "progress" => Some(SortField::Progress),
        "size" => Some(SortField::Size),
        "downloaded" => Some(SortField::Downloaded),
        "speed" => Some(SortField::Speed),
        "eta" => Some(SortField::Eta),
        "status" => Some(SortField::Status),
        "added" => Some(SortField::Added),
        "category" => Some(SortField::Category),
        _ => None,
    }
}

fn list_header<'a>(app: &'a App, c: Colors) -> Element<'a, Message> {
    // Mirrors the row layout exactly: left padding 6, a 3px accent
    // gutter, 4px cell spacing, right padding 8. That keeps every
    // header label aligned with its cell (previously the 6px button
    // padding shifted labels away from row values).
    let scale = ui_scale();
    let mut cells: Vec<Element<'a, Message>> = Vec::new();
    cells.push(Space::new().width(3.0).into());
    for key in layout_columns(app) {
        let field = col_field(key);
        let sorted = field.is_some() && app.sort_field == field.unwrap();
        let arrow = if sorted {
            if app.sort_asc { " ↑" } else { " ↓" }
        } else {
            ""
        };
        let lab = format!("{}{}", col_label(key), arrow);
        // Plain labels, not pill buttons: a full-width sort button
        // painted a giant rounded hover bar over the Name column and
        // clipped cramped labels at larger font/zoom settings. The
        // whole cell stays clickable via a MouseArea.
        let cell = container(txt(lab, 12.5, if sorted { c.accent } else { c.text_dim }))
            .padding([6, 0])
            .width(col_width(key, scale))
            .align_y(Alignment::Center);
        let el: Element<'a, Message> = if let Some(f) = field {
            mouse_area(cell).on_press(Message::SortClicked(f)).into()
        } else {
            cell.into()
        };
        cells.push(el);
    }
    cells.push(Space::new().width(row_action_width(scale)).into());
    container(column![
        row(cells)
            .spacing(4)
            .align_y(Alignment::Center)
            .padding(iced::Padding {
                top: 2.0,
                right: 8.0,
                bottom: 2.0,
                left: 6.0,
            }),
        dialogs::hr(c),
    ])
    .style(plain_bg(alpha(c.panel, 0.6)))
    .into()
}

fn file_badge<'a>(item: &'a DownloadItem, _c: Colors, scale: f32) -> Element<'a, Message> {
    let bs = scale.clamp(0.85, 1.8);
    let kind = util::file_kind(&item.filename);
    let col = crate::theme::kind_color(kind);
    let inner: Element<'a, Message> = if matches!(
        item.kind,
        crate::model::SourceKind::Torrent | crate::model::SourceKind::Magnet
    ) {
        icon("magnet", 17.0, col)
    } else if matches!(
        item.kind,
        crate::model::SourceKind::Hls | crate::model::SourceKind::YtDlp
    ) {
        icon("play", 15.0, col)
    } else {
        let ext = util::ext_of(&item.filename);
        let label_s = if ext.is_empty() {
            "•••".to_string()
        } else {
            ext.chars().take(4).collect::<String>().to_ascii_uppercase()
        };
        txtb(label_s, 12.0, col).into()
    };
    container(inner)
        .width(38.0 * bs)
        .height(28.0 * bs)
        .align_x(Alignment::Center)
        .align_y(Alignment::Center)
        .style(move |_t: &iced::Theme| container::Style {
            background: Some(iced::Background::Color(alpha(col, 0.14))),
            border: iced::Border {
                color: alpha(col, 0.38),
                width: 1.0,
                radius: 9.0.into(),
            },
            ..Default::default()
        })
        .into()
}

/// Inline pause/resume (or open, for finished downloads) button at the
/// right edge of every row, FDM-style.
fn row_action_button<'a>(item: &'a DownloadItem, c: Colors, scale: f32) -> Element<'a, Message> {
    let (ic, action, color) = match item.status {
        DlStatus::Downloading | DlStatus::Probing | DlStatus::Checking | DlStatus::Seeding => {
            ("pause", ContextAction::Pause, c.text_dim)
        }
        DlStatus::Paused | DlStatus::Queued | DlStatus::Failed => {
            ("play", ContextAction::Resume, c.accent)
        }
        DlStatus::Completed => ("external", ContextAction::Open, c.text_dim),
    };
    let sz = (15.0 * scale).clamp(14.0, 20.0);
    let pad = (5.0 * scale).clamp(4.0, 7.0);
    container(
        button(icon(ic, sz, color))
            .on_press(Message::ItemAction(item.id.clone(), action))
            .style(move |_t: &iced::Theme, status: button::Status| {
                let mut s = btn_style(c, BtnVariant::Icon)(_t, status);
                s.border = iced::Border {
                    color: alpha(c.text, 0.14),
                    width: 1.0,
                    radius: 999.0.into(),
                };
                s
            })
            .padding([pad, pad]),
    )
    .width(Length::Fixed(row_action_width(scale)))
    .align_x(Alignment::Center)
    .into()
}

fn status_color(c: Colors, item: &DownloadItem) -> Color {
    match item.status {
        DlStatus::Downloading | DlStatus::Probing | DlStatus::Checking => c.accent,
        DlStatus::Seeding => crate::theme::c(0x34, 0xD3, 0x99, 1.0),
        DlStatus::Completed => c.success,
        DlStatus::Failed => c.danger,
        DlStatus::Paused => c.warn,
        DlStatus::Queued => c.text_faint,
    }
}

fn progress_bar_cell<'a>(
    _app: &'a App,
    item: &'a DownloadItem,
    c: Colors,
    scale: f32,
) -> Element<'a, Message> {
    let frac = item.display_progress.clamp(0.0, 1.0);
    let col_w = 118.0 * scale;
    let pct_w = 34.0 * scale;
    let bar_w = (col_w - pct_w - 6.0).max(24.0);
    let bar_h = (6.0 * scale).clamp(6.0, 10.0);
    let fill_w = (bar_w * frac as f32).max(0.0);
    let fill_color = match item.status {
        DlStatus::Completed => c.success,
        DlStatus::Failed => c.danger,
        DlStatus::Paused => c.warn,
        DlStatus::Seeding => crate::theme::c(0x34, 0xD3, 0x99, 1.0),
        _ => c.accent,
    };
    let fill: Element<'a, Message> = if fill_w > 0.5 {
        container(Space::new().width(fill_w).height(bar_h))
            .style(move |_t: &iced::Theme| container::Style {
                background: Some(iced::Background::Color(fill_color)),
                border: iced::Border {
                    radius: 999.0.into(),
                    ..Default::default()
                },
                ..Default::default()
            })
            .height(Length::Fill)
            .into()
    } else {
        Space::new().width(0).into()
    };
    row![
        container(fill)
            .width(bar_w)
            .height(bar_h)
            .style(move |_t: &iced::Theme| container::Style {
                background: Some(iced::Background::Color(alpha(
                    mix(c.text_faint, c.panel_hover, 0.4),
                    0.32,
                ))),
                border: iced::Border {
                    radius: 999.0.into(),
                    ..Default::default()
                },
                ..Default::default()
            }),
        container(txt(
            format!("{:.0}%", frac * 100.0),
            12.0,
            if item.status == DlStatus::Completed {
                c.success
            } else {
                c.text_dim
            },
        ))
        .width(pct_w),
    ]
    .spacing(6)
    .align_y(Alignment::Center)
    .width(Length::Fixed(col_w))
    .into()
}

/// Spacer at the top of both sidebars so their first item lines up
/// with the first download row, not with the list header row
/// (previously the selected nav row sat in the header band).
const SIDEBAR_TOP_SPACER: f32 = 24.0;

fn download_row<'a>(app: &'a App, item: &'a DownloadItem, c: Colors) -> Element<'a, Message> {
    let scale = ui_scale();
    let selected = app.selected.contains(&item.id);
    let focused = app.focused.as_deref() == Some(item.id.as_str());
    let hover_amt = app.hover_anim.get(&item.id).copied().unwrap_or(0.0);
    let born_e = app.row_entrance(&item.id);
    let detail_raw: String = match item.status {
        DlStatus::Failed => {
            if item.error.is_empty() {
                "Failed".to_string()
            } else {
                item.error.clone()
            }
        }
        DlStatus::Completed => {
            if !item.comment.is_empty() {
                item.comment.clone()
            } else if !item.tags.is_empty() {
                format!("Tags: {}", item.tags.join(", "))
            } else if let Some(host) = util::url_host(&item.url) {
                format!("From {host}")
            } else {
                "Ready to open".to_string()
            }
        }
        DlStatus::Paused => format!("Paused at {:.0}%", item.progress() * 100.0),
        DlStatus::Queued => "Waiting to start".to_string(),
        DlStatus::Seeding => format!(
            "Seeding · {} peers · ↑ {}",
            item.peers,
            util::format_speed(item.display_speed)
        ),
        DlStatus::Checking => "Checking existing data…".to_string(),
        DlStatus::Probing => "Probing server…".to_string(),
        DlStatus::Downloading => {
            if item.peers > 0 {
                format!("{} peers", item.peers)
            } else if let Some(host) = util::url_host(&item.url) {
                host
            } else {
                "Downloading".to_string()
            }
        }
    };
    let detail_color = if item.status == DlStatus::Failed {
        c.danger
    } else {
        c.text_faint
    };
    let name_chars = (88.0 / scale).max(18.0) as usize;
    let detail_chars = (76.0 / scale).max(16.0) as usize;
    let mut cells: Vec<Element<'a, Message>> = Vec::new();
    cells.push(
        container(Space::new().width(3.0).height(22.0))
            .style(plain_bg(if selected {
                c.accent
            } else {
                Color::TRANSPARENT
            }))
            .width(3.0)
            .into(),
    );
    for key in layout_columns(app) {
        let el: Element<'a, Message> = match key {
            "name" => row![
                file_badge(item, c, scale),
                column![
                    txtb(util::ellipsize(&item.filename, name_chars), 13.0, c.text),
                    txt(
                        util::ellipsize(&detail_raw, detail_chars),
                        12.0,
                        detail_color
                    ),
                ]
                .spacing(1)
                .width(Length::Fill),
            ]
            .spacing(10)
            .align_y(Alignment::Center)
            .width(Length::Fill)
            .into(),
            "progress" => progress_bar_cell(app, item, c, scale),
            "size" => container(txt(
                if item.total_size > 0 {
                    util::format_bytes(item.total_size)
                } else {
                    "—".to_string()
                },
                12.5,
                c.text_dim,
            ))
            .width(col_width(key, scale))
            .into(),
            "downloaded" => {
                let done = util::format_bytes(item.downloaded);
                let total = if item.total_size > 0 {
                    util::format_bytes(item.total_size)
                } else {
                    "—".to_string()
                };
                container(txt(
                    format!("{done} / {total}"),
                    12.2,
                    if item.status == DlStatus::Completed {
                        c.success
                    } else {
                        c.text_dim
                    },
                ))
                .width(col_width(key, scale))
                .into()
            }
            "speed" => container(txt(
                if item.status.is_active() {
                    util::format_speed(item.display_speed)
                } else {
                    "—".to_string()
                },
                12.5,
                if item.status.is_active() {
                    c.accent
                } else {
                    c.text_dim
                },
            ))
            .width(col_width(key, scale))
            .into(),
            "eta" => container(txt(
                if item.status == DlStatus::Downloading {
                    let eta = if item.display_speed > 1.0 && item.total_size > item.downloaded {
                        (item.total_size - item.downloaded) as f64 / item.display_speed
                    } else {
                        f64::NAN
                    };
                    util::format_eta(eta)
                } else {
                    "—".to_string()
                },
                12.5,
                c.text_dim,
            ))
            .width(col_width(key, scale))
            .into(),
            "status" => {
                let sc = status_color(c, item);
                let dot = (6.0 * scale).clamp(6.0, 9.0);
                let pad_x = (7.0 * scale).clamp(7.0, 12.0);
                let pad_y = (2.0 * scale).clamp(2.0, 5.0);
                container(
                    container(
                        row![
                            container(Space::new().width(dot).height(dot))
                                .style(plain_bg(sc))
                                .width(dot)
                                .height(dot),
                            txt(item.status.label().to_string(), 11.5, sc),
                        ]
                        .spacing((5.0 * scale).clamp(5.0, 8.0))
                        .align_y(Alignment::Center),
                    )
                    .padding(iced::Padding {
                        top: pad_y,
                        right: pad_x,
                        bottom: pad_y,
                        left: pad_x,
                    })
                    .style(move |_t: &iced::Theme| container::Style {
                        background: Some(iced::Background::Color(alpha(sc, 0.12))),
                        border: iced::Border {
                            color: alpha(sc, 0.30),
                            width: 1.0,
                            radius: 999.0.into(),
                        },
                        ..Default::default()
                    }),
                )
                .width(col_width(key, scale))
                .into()
            }
            "added" => container(txt(util::format_datetime(item.added_at), 12.0, c.text_dim))
                .width(col_width(key, scale))
                .into(),
            "category" => container(txt(
                if item.category.is_empty() {
                    "—".to_string()
                } else {
                    item.category.clone()
                },
                12.0,
                c.text_dim,
            ))
            .width(col_width(key, scale))
            .into(),
            "tags" => container(txt(item.tags.join(", "), 12.0, c.text_dim))
                .width(col_width(key, scale))
                .into(),
            _ => txt("", 12.0, c.text).into(),
        };
        cells.push(el);
    }
    cells.push(row_action_button(item, c, scale));
    let row_h = (if app.settings.compact_view {
        30.0
    } else {
        40.0
    }) * scale;
    let bg = if selected {
        mix(c.selected, c.panel, 0.25)
    } else {
        mix(c.panel, c.panel_hover, hover_amt * 0.8)
    };
    let border_col = if focused {
        c.border_strong
    } else if selected {
        alpha(c.accent, 0.35)
    } else {
        Color::TRANSPARENT
    };
    let left_pad = 6.0 + (1.0 - born_e) * 12.0;
    container(
        mouse_area(
            container(row(cells).spacing(4).align_y(Alignment::Center))
                .align_y(Alignment::Center)
                .height(row_h)
                .padding(iced::Padding {
                    top: 2.0,
                    right: 8.0,
                    bottom: 2.0,
                    left: left_pad,
                })
                .style(move |_t: &iced::Theme| container::Style {
                    background: Some(iced::Background::Color(bg)),
                    border: iced::Border {
                        color: border_col,
                        width: 1.0,
                        radius: 10.0.into(),
                    },
                    ..Default::default()
                })
                .width(Length::Fill),
        )
        .on_press(Message::RowClicked(item.id.clone()))
        .on_right_press(Message::RowRightClicked(item.id.clone()))
        .on_enter(Message::RowHover(Some(item.id.clone())))
        .on_exit(Message::RowHover(None)),
    )
    .width(Length::Fill)
    .into()
}

/// Vertical pitch of one download row (row height + column spacing),
/// used for windowed rendering math. Must match download_row.
fn row_pitch(app: &App) -> f32 {
    let row_h = (if app.settings.compact_view {
        30.0
    } else {
        40.0
    }) * ui_scale();
    row_h + 2.0
}

fn main_column<'a>(app: &'a App, c: Colors) -> Element<'a, Message> {
    let visible = app.visible_items();
    let mut rows: Vec<Element<'a, Message>> = Vec::new();
    if visible.is_empty() {
        let badge = container(icon("download", 34.0, c.accent))
            .padding(16)
            .style(move |_t: &iced::Theme| container::Style {
                background: Some(iced::Background::Color(c.accent_soft)),
                border: iced::Border {
                    color: alpha(c.accent, 0.28),
                    width: 1.0,
                    radius: 999.0.into(),
                },
                ..Default::default()
            });
        rows.push(
            container(
                column![
                    badge,
                    txtb("No downloads yet", 18.0, c.text),
                    txt("Add a link, torrent or magnet to get started — or drop files/links onto this window.", 12.5, c.text_dim),
                    Space::new().height(2.0),
                    dialogs::btn_primary("Add download", c, Message::OpenAddModal(AddTab::Url)),
                    txt_dim("Ctrl+N to add  ·  Ctrl+F to search", 12.0, c),
                ].spacing(10).align_x(Alignment::Center),
            )
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(Alignment::Center)
            .align_y(Alignment::Center)
            .into(),
        );
    } else if app.settings.group_by_category {
        // group by category preserving sorted order within groups
        let mut groups: Vec<(String, Vec<&DownloadItem>)> = Vec::new();
        for it in &visible {
            let key = if it.category.is_empty() {
                "Uncategorized".to_string()
            } else {
                it.category.clone()
            };
            match groups.iter_mut().find(|(k, _)| *k == key) {
                Some((_, v)) => v.push(it),
                None => groups.push((key, vec![it])),
            }
        }
        groups.sort_by(|a, b| a.0.cmp(&b.0));
        for (name, items) in groups {
            let total: u64 = items.iter().map(|i| i.total_size).sum();
            rows.push(
                container(
                    row![
                        txtb(name.clone(), 12.0, c.text),
                        txt(
                            format!("{} items · {}", items.len(), util::format_bytes(total)),
                            12.5,
                            c.text_dim
                        ),
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center),
                )
                .padding([6, 12])
                .style(plain_bg(alpha(c.panel_hover, 0.55)))
                .width(Length::Fill)
                .into(),
            );
            for it in items {
                rows.push(download_row(app, it, c));
            }
        }
    } else {
        // Windowed rendering for large lists: Iced's scrollable
        // builds every child on every frame, so a 300-row list cost
        // ~30ms per rebuild (visible as jank + idle CPU). Beyond
        // 120 rows we render only the viewport window (plus a
        // buffer) between two spacers that preserve the exact
        // scroll height. Grouped mode keeps full rendering.
        let pitch = row_pitch(app);
        let (start, end) = if visible.len() > 120 {
            let reserved = 57.0
                + 36.0
                + 34.0
                + if app.settings.show_bottom_panel && app.focused_item().is_some() {
                    app.settings.bottom_panel_height + 42.0
                } else {
                    0.0
                };
            let viewport_h = (app.window_size.1 - reserved).max(300.0);
            let first = (app.list_scroll / pitch).floor().max(0.0) as usize;
            let start = first.saturating_sub(6).min(visible.len());
            let count = (viewport_h / pitch).ceil() as usize + 16;
            (start, (start + count).min(visible.len()))
        } else {
            (0, visible.len())
        };
        if start > 0 {
            rows.push(Space::new().height(start as f32 * pitch).into());
        }
        for it in &visible[start..end] {
            rows.push(download_row(app, it, c));
        }
        if end < visible.len() {
            rows.push(
                Space::new()
                    .height((visible.len() - end) as f32 * pitch)
                    .into(),
            );
        }
    }
    // The empty state must not live inside the scrollable: a Fill
    // child of scroll content collapses to the top. Give it the
    // full list area so it truly centers on screen.
    let list_area = if visible.is_empty() {
        let empty = rows
            .into_iter()
            .next()
            .unwrap_or_else(|| txt("", 12.5, c.text_dim));
        column![list_header(app, c), empty]
            .height(Length::Fill)
            .width(Length::Fill)
    } else {
        column![
            list_header(app, c),
            vscroll(
                column(rows)
                    .spacing(2)
                    .padding(iced::Padding {
                        top: 4.0,
                        right: 4.0,
                        bottom: 8.0,
                        left: 4.0
                    })
                    .width(Length::Fill)
            )
            .style(crate::theme::scrollable_style(c))
            .on_scroll(|vp| Message::ListScrolled(vp.absolute_offset().y))
            .height(Length::Fill)
            .width(Length::Fill),
        ]
        .height(Length::Fill)
    };
    let mut col = column![list_area].height(Length::Fill).width(Length::Fill);
    // The details panel only takes up space once something is
    // selected (previously its empty 212px placeholder always ate a
    // third of the window, cluttering the simple default view).
    if app.settings.show_bottom_panel && app.focused_item().is_some() {
        col = col.push(bottom_panel(app, c));
    }
    col.width(Length::Fill).height(Length::Fill).into()
}

// ------------------------------------------------------------------ bottom panel

fn def_row<'a>(label_s: &str, value: impl Into<String>, c: Colors) -> Element<'a, Message> {
    let scale = ui_scale();
    // Detail values are single-line and clipped inside their own column:
    // long URLs/magnets used to wrap across the neighbouring column and
    // overlap the rows below. Full values remain in Resources / Log / Copy.
    let raw = value.into();
    let max_chars = (46.0 / scale).max(18.0) as usize;
    let shown = util::ellipsize(&raw, max_chars);
    row![
        container(txt(label_s.to_string(), 12.0, c.text_faint)).width(Length::Fixed(104.0 * scale)),
        container(txt(shown, 12.5, c.text))
            .width(Length::Fill)
            .clip(true),
    ]
    .spacing(10)
    .align_y(Alignment::Center)
    .into()
}

fn bottom_panel<'a>(app: &'a App, c: Colors) -> Element<'a, Message> {
    let tab = app.settings.bottom_tab.clone();
    let tab_btn = |id: &'static str, label_s: &str, ic: &'static str| -> Element<'a, Message> {
        let active = tab == id;
        button(
            row![
                icon(ic, 13.0, if active { c.accent } else { c.text_dim }),
                txt(
                    label_s.to_string(),
                    12.0,
                    if active { c.text } else { c.text_dim }
                )
            ]
            .spacing(6)
            .align_y(Alignment::Center),
        )
        .on_press(Message::BottomTabSelected(id.to_string()))
        .style(move |_t: &iced::Theme, status: button::Status| {
            let mut s = btn_style(c, BtnVariant::Ghost)(_t, status);
            if active {
                s.background = Some(iced::Background::Color(c.accent_soft));
            }
            s.border.color = Color::TRANSPARENT;
            s
        })
        .padding([5, 10])
        .into()
    };
    let header_row = row![
        tab_btn("general", "General", "info"),
        tab_btn("stats", "Statistics", "chart"),
        tab_btn("resources", "Resources", "globe"),
        tab_btn("files", "Files", "layers"),
        tab_btn("log", "Log", "list"),
        Space::new().width(Length::Fill),
        button(icon("x", 14.0, c.text_faint))
            .on_press(Message::HideBottomPanel)
            .style(btn_style(c, BtnVariant::Icon))
            .padding([4, 6]),
    ]
    .spacing(6)
    .align_y(Alignment::Center);
    let body: Element<'a, Message> = match app.focused_item() {
        None => container(
            column![
                txtb("Nothing selected", 13.0, c.text_dim),
                txt(
                    "Select a download to see its details, statistics, resources and log.",
                    12.0,
                    c.text_dim
                ),
            ]
            .spacing(4),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .align_y(Alignment::Center)
        .padding([10, 16])
        .into(),
        Some(item) => match tab.as_str() {
            "stats" => stats_tab(app, item, c),
            "resources" => resources_tab(app, item, c),
            "files" => files_tab(app, item, c),
            "log" => log_tab(app, item, c),
            _ => general_tab(app, item, c),
        },
    };
    let body_h = app
        .settings
        .bottom_panel_height
        .clamp(170.0, (app.window_size.1 * 0.68).max(180.0));
    // Thin draggable strip along the top edge: drag to resize the
    // details panel (persisted in settings.bottom_panel_height).
    let grip = mouse_area(
        container(
            container(Space::new().width(Length::Fill).height(1.0)).style(plain_bg(c.border)),
        )
        .padding([3, 0])
        .width(Length::Fill),
    )
    .on_press(Message::SidebarResizePress("bottom"));
    column![
        grip,
        container(header_row).padding([5, 10]).style(panel_bg(c)),
        container(body)
            .height(Length::Fixed(body_h))
            .width(Length::Fill),
    ]
    .width(Length::Fill)
    .into()
}

fn item_action_btn<'a>(
    _app: &'a App,
    item: &'a DownloadItem,
    ic: &'static str,
    label_s: &str,
    action: ContextAction,
    c: Colors,
) -> Element<'a, Message> {
    button(
        row![
            icon(ic, 14.0, c.text_dim),
            txt(label_s.to_string(), 12.5, c.text)
        ]
        .spacing(6)
        .align_y(Alignment::Center),
    )
    .on_press(Message::ItemAction(item.id.clone(), action))
    .style(btn_style(c, BtnVariant::Ghost))
    .padding([6, 12])
    .into()
}

fn general_tab<'a>(app: &'a App, item: &'a DownloadItem, c: Colors) -> Element<'a, Message> {
    let mut rows: Vec<Element<'a, Message>> = Vec::new();
    rows.push(def_row(
        "Status",
        format!(
            "{}{}",
            item.status.label(),
            if item.error.is_empty() {
                String::new()
            } else {
                format!(" — {}", item.error)
            }
        ),
        c,
    ));
    rows.push(def_row("Source", item.kind.label().to_string(), c));
    rows.push(def_row("URL", item.url.clone(), c));
    if !item.mirrors.is_empty() {
        rows.push(def_row(
            "Mirrors",
            format!("{} additional", item.mirrors.len()),
            c,
        ));
    }
    rows.push(def_row("Filename", item.filename.clone(), c));
    rows.push(def_row(
        "Folder",
        item.folder.to_string_lossy().into_owned(),
        c,
    ));
    rows.push(def_row(
        "Size",
        if item.total_size > 0 {
            util::format_bytes(item.total_size)
        } else {
            "unknown".to_string()
        },
        c,
    ));
    rows.push(def_row(
        "Downloaded",
        util::format_bytes(item.downloaded),
        c,
    ));
    if matches!(
        item.kind,
        crate::model::SourceKind::Torrent | crate::model::SourceKind::Magnet
    ) {
        rows.push(def_row("Uploaded", util::format_bytes(item.uploaded), c));
        rows.push(def_row(
            "Peers / seeds",
            format!("{} / {}", item.peers, item.seeds),
            c,
        ));
        if !item.info_hash.is_empty() {
            rows.push(def_row("Info hash", item.info_hash.clone(), c));
        }
    }
    rows.push(def_row("Added", util::format_datetime(item.added_at), c));
    if let Some(done) = item.completed_at {
        rows.push(def_row("Completed", util::format_datetime(done), c));
    }
    rows.push(def_row(
        "Category",
        if item.category.is_empty() {
            "—".to_string()
        } else {
            item.category.clone()
        },
        c,
    ));
    rows.push(def_row(
        "Tags",
        if item.tags.is_empty() {
            "—".to_string()
        } else {
            item.tags.join(", ")
        },
        c,
    ));
    if !item.comment.is_empty() {
        rows.push(def_row("Comment", item.comment.clone(), c));
    }
    rows.push(def_row(
        "Priority",
        match item.priority {
            -1 => "Low",
            1 => "High",
            _ => "Normal",
        }
        .to_string(),
        c,
    ));
    rows.push(def_row(
        "Connections",
        if item.connections == 0 {
            format!("default ({})", app.settings.max_connections)
        } else {
            item.connections.to_string()
        },
        c,
    ));
    if item.speed_limit > 0 {
        rows.push(def_row(
            "Speed limit",
            util::format_speed(item.speed_limit as f64),
            c,
        ));
    }
    if let Some((algo, val)) = &item.checksum {
        rows.push(def_row("Checksum", format!("{algo}:{val}"), c));
    }
    if !item.final_url.is_empty() && item.final_url != item.url {
        rows.push(def_row("Final URL", item.final_url.clone(), c));
    }
    let actions = row![
        item_action_btn(app, item, "external", "Open", ContextAction::Open, c),
        item_action_btn(
            app,
            item,
            "pane",
            "Open in Pane",
            ContextAction::OpenInPane,
            c
        ),
        item_action_btn(app, item, "link", "Copy URL", ContextAction::CopyUrl, c),
        if item.checksum.is_some() {
            item_action_btn(
                app,
                item,
                "check",
                "Verify checksum",
                ContextAction::VerifyChecksum,
                c,
            )
        } else {
            txt("", 12.0, c.text).into()
        },
    ]
    .spacing(8);
    // Two-column details so everything fits without scrolling; actions pinned.
    let half = rows.len().div_ceil(2);
    let mut left: Vec<Element<'a, Message>> = Vec::new();
    let mut right: Vec<Element<'a, Message>> = Vec::new();
    for (i, r) in rows.into_iter().enumerate() {
        if i < half {
            left.push(r);
        } else {
            right.push(r);
        }
    }
    vscroll(
        column![
            row![
                column(left).spacing(3).width(Length::Fill),
                column(right).spacing(3).width(Length::Fill),
            ]
            .spacing(24),
            actions,
        ]
        .spacing(8)
        .padding([8, 14]),
    )
    .style(crate::theme::scrollable_style(c))
    .height(Length::Fill)
    .into()
}

fn stat_tile<'a>(label_s: &str, value: String, c: Colors) -> Element<'a, Message> {
    container(
        column![
            txt(label_s.to_string(), 12.0, c.text_faint),
            txtb(value, 15.0, c.text),
        ]
        .spacing(2),
    )
    .padding([8, 12])
    .style(move |_t: &iced::Theme| container::Style {
        background: Some(iced::Background::Color(alpha(c.panel_hover, 0.6))),
        border: iced::Border {
            color: c.border,
            width: 1.0,
            radius: 10.0.into(),
        },
        ..Default::default()
    })
    .width(Length::Fixed(146.0))
    .into()
}

fn stats_tab<'a>(app: &'a App, item: &'a DownloadItem, c: Colors) -> Element<'a, Message> {
    let total_down: u64 = app.items.iter().map(|i| i.downloaded).sum();
    let total_up: u64 = app.items.iter().map(|i| i.uploaded).sum();
    let session_secs = app.session_started().elapsed().as_secs_f64().max(1.0);
    let avg = total_down as f64 / session_secs;
    let active = app.items.iter().filter(|i| i.status.is_active()).count();
    let completed = app.items.iter().filter(|i| i.status.is_done()).count();
    let failed = app
        .items
        .iter()
        .filter(|i| i.status == DlStatus::Failed)
        .count();
    vscroll(
        column![
            graph::speed_graph(
                app.speed_down_hist.clone(),
                app.speed_up_hist.clone(),
                c,
                app.graph_phase()
            ),
            row![
                stat_tile("Total downloaded", util::format_bytes(total_down), c),
                stat_tile("Total uploaded", util::format_bytes(total_up), c),
                stat_tile("Session average", util::format_speed(avg), c),
                stat_tile("Active", active.to_string(), c),
                stat_tile("Completed", completed.to_string(), c),
                stat_tile("Failed", failed.to_string(), c),
                stat_tile("Selected speed", util::format_speed(item.display_speed), c),
                stat_tile(
                    "Selected progress",
                    format!("{:.1}%", item.progress() * 100.0),
                    c
                ),
            ]
            .spacing(8)
            .wrap(),
        ]
        .spacing(8)
        .padding([8, 12]),
    )
    .style(crate::theme::scrollable_style(c))
    .height(Length::Fill)
    .into()
}

fn resources_tab<'a>(app: &'a App, item: &'a DownloadItem, c: Colors) -> Element<'a, Message> {
    let mut rows: Vec<Element<'a, Message>> = Vec::new();
    if matches!(
        item.kind,
        crate::model::SourceKind::Torrent | crate::model::SourceKind::Magnet
    ) {
        rows.push(def_row("Info hash", item.info_hash.clone(), c));
        rows.push(def_row("Peers connected", item.peers.to_string(), c));
        rows.push(def_row(
            "Pieces verified (seeds)",
            item.seeds.to_string(),
            c,
        ));
        if let Some(meta) = app.torrent_meta_for(&item.id) {
            if meta.trackers.is_empty() {
                rows.push(txt_dim("No trackers in this torrent/magnet.", 12.0, c));
            }
            for t in &meta.trackers {
                rows.push(txt(t.clone(), 12.0, c.text_dim));
            }
        } else {
            rows.push(txt_dim("Metadata not loaded yet (magnet metadata arrives from peers when the download starts).", 12.0, c));
        }
        if !item.magnet.is_empty() {
            rows.push(def_row("Magnet", item.magnet.clone(), c));
        }
    } else {
        rows.push(def_row("Primary URL", item.url.clone(), c));
        if !item.final_url.is_empty() {
            rows.push(def_row("Final URL", item.final_url.clone(), c));
        }
        if item.supports_range {
            rows.push(def_row("Range requests", "supported (segmented)", c));
        } else {
            rows.push(def_row(
                "Range requests",
                "not supported (single stream)",
                c,
            ));
        }
        if item.mirrors.is_empty() {
            rows.push(txt_dim("No mirror URLs. Add mirrors in the Add dialog's Advanced section — segments fail over automatically.", 12.0, c));
        }
        for m in &item.mirrors {
            rows.push(txt(m.clone(), 12.0, c.text_dim));
        }
    }
    vscroll(column(rows).spacing(4).padding([10, 16]))
        .style(crate::theme::scrollable_style(c))
        .height(Length::Fill)
        .into()
}

fn files_tab<'a>(app: &'a App, item: &'a DownloadItem, c: Colors) -> Element<'a, Message> {
    if matches!(
        item.kind,
        crate::model::SourceKind::Torrent | crate::model::SourceKind::Magnet
    ) {
        if let Some(meta) = app.torrent_meta_for(&item.id) {
            let mut rows: Vec<Element<'a, Message>> = Vec::new();
            let is_active = item.status.is_active();
            for (idx, f) in meta.files.iter().enumerate() {
                let selected = item.selected_files.is_empty() || item.selected_files.contains(&idx);
                rows.push(
                    row![
                        dialogs::cbox(selected, c, move |v| {
                            Message::TorrentFileToggleBottom(item.id.clone(), idx, v)
                        }),
                        txt(f.rel_path.to_string_lossy().into_owned(), 12.5, c.text),
                        Space::new().width(Length::Fill),
                        txt(
                            if f.selected {
                                util::format_bytes(f.length)
                            } else {
                                "skipped".to_string()
                            },
                            12.0,
                            c.text_dim
                        ),
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center)
                    .into(),
                );
            }
            let note = if is_active {
                "Pause the torrent to change file selection (applies on resume)."
            } else {
                "Uncheck files to skip them on the next resume."
            };
            return column![
                vscroll(column(rows).spacing(5).padding([10, 16]))
                    .style(crate::theme::scrollable_style(c))
                    .height(Length::Fill),
                txt_dim(note, 12.5, c),
            ]
            .spacing(6)
            .into();
        }
        return container(txt_dim("Torrent metadata not loaded yet.", 12.5, c))
            .padding([12, 16])
            .into();
    }
    container(
        column![
            txtb(item.filename.clone(), 13.0, c.text),
            txt_dim(
                format!(
                    "{} · {}",
                    util::kind_label(util::file_kind(&item.filename)),
                    if item.total_size > 0 {
                        util::format_bytes(item.total_size)
                    } else {
                        "unknown size".to_string()
                    }
                ),
                12.0,
                c
            ),
        ]
        .spacing(3),
    )
    .padding([12, 16])
    .width(Length::Fill)
    .into()
}

fn log_tab<'a>(_app: &'a App, item: &'a DownloadItem, c: Colors) -> Element<'a, Message> {
    let mut lines: Vec<Element<'a, Message>> = Vec::new();
    if item.log.is_empty() {
        lines.push(txt_dim("No log lines yet.", 12.0, c).into());
    }
    for line in &item.log {
        lines.push(txt(line.clone(), 12.5, c.text_dim).into());
    }
    column![
        vscroll(column(lines).spacing(2).padding([10, 16]))
            .style(crate::theme::scrollable_style(c))
            .height(Length::Fill),
        row![
            Space::new().width(Length::Fill),
            button(txt("Clear log", 12.0, c.text_dim))
                .on_press(Message::ClearLogClicked(item.id.clone()))
                .style(btn_style(c, BtnVariant::Ghost))
                .padding([5, 10]),
        ]
        .padding([0, 12])
        .align_y(Alignment::Center),
    ]
    .spacing(4)
    .into()
}

// ------------------------------------------------------------------ status bar

fn status_bar<'a>(app: &'a App, c: Colors) -> Element<'a, Message> {
    let active = app.items.iter().filter(|i| i.status.is_active()).count();
    let sched = if app.settings.scheduler.enabled {
        let mode = app.settings.scheduler.current_mode();
        match mode {
            crate::settings::SCHED_PAUSE => Some(("Scheduler: paused hours", c.warn)),
            crate::settings::SCHED_LIMIT => Some(("Scheduler: speed limit", c.warn)),
            _ => Some(("Scheduler: on", c.success)),
        }
    } else {
        None
    };
    let down_lim = app.effective_down_limit();
    let up_lim = app.effective_up_limit();
    let limit_active = down_lim > 0 || up_lim > 0;
    let limit_txt = if !limit_active {
        "No limit".to_string()
    } else {
        let mut s = String::from("Limit");
        if down_lim > 0 {
            s.push_str(&format!(" ↓ {}", util::format_speed(down_lim as f64)));
        }
        if up_lim > 0 {
            s.push_str(&format!(" ↑ {}", util::format_speed(up_lim as f64)));
        }
        s
    };
    let limit_col = if limit_active { c.accent } else { c.text_dim };
    // Cached (refreshed every 3s on the tick) — probing the
    // filesystem/registry here ran on every frame.
    let pane_txt = app.pane_status.clone();
    let sched_el: Element<'a, Message> = if let Some((lab, col)) = sched {
        button(
            row![icon("calendar", 13.0, col), txt(lab.to_string(), 12.5, col)]
                .spacing(5)
                .align_y(Alignment::Center),
        )
        .on_press(Message::OpenScheduler)
        .style(btn_style(c, BtnVariant::Icon))
        .padding([4, 7])
        .into()
    } else {
        txt("", 12.5, c.text_dim)
    };
    let bridge_inner: Element<'a, Message> = if app.settings.bridge_enabled {
        row![
            container(Space::new().width(7.0).height(7.0))
                .style(plain_bg(c.success))
                .width(7.0)
                .height(7.0),
            txt(
                format!("Bridge :{}", app.settings.bridge_port),
                12.5,
                c.text_dim
            )
        ]
        .spacing(5)
        .align_y(Alignment::Center)
        .into()
    } else {
        txt_dim("Bridge off", 12.5, c)
    };
    let bridge_el = button(bridge_inner)
        .on_press(Message::OpenSettingsPage(SettingsPage::BrowserPane))
        .style(btn_style(c, BtnVariant::Icon))
        .padding([4, 7]);
    let limit_el = button(
        row![
            icon("gauge", 13.0, limit_col),
            txt(limit_txt, 12.5, limit_col)
        ]
        .spacing(5)
        .align_y(Alignment::Center),
    )
    .on_press(Message::OpenSpeedLimit)
    .style(btn_style(c, BtnVariant::Icon))
    .padding([4, 7]);
    let narrow = app.window_size.0 < 1040.0;
    let very_narrow = app.window_size.0 < 900.0;
    let pane_el: Element<'a, Message> = if very_narrow {
        Space::new().width(0).into()
    } else {
        button(
            row![
                icon("pane", 13.0, c.text_dim),
                txt(pane_txt, 12.5, c.text_dim)
            ]
            .spacing(5)
            .align_y(Alignment::Center),
        )
        .on_press(Message::OpenSettingsPage(SettingsPage::BrowserPane))
        .style(btn_style(c, BtnVariant::Icon))
        .padding([4, 7])
        .into()
    };
    let version_el: Element<'a, Message> = if narrow {
        Space::new().width(0).into()
    } else {
        txt(
            format!("Diffract v{}", env!("CARGO_PKG_VERSION")),
            12.5,
            c.text_faint,
        )
    };
    column![
        dialogs::hr(c),
        container(
            row![
                icon("download", 14.0, c.accent),
                txtb(util::format_speed(app.total_down_display), 12.5, c.accent),
                icon("upload", 14.0, c.accent2),
                txtb(util::format_speed(app.total_up_display), 12.5, c.accent2),
                txt_dim(format!("· {active} active"), 12.0, c),
                Space::new().width(Length::Fill),
                sched_el,
                limit_el,
                bridge_el,
                pane_el,
                version_el,
            ]
            .spacing(4)
            .align_y(Alignment::Center),
        )
        .padding([5, 12])
        .style(panel_bg(c)),
    ]
    .width(Length::Fill)
    .into()
}
