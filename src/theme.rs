//! Diffract palette, widget styles and animation easing helpers.
//! FDM-like dark glass, refined: deep blue-charcoal surfaces, electric
//! blue → violet accents, generous radii, hairline borders.

use iced::widget::{button, container, text_input};
use iced::{Background, Border, Color, Shadow, Theme};

#[derive(Debug, Clone, Copy)]
pub struct Colors {
    pub bg: Color,
    pub panel: Color,
    pub panel_raised: Color,
    pub panel_hover: Color,
    pub border: Color,
    pub border_strong: Color,
    pub text: Color,
    pub text_dim: Color,
    pub text_faint: Color,
    pub accent: Color,
    pub accent2: Color,
    pub accent_soft: Color,
    pub success: Color,
    pub warn: Color,
    pub danger: Color,
    pub selected: Color,
    pub input_bg: Color,
    pub overlay: Color,
}

pub const fn c(r: u8, g: u8, b: u8, a: f32) -> Color {
    Color {
        r: r as f32 / 255.0,
        g: g as f32 / 255.0,
        b: b as f32 / 255.0,
        a,
    }
}

pub fn alpha(color: Color, a: f32) -> Color {
    Color { a, ..color }
}

/// Multiply a colour's existing alpha (unlike `alpha`, which replaces
/// it). Use this when fading already-translucent colours such as
/// `border` or animated panels.
pub fn scale_alpha(color: Color, factor: f32) -> Color {
    Color {
        a: (color.a * factor).clamp(0.0, 1.0),
        ..color
    }
}

pub fn mix(a: Color, b: Color, t: f32) -> Color {
    Color {
        r: a.r + (b.r - a.r) * t,
        g: a.g + (b.g - a.g) * t,
        b: a.b + (b.b - a.b) * t,
        a: a.a + (b.a - a.a) * t,
    }
}

impl Colors {
    pub fn dark() -> Self {
        Colors {
            // Cleaner graphite-navy surfaces with a brighter blue accent
            // and improved separation between list rows, panels and chrome.
            bg: c(0x0C, 0x11, 0x18, 1.0),
            panel: c(0x14, 0x1B, 0x26, 0.96),
            panel_raised: c(0x1C, 0x25, 0x34, 0.98),
            panel_hover: c(0x25, 0x31, 0x43, 1.0),
            border: c(0xFF, 0xFF, 0xFF, 0.11),
            border_strong: c(0x4C, 0x8D, 0xFF, 0.58),
            text: c(0xF4, 0xF7, 0xFC, 1.0),
            // Dim/faint steps chosen for >=4.5:1 contrast on the dark
            // surfaces above (the old #667285 faint tier was ~3:1 and
            // read as blurry grey-on-black at small sizes).
            text_dim: c(0xBC, 0xC8, 0xDA, 1.0),
            text_faint: c(0x93, 0xA3, 0xB9, 1.0),
            accent: c(0x4C, 0x8D, 0xFF, 1.0),
            accent2: c(0x8B, 0x5C, 0xF6, 1.0),
            accent_soft: c(0x4C, 0x8D, 0xFF, 0.18),
            success: c(0x34, 0xD3, 0x9E, 1.0),
            warn: c(0xF7, 0xBC, 0x3F, 1.0),
            danger: c(0xFA, 0x7A, 0x7A, 1.0),
            selected: c(0x4C, 0x8D, 0xFF, 0.20),
            input_bg: c(0x09, 0x0D, 0x13, 0.92),
            overlay: c(0x04, 0x07, 0x0B, 0.66),
        }
    }
    pub fn light() -> Self {
        Colors {
            bg: c(0xF1, 0xF4, 0xF9, 1.0),
            panel: c(0xFF, 0xFF, 0xFF, 0.96),
            panel_raised: c(0xFF, 0xFF, 0xFF, 1.0),
            panel_hover: c(0xE7, 0xEE, 0xF8, 1.0),
            border: c(0x1E, 0x29, 0x3B, 0.14),
            border_strong: c(0x2F, 0x7D, 0xF6, 0.55),
            text: c(0x0E, 0x17, 0x26, 1.0),
            text_dim: c(0x3E, 0x4E, 0x66, 1.0),
            text_faint: c(0x60, 0x70, 0x86, 1.0),
            accent: c(0x2F, 0x7D, 0xF6, 1.0),
            accent2: c(0x7C, 0x3A, 0xED, 1.0),
            accent_soft: c(0x2F, 0x7D, 0xF6, 0.12),
            success: c(0x05, 0x9D, 0x6B, 1.0),
            warn: c(0xD9, 0x77, 0x06, 1.0),
            danger: c(0xDC, 0x26, 0x26, 1.0),
            selected: c(0x2F, 0x7D, 0xF6, 0.13),
            input_bg: c(0xFF, 0xFF, 0xFF, 0.96),
            overlay: c(0x1E, 0x29, 0x3B, 0.38),
        }
    }
    pub fn for_mode(dark: bool) -> Self {
        if dark {
            Colors::dark()
        } else {
            Colors::light()
        }
    }

