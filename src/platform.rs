//! Windows platform integration: Pane discovery/invocation, shell open,
//! HKCU associations (magnet:, .torrent, "Download with Diffract"),
//! startup registration, ffmpeg lookup, completion notifications.
//!
//! Pane native support (see README "Pane integration"):
//! Diffract finds `pane.exe` and launches it as `pane.exe <folder>` —
//! Pane's own single-instance forwarding then opens a new tab in the
//! running Pane window and raises it. Nothing in Pane needs to change
//! for Diffract → Pane. For Pane → Diffract, Diffract registers shell
//! verbs and associations under HKCU (no elevation), and accepts
//! `diffract.exe --folder <path>` / `--add <url> --folder <path>`.

use std::path::{Path, PathBuf};

use crate::settings::FileManagerChoice;

// ------------------------------------------------------------- Pane lookup

fn exe_candidates() -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    let mut push = |p: PathBuf| {
        if !out.contains(&p) {
            out.push(p);
        }
    };
    for var in ["DIFFRACT_PANE_EXE", "PANE_EXE"] {
        if let Ok(v) = std::env::var(var) {
            if !v.trim().is_empty() {
                push(PathBuf::from(v));
            }
        }
    }
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        let base = PathBuf::from(local);
        push(base.join("Programs").join("Pane").join("pane.exe"));
        push(base.join("Programs").join("pane").join("pane.exe"));
    }
    // The user's Pane checkout (harmless when absent).
    push(PathBuf::from(
        r"S:\Personal Code\Pane\target\release\pane.exe",
    ));
    push(PathBuf::from(
        r"S:\Personal Code\Pane\target\debug\pane.exe",
    ));
    push(PathBuf::from(r"S:\Personal Code\Pane\release\pane.exe"));
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            push(dir.join("pane.exe"));
            push(dir.join("..").join("Pane").join("pane.exe"));
            push(
                dir.join("..")
                    .join("Pane")
                    .join("target")
                    .join("release")
                    .join("pane.exe"),
            );
        }
    }
    for dir in std::env::var_os("PATH")
        .unwrap_or_default()
        .to_string_lossy()
        .split(';')
    {
        if !dir.trim().is_empty() {
            push(PathBuf::from(dir).join("pane.exe"));
        }
    }
    out
}

#[cfg(windows)]
fn pane_from_registry() -> Option<PathBuf> {
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_SZ, RegGetValueW};
    let sub_path = r"Software\Microsoft\Windows\CurrentVersion\App Paths\pane.exe";
    let sub: Vec<u16> = sub_path.encode_utf16().chain(std::iter::once(0)).collect();
    let mut buf = vec![0u16; 1024];
    let mut size = (buf.len() * 2) as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            windows::core::PCWSTR(sub.as_ptr()),
            windows::core::PCWSTR::null(),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr() as *mut core::ffi::c_void),
            Some(&mut size),
        )
    };
    if status == ERROR_SUCCESS {
        let used = (size as usize) / 2;
        let s = String::from_utf16_lossy(&buf[..used.min(buf.len())]);
        let s = s.trim_matches('\0').trim().trim_matches('"');
        if !s.is_empty() {
            return Some(PathBuf::from(s));
        }
    }
    None
}

#[cfg(not(windows))]
fn pane_from_registry() -> Option<PathBuf> {
    None
}

/// Locate Pane's executable (settings override first, then the registry,
/// then well-known install/dev locations, then PATH).
pub fn find_pane_exe(settings_override: &str) -> Option<PathBuf> {
    if !settings_override.trim().is_empty() {
        let p = PathBuf::from(settings_override.trim());
        if p.exists() {
            return Some(p);
        }
    }
    if let Some(p) = pane_from_registry() {
        if p.exists() {
            return Some(p);
        }
    }
    exe_candidates().into_iter().find(|p| p.exists())
}

pub fn is_pane_running() -> bool {
    #[cfg(windows)]
    {
        use windows::Win32::Foundation::CloseHandle;
        use windows::Win32::System::Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
            TH32CS_SNAPPROCESS,
        };
        unsafe {
            let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
                return false;
            };
            let mut entry = PROCESSENTRY32W {
                dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
                ..Default::default()
            };
            let mut found = false;
            if Process32FirstW(snap, &mut entry).is_ok() {
                loop {
                    let name: Vec<u16> = entry
                        .szExeFile
                        .iter()
                        .take_while(|c| **c != 0)
                        .copied()
                        .collect();
                    let s = String::from_utf16_lossy(&name);
                    if s.eq_ignore_ascii_case("pane.exe") {
                        found = true;
                        break;
                    }
                    if Process32NextW(snap, &mut entry).is_err() {
                        break;
                    }
                }
            }
            let _ = CloseHandle(snap);
            found
        }
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// Open a folder in Pane (`pane.exe <folder>`). Pane's single-instance
/// forwarding raises the running window and opens a new tab.
pub fn open_in_pane(path: &Path, pane_override: &str) -> bool {
    let Some(exe) = find_pane_exe(pane_override) else {
        return false;
    };
    std::process::Command::new(&exe).arg(path).spawn().is_ok()
}

