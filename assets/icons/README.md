# Diffract — Windows 11 Icon Set

## Included Files
- `diffract.ico` — Multi-resolution Windows executable & shortcut icon (`16x16`, `20x20`, `24x24`, `32x32`, `40x40`, `48x48`, `64x64`, `96x96`, `128x128`, `256x256` RGBA).
- `diffract-tray.ico` — Full-bleed system tray icon (`16x16`, `20x20`, `24x24`, `32x32`, `48x48` RGBA) tuned for small notification-area legibility.
- `png/diffract-{16..1024}.png` — Individual transparent RGBA PNG icons for Iced windows, installers, and packaging manifests.
- `tray/tray-{16..48}.png` — Individual transparent system tray PNGs (`tray-icon` crate compatible).
- `rust/build.rs` & `rust/icon.rs` — Drop-in snippets for embedding `diffract.ico` into your Windows binary and loading the window icon in Iced 0.14.