    /// Built-in dark preset themes (Midnight/Ocean/Forest/Sunset),
    /// all derived from one scaffold so panels/borders stay coherent.
    pub fn preset(name: &str) -> Option<Colors> {
        let (bg, accent, accent2) = match name {
            "midnight" => (
                c(0x07, 0x08, 0x18, 1.0),
                c(0x63, 0x66, 0xF1, 1.0),
                c(0xA8, 0x55, 0xF7, 1.0),
            ),
            "ocean" => (
                c(0x04, 0x14, 0x1B, 1.0),
                c(0x06, 0xB6, 0xD4, 1.0),
                c(0x2D, 0xD4, 0xBF, 1.0),
            ),
            "forest" => (
                c(0x0A, 0x14, 0x0E, 1.0),
                c(0x22, 0xC5, 0x5E, 1.0),
                c(0xA3, 0xE6, 0x35, 1.0),
            ),
            "sunset" => (
                c(0x17, 0x0D, 0x0D, 1.0),
                c(0xF9, 0x73, 0x16, 1.0),
                c(0xEC, 0x48, 0x99, 1.0),
            ),
            _ => return None,
        };
        Some(Self::from_bg_accent(bg, accent, accent2))
    }

    /// Custom theme from a background + accent hex pair
    /// (Settings ▸ Interface ▸ Custom). Panels/borders/text are
    /// derived from the background's luminance so both dark and
    /// light custom backgrounds stay readable.
    pub fn custom(bg_hex: &str, accent_hex: &str) -> Colors {
        let bg = parse_hex(bg_hex).unwrap_or_else(|| c(0x0B, 0x0E, 0x14, 1.0));
        let accent = parse_hex(accent_hex).unwrap_or_else(|| c(0x3B, 0x82, 0xF6, 1.0));
        let accent2 = mix(accent, c(0x8B, 0x5C, 0xF6, 1.0), 0.45);
        Self::from_bg_accent(bg, accent, accent2)
    }

    fn from_bg_accent(bg: Color, accent: Color, accent2: Color) -> Colors {
        let lum = 0.2126 * bg.r + 0.7152 * bg.g + 0.0722 * bg.b;
        let mut base = if lum < 0.35 {
            Colors::dark()
        } else {
            Colors::light()
        };
        let ink = base.text;
        base.bg = bg;
        base.panel = with_alpha(mix(bg, ink, 0.055), 0.97);
        base.panel_raised = with_alpha(mix(bg, ink, 0.10), 0.99);
        base.panel_hover = mix(bg, ink, 0.15);
        base.border = alpha(ink, 0.13);
        base.accent = accent;
        base.accent2 = accent2;
        base.accent_soft = alpha(accent, 0.18);
        base.selected = alpha(accent, 0.20);
        base.border_strong = alpha(accent, 0.5);
        base.input_bg = with_alpha(mix(bg, ink, 0.045), 0.92);
        base.overlay = alpha(mix(bg, ink, 0.02), 0.62);
        base
    }

