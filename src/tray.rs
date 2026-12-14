//! System-tray icon on its own Win32 thread (message pump + NOTIFYICON).
//! The icon is drawn programmatically (32×32): gradient tile, download
//! arrow (or check when everything is done) and a live progress bar —
//! the FDM behaviour, but updated smoothly from the UI tick.
//! Menu/popups run on the tray thread; commands return over a channel.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, mpsc};

#[derive(Debug, Clone)]
pub struct TrayState {
    pub tooltip: String,
    pub progress: f32, // 0..1 across active downloads
    pub all_done: bool,
    pub down_bps: f64,
    pub up_bps: f64,
}

impl Default for TrayState {
    fn default() -> Self {
        TrayState {
            tooltip: "Diffract".to_string(),
            progress: 0.0,
            all_done: false,
            down_bps: 0.0,
            up_bps: 0.0,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum TrayCmd {
    ToggleWindow,
    PauseAll,
    ResumeAll,
    Exit,
}

pub struct TrayHandle {
    state: Arc<Mutex<TrayState>>,
    thread_id: Arc<AtomicU32>,
    alive: Arc<AtomicBool>,
}

impl TrayHandle {
    pub fn update(&self, s: TrayState) {
        *self.state.lock().unwrap() = s;
        self.post(WM_TRAY_UPDATE);
    }
    pub fn shutdown(&self) {
        self.alive.store(false, Ordering::SeqCst);
        self.post(WM_TRAY_QUIT);
    }
    fn post(&self, msg: u32) {
        #[cfg(windows)]
        {
            use windows::Win32::UI::WindowsAndMessaging::PostThreadMessageW;
            let tid = self.thread_id.load(Ordering::SeqCst);
            if tid != 0 {
                unsafe {
                    let _ = PostThreadMessageW(
                        tid,
                        msg,
                        windows::Win32::Foundation::WPARAM(0),
                        windows::Win32::Foundation::LPARAM(0),
                    );
                }
            }
        }
        #[cfg(not(windows))]
        {
            let _ = msg;
        }
    }
}

const WM_TRAY_UPDATE: u32 = 0x8001; // WM_USER + 1 (custom range beyond WM_USER)
const WM_TRAY_QUIT: u32 = 0x8002;
const WM_TRAY_CALLBACK: u32 = 0x8003;
const TRAY_ID: u32 = 1;

const CMD_OPEN: usize = 1001;
const CMD_PAUSE_ALL: usize = 1002;
const CMD_RESUME_ALL: usize = 1003;
const CMD_EXIT: usize = 1004;
const CMD_SPEED: usize = 1005;

static SHARED: std::sync::OnceLock<Arc<Mutex<TrayState>>> = std::sync::OnceLock::new();
static CMDS: std::sync::OnceLock<mpsc::Sender<TrayCmd>> = std::sync::OnceLock::new();
static HWND_HOLDER: std::sync::OnceLock<Mutex<isize>> = std::sync::OnceLock::new();

fn shared_state() -> Arc<Mutex<TrayState>> {
    SHARED
        .get_or_init(|| Arc::new(Mutex::new(TrayState::default())))
        .clone()
}

/// Spawn the tray thread. Returns a handle plus a receiver for tray commands.
pub fn spawn_tray() -> Option<(TrayHandle, mpsc::Receiver<TrayCmd>)> {
    #[cfg(not(windows))]
    {
        None
    }
    #[cfg(windows)]
    {
        let (tx, rx) = mpsc::channel::<TrayCmd>();
        let _ = CMDS.set(tx);
        let state = shared_state();
        let thread_id = Arc::new(AtomicU32::new(0));
        let alive = Arc::new(AtomicBool::new(true));
        let handle = TrayHandle {
            state: state.clone(),
            thread_id: thread_id.clone(),
            alive: alive.clone(),
        };
        let thread_state = state;
        let thread_alive = alive.clone();
        std::thread::Builder::new()
            .name("diffract-tray".to_string())
            .spawn(move || tray_thread(thread_state, thread_id, thread_alive))
            .ok()?;
        Some((handle, rx))
    }
}

#[cfg(windows)]
fn tray_thread(state: Arc<Mutex<TrayState>>, thread_id: Arc<AtomicU32>, alive: Arc<AtomicBool>) {
    use windows::Win32::Foundation::{HINSTANCE, LPARAM, LRESULT, WPARAM};
    
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::Shell::{
        NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
        Shell_NotifyIconW,
    };
    use windows::Win32::UI::WindowsAndMessaging::*;

    unsafe extern "system" fn wnd_proc(
        hwnd: windows::Win32::Foundation::HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT { unsafe {
        match msg {
            x if x == WM_TRAY_CALLBACK => {
                let mouse = (lparam.0 & 0xffff) as u32;
                if mouse == WM_LBUTTONUP || mouse == WM_LBUTTONDBLCLK {
                    send_cmd(TrayCmd::ToggleWindow);
                } else if mouse == WM_RBUTTONUP {
                    show_menu(hwnd);
                }
                LRESULT(0)
            }
            x if x == WM_TRAY_UPDATE => {
                refresh_icon(hwnd);
                LRESULT(0)
            }
            WM_COMMAND => {
                match (wparam.0 & 0xffff) as u32 {
                    x if x == CMD_OPEN as u32 => send_cmd(TrayCmd::ToggleWindow),
                    x if x == CMD_PAUSE_ALL as u32 => send_cmd(TrayCmd::PauseAll),
                    x if x == CMD_RESUME_ALL as u32 => send_cmd(TrayCmd::ResumeAll),
                    x if x == CMD_EXIT as u32 => send_cmd(TrayCmd::Exit),
                    _ => {}
                }
                LRESULT(0)
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }}

    unsafe fn send_cmd(c: TrayCmd) {
        if let Some(tx) = CMDS.get() {
            let _ = tx.send(c);
        }
    }

    unsafe fn show_menu(hwnd: windows::Win32::Foundation::HWND) { unsafe {
        use windows::Win32::Foundation::POINT;
        use windows::Win32::UI::WindowsAndMessaging::*;
        let menu = match CreatePopupMenu() {
            Ok(m) => m,
            Err(_) => return,
        };
        let st = shared_state();
        let (tip, down, up) = {
            let s = st.lock().unwrap();
            (s.tooltip.clone(), s.down_bps, s.up_bps)
        };
        let _ = tip;
        let speed_label = format!(
            "↓ {}   ↑ {}",
            crate::util::format_speed(down),
            crate::util::format_speed(up)
        );
        let wide = |s: &str| -> Vec<u16> { s.encode_utf16().chain(std::iter::once(0)).collect() };
        // Disabled speed readout first, then actions. The OS copies menu
        // strings, so leaking these tiny buffers is intentional and bounded.
        let speed_w = wide(&speed_label);
        let _ = InsertMenuW(
            menu,
            0,
            MF_BYPOSITION | MF_STRING | MF_DISABLED,
            CMD_SPEED,
            windows::core::PCWSTR(speed_w.as_ptr()),
        );
        Box::leak(speed_w.into_boxed_slice());
        let _ = InsertMenuW(
            menu,
            1,
            MF_BYPOSITION | MF_SEPARATOR,
            0,
            windows::core::PCWSTR::null(),
        );
        let items: [(usize, &str); 4] = [
            (CMD_OPEN, "Open Diffract"),
            (CMD_PAUSE_ALL, "Pause all downloads"),
            (CMD_RESUME_ALL, "Resume all downloads"),
            (CMD_EXIT, "Exit Diffract"),
        ];
        let mut pos: u32 = 2;
        for (id, label) in items {
            let w = wide(label);
            let _ = InsertMenuW(
                menu,
                pos,
                MF_BYPOSITION | MF_STRING,
                id,
                windows::core::PCWSTR(w.as_ptr()),
            );
            pos += 1;
            Box::leak(w.into_boxed_slice());
        }
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let _ = SetForegroundWindow(hwnd);
        let _ = TrackPopupMenu(
            menu,
            TPM_RIGHTBUTTON | TPM_BOTTOMALIGN,
            pt.x,
            pt.y,
            0,
            hwnd,
            None,
        );
        let _ = DestroyMenu(menu);
        let _ = PostMessageW(hwnd, WM_NULL, WPARAM(0), LPARAM(0));
    }}

    unsafe fn make_icon(state: &TrayState) -> windows::Win32::UI::WindowsAndMessaging::HICON { unsafe {
        draw_icon(state)
    }}

    unsafe fn refresh_icon(hwnd: windows::Win32::Foundation::HWND) { unsafe {
        use windows::Win32::UI::Shell::{
            NIF_ICON, NIF_TIP, NIM_MODIFY, NOTIFYICONDATAW, Shell_NotifyIconW,
        };
        let st = shared_state();
        let s = st.lock().unwrap().clone();
        let tip: Vec<u16> = s
            .tooltip
            .encode_utf16()
            .take(127)
            .chain(std::iter::once(0))
            .collect();
        let icon = make_icon(&s);
        let mut nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: TRAY_ID,
            uFlags: NIF_ICON | NIF_TIP,
            hIcon: icon,
            ..Default::default()
        };
        nid.szTip[..tip.len().min(128)].copy_from_slice(&tip[..tip.len().min(128)]);
        let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
        if !icon.is_invalid() {
            let _ = windows::Win32::UI::WindowsAndMessaging::DestroyIcon(icon);
        }
    }}

    unsafe fn draw_icon(state: &TrayState) -> windows::Win32::UI::WindowsAndMessaging::HICON { unsafe {
        use windows::Win32::Graphics::Gdi::*;
        const S: i32 = 32;
        let dc = GetDC(None);
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: S,
                biHeight: -S,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let color_bmp = CreateDIBSection(dc, &bmi, DIB_RGB_COLORS, &mut bits, None, 0);
        let _ = ReleaseDC(None, dc);
        let Ok(color_bmp) = color_bmp else {
            return windows::Win32::UI::WindowsAndMessaging::HICON::default();
        };
        let pixels = std::slice::from_raw_parts_mut(bits as *mut u8, (S * S * 4) as usize);
        paint_pixels(pixels, S as usize, state);
        let mask_bmp = CreateBitmap(S, S, 1, 1, None);
        let mut info = ICONINFO {
            fIcon: windows::Win32::Foundation::BOOL(1),
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: mask_bmp,
            hbmColor: color_bmp,
        };
        let icon = CreateIconIndirect(&mut info);
        let _ = DeleteObject(windows::Win32::Graphics::Gdi::HGDIOBJ(color_bmp.0));
        let _ = DeleteObject(windows::Win32::Graphics::Gdi::HGDIOBJ(mask_bmp.0));
        icon.unwrap_or_default()
    }}

    unsafe fn paint_pixels(p: &mut [u8], s: usize, state: &TrayState) {
        // BGRA background gradient with rounded corners.
        for y in 0..s {
            for x in 0..s {
                let i = (y * s + x) * 4;
                // rounded corner alpha mask (radius 7)
                let cx = x.min(s - 1 - x);
                let cy = y.min(s - 1 - y);
                let corner = cx < 7 && cy < 7;
                let inside = if corner {
                    let dx = (6 - cx) as f32;
                    let dy = (6 - cy) as f32;
                    dx * dx + dy * dy <= 6.2 * 6.2
                } else {
                    true
                };
                if !inside {
                    p[i..i + 4].copy_from_slice(&[0, 0, 0, 0]);
                    continue;
                }
                let t = y as f32 / (s - 1) as f32;
                // #2563EB -> #7C3AED (BGRA order below)
                let r = (0x25u32 + ((0x7C - 0x25) as f32 * t) as u32) as u8;
                let g = (0x63u32 + ((0x3A - 0x63) as f32 * t) as u32) as u8;
                let b = (0xEB) as u8;
                p[i] = b;
                p[i + 1] = g;
                p[i + 2] = r;
                p[i + 3] = 255;
            }
        }
        let set = |p: &mut [u8], x: i32, y: i32| {
            if x >= 0 && y >= 0 && (x as usize) < s && (y as usize) < s {
                let i = (y as usize * s + x as usize) * 4;
                p[i] = 255;
                p[i + 1] = 255;
                p[i + 2] = 255;
                p[i + 3] = 255;
            }
        };
        if state.all_done {
            // check mark
            for k in 0..6 {
                set(p, 8 + k, 17 - k);
                set(p, 8 + k, 18 - k);
            }
            for k in 0..11 {
                set(p, 13 + k, 12 + k);
                set(p, 13 + k, 13 + k);
            }
        } else {
            // download arrow: shaft + head
            for y in 6..16 {
                for x in 14..18 {
                    set(p, x, y);
                }
            }
            for row in 0..8 {
                let half = 1 + row;
                for x in 16 - half..16 + half {
                    set(p, x, 15 + row);
                }
            }
        }
        // progress bar (bottom)
        let bar_y0 = 26i32;
        let bar_y1 = 29i32;
        let x0 = 5i32;
        let x1 = 27i32;
        let prog = state.progress.clamp(0.0, 1.0);
        let filled_to = x0 + ((x1 - x0) as f32 * prog).round() as i32;
        for y in bar_y0..=bar_y1 {
            for x in x0..=x1 {
                let i = (y as usize * s + x as usize) * 4;
                if x <= filled_to {
                    p[i] = 255;
                    p[i + 1] = 255;
                    p[i + 2] = 255;
                    p[i + 3] = 255;
                } else {
                    p[i] = 255;
                    p[i + 1] = 255;
                    p[i + 2] = 255;
                    p[i + 3] = 110;
                }
            }
        }
    }

    // --- thread body ---
    unsafe {
        thread_id.store(
            windows::Win32::System::Threading::GetCurrentThreadId(),
            Ordering::SeqCst,
        );
        let hinstance = match GetModuleHandleW(None) {
            Ok(h) => HINSTANCE(h.0),
            Err(_) => HINSTANCE(std::ptr::null_mut()),
        };
        let class_name: Vec<u16> = "DiffractTrayWindow"
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinstance,
            hIcon: Default::default(),
            hCursor: Default::default(),
            hbrBackground: Default::default(),
            lpszMenuName: windows::core::PCWSTR::null(),
            lpszClassName: windows::core::PCWSTR(class_name.as_ptr()),
        };
        let atom = RegisterClassW(&wc);
        let _ = atom;
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            windows::core::PCWSTR(class_name.as_ptr()),
            windows::core::PCWSTR(class_name.as_ptr()),
            WINDOW_STYLE::default(),
            0,
            0,
            0,
            0,
            None,
            None,
            hinstance,
            None,
        );
        let Ok(hwnd) = hwnd else {
            return;
        };
        let _ = HWND_HOLDER.set(Mutex::new(hwnd.0 as isize));
        let _ = ShowWindow(hwnd, SW_HIDE);
        // Add icon.
        {
            let s = state.lock().unwrap().clone();
            let tip: Vec<u16> = s
                .tooltip
                .encode_utf16()
                .take(127)
                .chain(std::iter::once(0))
                .collect();
            let icon = draw_icon(&s);
            let mut nid = NOTIFYICONDATAW {
                cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: hwnd,
                uID: TRAY_ID,
                uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
                uCallbackMessage: WM_TRAY_CALLBACK,
                hIcon: icon,
                ..Default::default()
            };
            nid.szTip[..tip.len().min(128)].copy_from_slice(&tip[..tip.len().min(128)]);
            let _ = Shell_NotifyIconW(NIM_ADD, &nid);
            if !icon.is_invalid() {
                let _ = windows::Win32::UI::WindowsAndMessaging::DestroyIcon(icon);
            }
        }
        let mut msg = MSG::default();
        while alive.load(Ordering::SeqCst) && GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        // Remove icon.
        let nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: TRAY_ID,
            ..Default::default()
        };
        let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
        let _ = nid;
        let _ = DestroyWindow(hwnd);
    }
}

#[cfg(not(windows))]
fn _unused(_: &TrayState) {}

