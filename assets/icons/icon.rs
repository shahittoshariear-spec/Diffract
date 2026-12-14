// src/icon.rs — Loads the window icon for Iced 0.14 (`window::Settings { icon: ... }`)
// Ensure `image` or `ico` / `png` decoding is enabled or use `from_file_data` with `image` crate:
// iced = { version = "0.14", features = ["tokio", "canvas", "svg", "image"] }

use iced::window;

pub fn app_window_icon() -> Option<window::Icon> {
    let bytes = include_bytes!("../assets/icons/png/diffract-64.png");
    window::icon::from_file_data(bytes, None).ok()
}