    /// Luminance of a hex color (for dark/light decisions); None if unparseable.
    pub fn luminance(hex: &str) -> Option<f32> {
        parse_hex(hex).map(|col| 0.2126 * col.r + 0.7152 * col.g + 0.0722 * col.b)
    }
}

fn with_alpha(col: Color, a: f32) -> Color {
    Color { a, ..col }
}

/// Parse `#RRGGBB` (or `RRGGBB`) into a Color.
pub fn parse_hex(hex: &str) -> Option<Color> {
    let h = hex.trim().trim_start_matches('#');
    if h.len() != 6 {
        return None;
    }
    let v = u32::from_str_radix(h, 16).ok()?;
    Some(c(
        ((v >> 16) & 0xff) as u8,
        ((v >> 8) & 0xff) as u8,
        (v & 0xff) as u8,
        1.0,
    ))
}

/// Category / file-kind tint palette (stable hues).
pub fn tint(hex: &str) -> Color {
    let h = hex.trim_start_matches('#');
    if h.len() == 6 {
        if let Ok(v) = u32::from_str_radix(h, 16) {
            return c(
                ((v >> 16) & 0xff) as u8,
                ((v >> 8) & 0xff) as u8,
                (v & 0xff) as u8,
                1.0,
            );
        }
    }
    c(0x3B, 0x82, 0xF6, 1.0)
}

pub fn kind_color(kind: crate::util::FileKind) -> Color {
    use crate::util::FileKind::*;
    match kind {
        Video => c(0x38, 0xBD, 0xF8, 1.0),
        Audio => c(0x34, 0xD3, 0x99, 1.0),
        Image => c(0xF4, 0x72, 0xB6, 1.0),
        Archive => c(0xFB, 0x92, 0x3C, 1.0),
        Document => c(0xFB, 0xBF, 0x24, 1.0),
        Program => c(0xA7, 0x8B, 0xFA, 1.0),
        Torrent => c(0xF8, 0x71, 0x71, 1.0),
        Playlist => c(0x2D, 0xD4, 0xBF, 1.0),
        Other => c(0x94, 0xA3, 0xB8, 1.0),
    }
}

// ---------------------------------------------------------------- easing

/// Global UI zoom (Settings ▸ Interface / `Settings.zoom`). The text
/// helpers in `ui::dialogs` scale every font size by this factor so
/// the zoom setting actually enlarges text everywhere instead of
/// only stretching row heights (the previous behaviour).
static ZOOM_BITS: std::sync::atomic::AtomicU32 =
    std::sync::atomic::AtomicU32::new(1.0f32.to_bits());

pub fn set_zoom(z: f32) {
    let z = if z.is_finite() && z > 0.0 {
        z.clamp(0.7, 1.8)
    } else {
        1.0
    };
    ZOOM_BITS.store(z.to_bits(), std::sync::atomic::Ordering::Relaxed);
}

pub fn zoom() -> f32 {
    f32::from_bits(ZOOM_BITS.load(std::sync::atomic::Ordering::Relaxed))
}

/// Scale a base font size by the UI zoom. Bases are authored at
/// 100% (>= 12px for anything readable); zoom < 100% still applies
/// but never below 10px so text stays legible.
pub fn scaled(size: f32) -> f32 {
    // Snap to whole pixels: fractional sizes produced by
    // zoom × font-scale multiplication (e.g. 13.75px) rasterize
    // with blurry, uneven glyphs. Integer sizes stay crisp.
    (size * zoom() * font_scale()).round().clamp(10.0, 40.0)
}

/// Font-size setting (Settings ▸ Interface), independent of zoom.
static FONT_SCALE_BITS: std::sync::atomic::AtomicU32 =
    std::sync::atomic::AtomicU32::new(1.0f32.to_bits());

pub fn set_font_scale(s: f32) {
    let s = if s.is_finite() && s > 0.0 {
        s.clamp(0.8, 1.6)
    } else {
        1.0
    };
    FONT_SCALE_BITS.store(s.to_bits(), std::sync::atomic::Ordering::Relaxed);
}

