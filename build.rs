// build.rs — Embeds assets/icons/diffract.ico into the Windows .exe
// (Taskbar, Explorer, shortcuts). Snippet supplied with the icon pack,
// adapted to this project's layout.
fn main() {
    #[cfg(target_os = "windows")]
    {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/icons/diffract.ico");
        res.set("ProductName", "Diffract");
        res.set("FileDescription", "Diffract — Download Manager");
        res.set("LegalCopyright", "Diffract contributors");
        if let Err(e) = res.compile() {
            println!("cargo:warning=winresource failed: {e}");
        }
    }
}