// ------------------------------------------------------------- shell open

#[cfg(windows)]
pub fn shell_execute(verb: &str, file: &Path, args: &str) -> bool {
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let v: Vec<u16> = verb.encode_utf16().chain(std::iter::once(0)).collect();
    let f: Vec<u16> = file
        .to_string_lossy()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let a: Vec<u16> = args.encode_utf16().chain(std::iter::once(0)).collect();
    let r = unsafe {
        ShellExecuteW(
            None,
            windows::core::PCWSTR(v.as_ptr()),
            windows::core::PCWSTR(f.as_ptr()),
            windows::core::PCWSTR(a.as_ptr()),
            windows::core::PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    r.0 as isize > 32
}

#[cfg(not(windows))]
pub fn shell_execute(_verb: &str, _file: &Path, _args: &str) -> bool {
    false
}

pub fn open_path(path: &Path) -> bool {
    shell_execute("open", path, "")
}

// ------------------------------------------------------- window chrome

/// Sync the native Windows title bar with the app's current theme:
/// immersive dark mode flag plus caption/text/border colours on
/// Windows 11. Returns false when the window has not been created yet
/// (callers retry on the next tick) or on non-Windows targets.
#[cfg(windows)]
pub fn apply_window_chrome(
    dark: bool,
    caption: (u8, u8, u8),
    text: (u8, u8, u8),
    border: (u8, u8, u8),
) -> bool {
    use windows::Win32::Graphics::Dwm::{
        DWMWA_BORDER_COLOR, DWMWA_CAPTION_COLOR, DWMWA_TEXT_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE,
        DwmSetWindowAttribute,
    };
    use windows::Win32::System::Threading::GetCurrentProcessId;
    use windows::Win32::UI::WindowsAndMessaging::{
        FindWindowW, GetWindowThreadProcessId, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE,
        SWP_NOSIZE, SWP_NOZORDER, SetWindowPos,
    };
    let title: Vec<u16> = "Diffract\0".encode_utf16().collect();
    let Ok(hwnd) = (unsafe {
        FindWindowW(
            windows::core::PCWSTR::null(),
            windows::core::PCWSTR(title.as_ptr()),
        )
    }) else {
        return false;
    };
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    if pid != unsafe { GetCurrentProcessId() } {
        return false;
    }
    let colorref =
        |(r, g, b): (u8, u8, u8)| -> u32 { (r as u32) | ((g as u32) << 8) | ((b as u32) << 16) };
    let dark_flag: i32 = if dark { 1 } else { 0 };
    let cap = colorref(caption);
    let fg = colorref(text);
    let bd = colorref(border);
    let attr = |a: windows::Win32::Graphics::Dwm::DWMWINDOWATTRIBUTE, ptr: *const u8, len: u32| {
        let _ = unsafe { DwmSetWindowAttribute(hwnd, a, ptr as *const core::ffi::c_void, len) };
    };
    attr(
        DWMWA_USE_IMMERSIVE_DARK_MODE,
        &dark_flag as *const i32 as *const u8,
        4,
    );
    attr(DWMWA_CAPTION_COLOR, &cap as *const u32 as *const u8, 4);
    attr(DWMWA_TEXT_COLOR, &fg as *const u32 as *const u8, 4);
    attr(DWMWA_BORDER_COLOR, &bd as *const u32 as *const u8, 4);
    let _ = unsafe {
        SetWindowPos(
            hwnd,
            windows::Win32::Foundation::HWND(std::ptr::null_mut()),
            0,
            0,
            0,
            0,
            SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        )
    };
    true
}

#[cfg(not(windows))]
pub fn apply_window_chrome(
    _dark: bool,
    _caption: (u8, u8, u8),
    _text: (u8, u8, u8),
    _border: (u8, u8, u8),
) -> bool {
    false
}

#[allow(dead_code)]
pub fn open_properties(path: &Path) -> bool {
    shell_execute("properties", path, "")
}

/// Reveal a file in Explorer (`/select,"path"`).
pub fn reveal_in_explorer(path: &Path) -> bool {
    #[cfg(windows)]
    {
        std::process::Command::new("explorer.exe")
            .arg(format!("/select,{}", path.to_string_lossy()))
            .spawn()
            .is_ok()
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        false
    }
}

/// Open a download's folder honouring the user's file-manager choice.
/// `select_file` reveals the file inside the folder where supported.
pub fn open_download_location(
    choice: FileManagerChoice,
    pane_override: &str,
    folder: &Path,
    select_file: Option<&Path>,
) -> &'static str {
    let prefer_pane = matches!(choice, FileManagerChoice::Auto | FileManagerChoice::Pane);
    if prefer_pane && find_pane_exe(pane_override).is_some() {
        // Pane's CLI takes a folder; a file is shown via its parent folder.
        if open_in_pane(folder, pane_override) {
            return "pane";
        }
    }
    if choice == FileManagerChoice::Pane {
        // Explicit Pane choice but Pane missing: fall through to Explorer
        // rather than doing nothing.
    }
    if let Some(file) = select_file {
        if reveal_in_explorer(file) {
            return "explorer";
        }
    }
    if open_path(folder) {
        "explorer"
    } else {
        "none"
    }
}

// ------------------------------------------------------------- registry

#[cfg(windows)]
mod reg {
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_OPTION_NON_VOLATILE, REG_SZ,
        RegCloseKey, RegCreateKeyExW, RegDeleteTreeW, RegOpenKeyExW, RegSetValueExW,
    };

    pub fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    pub fn write_string(subkey: &str, name: Option<&str>, value: &str) -> Result<(), String> {
        let sub = wide(subkey);
        let mut key = HKEY::default();
        let status = unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                windows::core::PCWSTR(sub.as_ptr()),
                0,
                windows::core::PCWSTR::null(),
                REG_OPTION_NON_VOLATILE,
                KEY_SET_VALUE,
                None,
                &mut key,
                None,
            )
        };
        if status != ERROR_SUCCESS {
            return Err(format!("RegCreateKeyExW({subkey}) → {status:?}"));
        }
        let data: Vec<u16> = value.encode_utf16().chain(std::iter::once(0)).collect();
        let bytes = unsafe {
            std::slice::from_raw_parts(
                data.as_ptr() as *const u8,
                std::mem::size_of_val(data.as_slice()),
            )
        };
        let name_w = name.map(wide);
        let name_pcw = match &name_w {
            Some(n) => windows::core::PCWSTR(n.as_ptr()),
            None => windows::core::PCWSTR::null(),
        };
        let status = unsafe { RegSetValueExW(key, name_pcw, 0, REG_SZ, Some(bytes)) };
        let _ = unsafe { RegCloseKey(key) };
        if status != ERROR_SUCCESS {
            return Err(format!("RegSetValueExW({subkey}) → {status:?}"));
        }
        Ok(())
    }

    pub fn delete_tree(subkey: &str) {
        let sub = wide(subkey);
        let _ = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, windows::core::PCWSTR(sub.as_ptr())) };
    }

    pub fn key_exists(subkey: &str) -> bool {
        let sub = wide(subkey);
        let mut key = HKEY::default();
        let status = unsafe {
            RegOpenKeyExW(
                HKEY_CURRENT_USER,
                windows::core::PCWSTR(sub.as_ptr()),
                0,
                KEY_QUERY_VALUE,
                &mut key,
            )
        };
        if status == ERROR_SUCCESS {
            let _ = unsafe { RegCloseKey(key) };
            true
        } else {
            false
        }
    }

    pub fn delete_value(subkey: &str, name: &str) -> bool {
        use windows::Win32::System::Registry::RegDeleteValueW;
        let sub = wide(subkey);
        let mut key = HKEY::default();
        let status = unsafe {
            RegOpenKeyExW(
                HKEY_CURRENT_USER,
                windows::core::PCWSTR(sub.as_ptr()),
                0,
                KEY_SET_VALUE,
                &mut key,
            )
        };
        if status != ERROR_SUCCESS {
            return false;
        }
        let n = wide(name);
        let ok = unsafe { RegDeleteValueW(key, windows::core::PCWSTR(n.as_ptr())).is_ok() };
        let _ = unsafe { RegCloseKey(key) };
        ok
    }
}