pub fn font_scale() -> f32 {
    f32::from_bits(FONT_SCALE_BITS.load(std::sync::atomic::Ordering::Relaxed))
}

/// UI font family (Settings ▸ Interface). Stored behind a mutex;
/// the returned &'static str is leaked once per change (font changes
/// happen on settings save, so this is a handful of tiny leaks).
static FONT_FAMILY: std::sync::OnceLock<std::sync::Mutex<&'static str>> =
    std::sync::OnceLock::new();

pub fn set_font_family(name: &str) {
    let name = name.trim();
    let leaked: &'static str = if name.is_empty() {
        "Segoe UI"
    } else {
        Box::leak(name.to_string().into_boxed_str())
    };
    let cell = FONT_FAMILY.get_or_init(|| std::sync::Mutex::new("Segoe UI"));
    *cell.lock().unwrap() = leaked;
}

pub fn font_family() -> &'static str {
    *FONT_FAMILY
        .get_or_init(|| std::sync::Mutex::new("Segoe UI"))
        .lock()
        .unwrap()
}

pub fn clamp01(t: f32) -> f32 {
    t.clamp(0.0, 1.0)
}

/// Fluent-style ease-out cubic used across the app (Pane parity).
pub fn ease_out(t: f32) -> f32 {
    let t = clamp01(t);
    1.0 - (1.0 - t).powi(3)
}

/// Frame-rate independent exponential approach: `current + (target-current)*(1-exp(-dt*rate))`.
pub fn approach(current: f32, target: f32, dt_secs: f32, rate: f32) -> f32 {
    let k = 1.0 - (-dt_secs.max(0.0) * rate).exp();
    current + (target - current) * k
}

// ---------------------------------------------------------------- styles

pub fn plain_bg(bg: Color) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(bg)),
        ..Default::default()
    }
}

/// Subtle vertical surface gradient used by header/status/detail chrome.
pub fn panel_background(colors: Colors) -> Background {
    Background::Gradient(iced::Gradient::Linear(
        iced::gradient::Linear::new(std::f32::consts::FRAC_PI_2)
            .add_stop(0.0, mix(colors.panel, Color::WHITE, 0.035))
            .add_stop(1.0, colors.panel),
    ))
}

/// Soft window background gradient (very slight depth, still calm).
pub fn window_background(colors: Colors) -> Background {
    let lum = 0.2126 * colors.bg.r + 0.7152 * colors.bg.g + 0.0722 * colors.bg.b;
    let (top, bottom) = if lum < 0.35 {
        (mix(colors.bg, Color::WHITE, 0.025), mix(colors.bg, Color::BLACK, 0.12))
    } else {
        (mix(colors.bg, Color::WHITE, 0.4), mix(colors.bg, Color::BLACK, 0.025))
    };
    Background::Gradient(iced::Gradient::Linear(
        iced::gradient::Linear::new(std::f32::consts::FRAC_PI_2)
            .add_stop(0.0, top)
            .add_stop(1.0, bottom),
    ))
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum BtnVariant {
    Primary,
    Ghost,
    Danger,
    Icon,
}

pub fn btn_style(
    colors: Colors,
    variant: BtnVariant,
) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme: &Theme, status: button::Status| {
        let disabled = status == button::Status::Disabled;
        let hovered = status == button::Status::Hovered;
        let pressed = status == button::Status::Pressed;
        let (bg, fg, border_c) = match variant {
            BtnVariant::Primary => (
                if disabled {
                    alpha(colors.accent, 0.45)
                } else if pressed {
                    colors.accent2
                } else if hovered {
                    mix(colors.accent, colors.accent2, 0.45)
                } else {
                    colors.accent
                },
                c(0xFF, 0xFF, 0xFF, 1.0),
                Color::TRANSPARENT,
            ),
            BtnVariant::Danger => (
                if disabled {
                    alpha(colors.danger, 0.05)
                } else if pressed {
                    alpha(colors.danger, 0.85)
                } else if hovered {
                    alpha(colors.danger, 0.28)
                } else {
                    alpha(colors.danger, 0.16)
                },
                if hovered || pressed {
                    colors.danger
                } else {
                    colors.text
                },
                if disabled {
                    alpha(colors.danger, 0.15)
                } else {
                    alpha(colors.danger, 0.4)
                },
            ),
            BtnVariant::Ghost => (
                if disabled {
                    Color::TRANSPARENT
                } else if pressed {
                    colors.accent_soft
                } else if hovered {
                    colors.panel_hover
                } else {
                    Color::TRANSPARENT
                },
                colors.text,
                if disabled {
                    scale_alpha(colors.border, 0.5)
                } else {
                    colors.border
                },
            ),
            BtnVariant::Icon => (
                if disabled {
                    Color::TRANSPARENT
                } else if pressed {
                    colors.accent_soft
                } else if hovered {
                    colors.panel_hover
                } else {
                    Color::TRANSPARENT
                },
                colors.text_dim,
                Color::TRANSPARENT,
            ),
        };
        button::Style {
            background: Some(Background::Color(bg)),
            text_color: fg,
            border: Border {
                color: border_c,
                width: 1.0,
                radius: 9.0.into(),
            },
            shadow: if variant == BtnVariant::Primary && !disabled {
                Shadow {
                    color: alpha(colors.accent, 0.35),
                    offset: iced::Vector::new(0.0, 4.0),
                    blur_radius: 14.0,
                }
            } else {
                Shadow::default()
            },
            ..Default::default()
        }
    }
}

