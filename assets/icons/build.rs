// build.rs — Embeds diffract.ico into your Windows .exe (Taskbar, Explorer, Shortcuts)
// Add to Cargo.toml under [build-dependencies]:
// winresource = "0.1"

fn main() {
    #[cfg(target_os = "windows")]
    {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/icons/diffract.ico");
        res.compile().expect("Failed to embed Windows application icon");
    }
}