#[cfg(windows)]
use reg::{delete_tree, delete_value, key_exists, write_string};

/// Register HKCU associations so Explorer *and* Pane (ShellExecute-based)
/// hand .torrent files, magnet: links and folders to Diffract.
pub fn register_associations() -> Result<(), String> {
    #[cfg(windows)]
    {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let exe_s = exe.to_string_lossy().into_owned();
        let open_cmd = format!("\"{exe_s}\" \"%1\"");

        // Applications entry (Open With dialogs).
        write_string(
            r"Software\Classes\Applications\diffract.exe\shell\open\command",
            None,
            &open_cmd,
        )?;
        write_string(
            r"Software\Classes\Applications\diffract.exe\SupportedTypes",
            Some(".torrent"),
            "",
        )?;

        // .torrent → Diffract.Torrent
        write_string(r"Software\Classes\.torrent", None, "Diffract.Torrent")?;
        write_string(
            r"Software\Classes\Diffract.Torrent",
            None,
            "BitTorrent Download",
        )?;
        write_string(
            r"Software\Classes\Diffract.Torrent\DefaultIcon",
            None,
            &format!("{exe_s},0"),
        )?;
        write_string(
            r"Software\Classes\Diffract.Torrent\shell\open\command",
            None,
            &open_cmd,
        )?;

        // magnet: protocol.
        write_string(r"Software\Classes\magnet", None, "URL:Magnet")?;
        write_string(r"Software\Classes\magnet", Some("URL Protocol"), "")?;
        write_string(
            r"Software\Classes\magnet\DefaultIcon",
            None,
            &format!("{exe_s},0"),
        )?;
        write_string(
            r"Software\Classes\magnet\shell\open\command",
            None,
            &open_cmd,
        )?;

        // "Download with Diffract…" folder verbs (Explorer + Pane shell menus).
        for class in ["Folder", "Directory"] {
            write_string(
                &format!(r"Software\Classes\{class}\shell\DownloadWithDiffract"),
                None,
                "Download with Diffract…",
            )?;
            write_string(
                &format!(r"Software\Classes\{class}\shell\DownloadWithDiffract\command"),
                None,
                &format!("\"{exe_s}\" --folder \"%1\""),
            )?;
        }
        write_string(
            r"Software\Classes\Directory\Background\shell\DownloadWithDiffract",
            None,
            "Download with Diffract…",
        )?;
        write_string(
            r"Software\Classes\Directory\Background\shell\DownloadWithDiffract\command",
            None,
            &format!("\"{exe_s}\" --folder \"%V\""),
        )?;
        Ok(())
    }
    #[cfg(not(windows))]
    {
        Err("associations are Windows-only".into())
    }
}