/// Slim, theme-matched scrollbars (the Iced default is a bright
/// 10px track that stands out against the dark surfaces).
pub fn scrollable_style(
    colors: Colors,
) -> impl Fn(&Theme, iced::widget::scrollable::Status) -> iced::widget::scrollable::Style {
    use iced::widget::scrollable::{AutoScroll, Rail, Scroller, Status, Style};
    move |_theme: &Theme, status: Status| {
        let (hovered, dragged) = match status {
            Status::Hovered {
                is_vertical_scrollbar_hovered,
                is_horizontal_scrollbar_hovered,
                ..
            } => (
                is_vertical_scrollbar_hovered,
                is_horizontal_scrollbar_hovered,
            ),
            Status::Dragged {
                is_vertical_scrollbar_dragged,
                is_horizontal_scrollbar_dragged,
                ..
            } => (
                is_vertical_scrollbar_dragged,
                is_horizontal_scrollbar_dragged,
            ),
            Status::Active { .. } => (false, false),
        };
        let scroller = |hovered: bool, dragged: bool| Scroller {
            background: Background::Color(if dragged {
                alpha(colors.accent, 0.85)
            } else if hovered {
                alpha(colors.text_faint, 0.62)
            } else {
                alpha(colors.text_faint, 0.32)
            }),
            border: Border {
                color: Color::TRANSPARENT,
                width: 0.0,
                radius: 999.0.into(),
            },
        };
        let rail = |hovered: bool, dragged: bool| Rail {
            background: None,
            border: Border::default(),
            scroller: scroller(hovered, dragged),
        };
        Style {
            container: container::Style::default(),
            vertical_rail: rail(hovered, dragged),
            horizontal_rail: rail(false, hovered),
            gap: None,
            auto_scroll: AutoScroll {
                background: Background::Color(colors.panel_raised),
                border: Border {
                    color: colors.border,
                    width: 1.0,
                    radius: 999.0.into(),
                },
                shadow: Shadow::default(),
                icon: colors.text_dim,
            },
        }
    }
}

pub fn input_style(colors: Colors) -> impl Fn(&Theme, text_input::Status) -> text_input::Style {
    move |_theme: &Theme, status: text_input::Status| {
        let focused = matches!(status, text_input::Status::Focused { .. });
        text_input::Style {
            background: Background::Color(colors.input_bg),
            border: Border {
                color: if focused {
                    alpha(colors.accent, 0.75)
                } else {
                    colors.border
                },
                width: 1.0,
                radius: 9.0.into(),
            },
            icon: colors.text_faint,
            placeholder: colors.text_faint,
            value: colors.text,
            selection: alpha(colors.accent, 0.35),
        }
    }
}