pub fn unregister_associations() {
    #[cfg(windows)]
    {
        delete_tree(r"Software\Classes\Applications\diffract.exe");
        delete_tree(r"Software\Classes\Diffract.Torrent");
        delete_tree(r"Software\Classes\magnet");
        delete_value(r"Software\Classes", ".torrent");
        for class in ["Folder", "Directory"] {
            delete_tree(&format!(
                r"Software\Classes\{class}\shell\DownloadWithDiffract"
            ));
        }
        delete_tree(r"Software\Classes\Directory\Background\shell\DownloadWithDiffract");
    }
}

pub fn associations_registered() -> bool {
    #[cfg(windows)]
    {
        key_exists(r"Software\Classes\magnet\shell\open\command")
            && key_exists(r"Software\Classes\Diffract.Torrent\shell\open\command")
    }
    #[cfg(not(windows))]
    {
        false
    }
}

// ------------------------------------------------------------- startup

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

pub fn set_start_with_windows(on: bool) -> Result<(), String> {
    #[cfg(windows)]
    {
        if on {
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            write_string(RUN_KEY, Some("Diffract"), &format!("\"{}\"", exe.display()))
        } else {
            delete_value(RUN_KEY, "Diffract");
            Ok(())
        }
    }
    #[cfg(not(windows))]
    {
        let _ = on;
        Err("Windows-only".into())
    }
}

// ------------------------------------------------------------- ffmpeg / notify

pub fn find_ffmpeg() -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("ffmpeg.exe"));
        }
    }
    if let Ok(profile) = std::env::var("USERPROFILE") {
        candidates.push(
            PathBuf::from(&profile)
                .join("AppData")
                .join("Local")
                .join("Softdeluxe")
                .join("Free Download Manager")
                .join("ffmpeg.exe"),
        );
    }
    candidates.push(PathBuf::from("C:\\ffmpeg\\bin\\ffmpeg.exe"));
    if let Some(p) = candidates.into_iter().find(|p| p.exists()) {
        return Some(p);
    }
    // PATH search
    for dir in std::env::var_os("PATH")
        .unwrap_or_default()
        .to_string_lossy()
        .split(';')
    {
        let p = PathBuf::from(dir.trim()).join("ffmpeg.exe");
        if p.exists() {
            return Some(p);
        }
    }
    None
}

/// Locate yt-dlp.exe: `DIFFRACT_YTDLP` env override → next to
/// diffract.exe → WinGet Links / Python Scripts / `.local\\bin`
/// well-known installs → PATH. Used for site-video downloads
/// (YouTube, Vimeo, …) like FDM's built-in site support.
pub fn find_yt_dlp() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("DIFFRACT_YTDLP") {
        let p = PathBuf::from(p);
        if p.exists() {
            return Some(p);
        }
    }
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("yt-dlp.exe"));
        }
    }
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        candidates.push(
            PathBuf::from(&local)
                .join("Microsoft")
                .join("WinGet")
                .join("Links")
                .join("yt-dlp.exe"),
        );
        candidates.push(
            PathBuf::from(&local)
                .join("Programs")
                .join("Python")
                .join("Python312")
                .join("Scripts")
                .join("yt-dlp.exe"),
        );
    }
    if let Ok(profile) = std::env::var("USERPROFILE") {
        candidates.push(
            PathBuf::from(&profile)
                .join(".local")
                .join("bin")
                .join("yt-dlp.exe"),
        );
        candidates.push(
            PathBuf::from(&profile)
                .join("AppData")
                .join("Local")
                .join("Programs")
                .join("Python")
                .join("Python312")
                .join("Scripts")
                .join("yt-dlp.exe"),
        );
    }
    if let Some(p) = candidates.into_iter().find(|p| p.exists()) {
        return Some(p);
    }
    for dir in std::env::var_os("PATH")
        .unwrap_or_default()
        .to_string_lossy()
        .split(';')
    {
        let p = PathBuf::from(dir.trim()).join("yt-dlp.exe");
        if p.exists() {
            return Some(p);
        }
    }
    None
}

pub fn notify(title: &str, body: &str) {
    #[cfg(windows)]
    {
        let _ = notify_rust::Notification::new()
            .summary(title)
            .body(body)
            .appname("Diffract")
            .timeout(notify_rust::Timeout::Milliseconds(8000))
            .show();
    }
    #[cfg(not(windows))]
    {
        let _ = (title, body);
    }
}

pub fn completion_sound() {
    #[cfg(windows)]
    {
        use windows::Win32::System::Diagnostics::Debug::MessageBeep;
        use windows::Win32::UI::WindowsAndMessaging::MB_ICONASTERISK;
        unsafe {
            let _ = MessageBeep(MB_ICONASTERISK);
        }
    }
}

/// Attach to the parent console (CLI modes in a windows-subsystem build).
pub fn attach_parent_console() {
    #[cfg(windows)]
    {
        use windows::Win32::System::Console::AttachConsole;
        unsafe {
            let _ = AttachConsole(u32::MAX);
        }
    }
}

/// Windows personalization: true when apps prefer dark mode.
pub fn os_dark_mode() -> bool {
    #[cfg(windows)]
    {
        use windows::Win32::Foundation::ERROR_SUCCESS;
        use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
        let sub: Vec<u16> = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let val: Vec<u16> = "AppsUseLightTheme"
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let mut light: u32 = 1;
        let mut size = 4u32;
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                windows::core::PCWSTR(sub.as_ptr()),
                windows::core::PCWSTR(val.as_ptr()),
                RRF_RT_REG_DWORD,
                None,
                Some(&mut light as *mut u32 as *mut core::ffi::c_void),
                Some(&mut size),
            )
        };
        if status == ERROR_SUCCESS {
            light == 0
        } else {
            true
        }
    }
    #[cfg(not(windows))]
    {
        true
    }
}

/// Windows "client area animations" (reduced-motion) state.
pub fn animations_enabled_by_os() -> bool {
    #[cfg(windows)]
    {
        use windows::Win32::UI::WindowsAndMessaging::{
            SPI_GETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
        };
        let mut v: u32 = 1;
        let ok = unsafe {
            SystemParametersInfoW(
                SPI_GETCLIENTAREAANIMATION,
                0,
                Some(&mut v as *mut u32 as *mut core::ffi::c_void),
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
            )
            .is_ok()
        };
        ok && v != 0
    }
    #[cfg(not(windows))]
    {
        true
    }
}
