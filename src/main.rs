#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod add;
mod app;
mod bridge;
mod cli;
mod engine;
mod icons;
mod model;
mod platform;
mod settings;
mod theme;
mod tray;
mod ui;
mod util;

use std::io::Write;
use std::path::PathBuf;
use std::sync::mpsc;

use bridge::AddRequest;
use model::EngineCmd;

fn main() {
    install_crash_reporter();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let code = real_main(&args);
    std::process::exit(code);
}

fn install_crash_reporter() {
    std::panic::set_hook(Box::new(|info| {
        let message = format!("Diffract encountered a fatal error.\n\n{info}");
        settings::append_debug_log(&format!("panic: {message}"));
        #[cfg(windows)]
        {
            use windows::Win32::Foundation::HWND;
            use windows::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
            let wide =
                |s: &str| -> Vec<u16> { s.encode_utf16().chain(std::iter::once(0)).collect() };
            let m = wide(&message);
            let t = wide("Diffract stopped");
            unsafe {
                let _ = MessageBoxW(
                    HWND::default(),
                    windows::core::PCWSTR(m.as_ptr()),
                    windows::core::PCWSTR(t.as_ptr()),
                    MB_OK | MB_ICONERROR,
                );
            }
        }
    }));
}

#[derive(Debug, Default, Clone)]
struct CliAdd {
    url: String,
    folder: String,
    filename: String,
    category: String,
    tags: String,
    connections: usize,
    speed_limit: u64,
    username: String,
    password: String,
    user_agent: String,
    referer: String,
    cookies: String,
    no_start: bool,
    force_ytdlp: bool,
    magnet: String,
    torrent_file: String,
}

fn parse_add_args(args: &[String], start: usize) -> (CliAdd, Vec<String>) {
    let mut add = CliAdd::default();
    let mut positionals: Vec<String> = Vec::new();
    let mut i = start;
    while i < args.len() {
        let a = &args[i];
        let value = |i: &mut usize| -> String {
            if *i + 1 < args.len() {
                *i += 1;
                args[*i].clone()
            } else {
                String::new()
            }
        };
        match a.as_str() {
            "--folder" | "--tab" => add.folder = value(&mut i),
            "--filename" | "--out" | "--name" => add.filename = value(&mut i),
            "--category" => add.category = value(&mut i),
            "--tags" => add.tags = value(&mut i),
            "--connections" => add.connections = value(&mut i).parse().unwrap_or(0),
            "--speed-limit" | "--speed_limit" | "--limit" => {
                let v = value(&mut i);
                add.speed_limit = crate::util::parse_rate(&v).map(|f| f as u64).unwrap_or(0);
            }
            "--username" | "--user" => add.username = value(&mut i),
            "--password" => add.password = value(&mut i),
            "--user-agent" | "--ua" => add.user_agent = value(&mut i),
            "--referer" => add.referer = value(&mut i),
            "--cookies" | "--cookie" => add.cookies = value(&mut i),
            "--no-start" | "--queue" => add.no_start = true,
            "--yt-dlp" | "--site-video" => add.force_ytdlp = true,
            "--start" => add.no_start = false,
            "--magnet" => add.magnet = value(&mut i),
            "--torrent" => add.torrent_file = value(&mut i),
            _ => {
                if let Some(eq) = a.find('=') {
                    // --key=value forms
                    let (k, v) = (&a[..eq], &a[eq + 1..]);
                    match k {
                        "--folder" | "--tab" => add.folder = v.to_string(),
                        "--filename" | "--out" | "--name" => add.filename = v.to_string(),
                        "--category" => add.category = v.to_string(),
                        "--tags" => add.tags = v.to_string(),
                        "--connections" => add.connections = v.parse().unwrap_or(0),
                        "--speed-limit" | "--speed_limit" | "--limit" => {
                            add.speed_limit =
                                crate::util::parse_rate(v).map(|f| f as u64).unwrap_or(0)
                        }
                        "--username" | "--user" => add.username = v.to_string(),
                        "--password" => add.password = v.to_string(),
                        "--user-agent" | "--ua" => add.user_agent = v.to_string(),
                        "--referer" => add.referer = v.to_string(),
                        "--cookies" | "--cookie" => add.cookies = v.to_string(),
                        "--magnet" => add.magnet = v.to_string(),
                        "--yt-dlp" | "--site-video" => add.force_ytdlp = true,
                        "--torrent" => add.torrent_file = v.to_string(),
                        _ => positionals.push(a.clone()),
                    }
                } else if a.starts_with("--") {
                    // Unknown flag: ignore (forward-compatible).
                } else {
                    positionals.push(a.clone());
                }
            }
        }
        i += 1;
    }
    (add, positionals)
}

fn bridge_port() -> u16 {
    if let Ok(v) = std::env::var("DIFFRACT_PORT") {
        if let Ok(p) = v.parse::<u16>() {
            if p != 0 {
                return p;
            }
        }
    }
    settings::load_settings().bridge_port
}

fn console_out() -> Box<dyn Write> {
    // Release builds are windows-subsystem: stdout may not exist. Attach to
    // the parent console when possible so CLI output is visible.
    #[cfg(windows)]
    {
        platform::attach_parent_console();
    }
    Box::new(std::io::stdout())
}

fn real_main(args: &[String]) -> i32 {
    if args.iter().any(|a| a == "--version" || a == "-V") {
        let mut out = console_out();
        let _ = writeln!(out, "Diffract {}", env!("CARGO_PKG_VERSION"));
        return 0;
    }
    if args
        .iter()
        .any(|a| a == "--help" || a == "-h" || a == "help")
    {
        let mut out = console_out();
        print_help_to(&mut out);
        return 0;
    }
    if args.iter().any(|a| a == "--register") {
        return match platform::register_associations() {
            Ok(()) => {
                let mut out = console_out();
                let _ = writeln!(
                    out,
                    "Registered magnet:, .torrent and \"Download with Diffract…\" shell verbs."
                );
                0
            }
            Err(e) => {
                let mut out = console_out();
                let _ = writeln!(out, "Registration failed: {e}");
                1
            }
        };
    }
    if args.iter().any(|a| a == "--unregister") {
        platform::unregister_associations();
        let mut out = console_out();
        let _ = writeln!(out, "Removed Diffract associations.");
        return 0;
    }

    let first = args.first().cloned().unwrap_or_default();
    match first.as_str() {
        "download" => return cli::headless_download(&args[1..]),
        "resume" => return cli::headless_resume(&args[1..]),
        "pause" => return cli::forward_or_edit(&args[1..], "pause"),
        "delete" | "remove" => return cli::forward_or_edit(&args[1..], "delete"),
        "list" => return cli::cli_list(&args[1..]),
        "probe" => return cli::cli_probe(&args[1..]),
        _ => {}
    }

    // GUI path (possibly with pending adds / a preset folder).
    let (add_opts, positionals) = parse_add_args(args, 0);
    let settings_now = settings::load_settings();
    let port = bridge_port();

    // Single instance: a GUI is already running → forward and exit.
    if settings_now.bridge_enabled && bridge::ping(port) {
        let mut forwarded = false;
        if !add_opts.url.is_empty()
            || !positionals.is_empty()
            || !add_opts.magnet.is_empty()
            || !add_opts.torrent_file.is_empty()
        {
            let requests = build_add_requests(&add_opts, &positionals, &settings_now);
            for req in &requests {
                if bridge::forward_add(port, req) {
                    forwarded = true;
                }
            }
        }
        if !forwarded {
            // Even a bare launch (or --folder) should raise the window.
            // --folder forwarding: send a raise; the folder preset only
            // applies to fresh instances (documented in README).
            bridge::forward_raise(port);
        }
        return 0;
    }

    run_gui(add_opts, positionals, settings_now, port)
}

fn print_help_to(out: &mut dyn Write) {
    let _ = write!(out, "{}", help_text());
}

fn help_text() -> String {
    format!(
        "Diffract {} — download manager (Rust + Iced)\n\nUSAGE\n  diffract                     Open the Diffract window\n  diffract <url|magnet|file>…  Open Diffract with pending downloads\n  diffract --add <url> [--folder DIR] [--filename NAME] [--category NAME] [--tags a,b] [--connections N] [--speed-limit RATE] [--username U] [--password P] [--no-start]\n  diffract --folder <path>     Open Diffract (Add dialog uses this folder)\n  diffract --tab <path>        Pane-compatible alias of --folder\n  diffract download <url>      Headless foreground download (scripting)\n  diffract resume <id|all>     Headless: resume and download in foreground\n  diffract pause <id|all>      Pause (forwards to the running GUI if any)\n  diffract delete <id>         Remove from the list (forwards if GUI runs)\n  diffract list [--json]       Show downloads\n  diffract probe <url> [--json]  Print size/range/filename info for a URL\n  diffract --register          Register magnet:/.torrent + Pane shell verbs\n  diffract --unregister        Remove those registrations\n  diffract --version           Print version\n\nENVIRONMENT\n  DIFFRACT_HOME                Data directory (default %LOCALAPPDATA%\\Diffract)\n  PANE_EXE / DIFFRACT_PANE_EXE Pane executable override\n  DIFFRACT_PORT                Override the bridge/single-instance port\n",
        env!("CARGO_PKG_VERSION")
    )
}

fn build_add_requests(
    add: &CliAdd,
    positionals: &[String],
    settings_now: &settings::Settings,
) -> Vec<AddRequest> {
    let mut out = Vec::new();
    let mut urls: Vec<String> = Vec::new();
    if !add.url.is_empty() {
        urls.push(add.url.clone());
    }
    for p in positionals {
        urls.push(p.clone());
    }
    if !add.magnet.is_empty() {
        urls.push(add.magnet.clone());
    }
    for url in urls {
        if url.is_empty() {
            continue;
        }
        let mut req = AddRequest {
            url: url.clone(),
            filename: add.filename.clone(),
            folder: add.folder.clone(),
            category: add.category.clone(),
            tags: add
                .tags
                .split(',')
                .map(|t| t.trim().to_string())
                .filter(|t| !t.is_empty())
                .collect(),
            auto_start: !add.no_start,
            connections: add.connections,
            speed_limit: add.speed_limit,
            force_ytdlp: add.force_ytdlp,
            source: "cli".to_string(),
            username: add.username.clone(),
            password: add.password.clone(),
            user_agent: add.user_agent.clone(),
            referer: add.referer.clone(),
            cookies: add.cookies.clone(),
            ..Default::default()
        };
        if crate::engine::parse::looks_like_magnet(&url) {
            req.magnet = url.clone();
        }
        let p = PathBuf::from(&url);
        if p.is_file() {
            if p.extension()
                .and_then(|e| e.to_str())
                .map(|e| e.eq_ignore_ascii_case("torrent"))
                == Some(true)
            {
                req.torrent_file = url.clone();
                req.url = url.clone();
            }
        }
        let _ = settings_now;
        out.push(req);
    }
    if !add.torrent_file.is_empty() {
        out.push(AddRequest {
            url: add.torrent_file.clone(),
            torrent_file: add.torrent_file.clone(),
            folder: add.folder.clone(),
            category: add.category.clone(),
            auto_start: !add.no_start,
            ..Default::default()
        });
    }
    if out.is_empty() && !add.folder.is_empty() {
        // --folder alone: raise + preset for a fresh instance.
        let _ = &add.folder;
    }
    out
}

fn run_gui(
    add_opts: CliAdd,
    positionals: Vec<String>,
    settings_now: settings::Settings,
    port: u16,
) -> i32 {
    use std::sync::Arc;
    let (cmd_tx, cmd_rx) = tokio::sync::mpsc::channel::<EngineCmd>(1024);
    let (ev_tx, ev_rx) = mpsc::channel::<model::EngineEvent>();
    let (bridge_tx, bridge_rx) = mpsc::channel::<bridge::BridgeEvent>();
    let bridge_shared: bridge::SharedBridge =
        Arc::new(std::sync::Mutex::new(bridge::BridgeShared::default()));

    let rt = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .worker_threads(4)
        .build()
    {
        Ok(r) => r,
        Err(e) => {
            eprintln!("Failed to start async runtime: {e}");
            return 1;
        }
    };
    // Intentionally leaked: the runtime must outlive the GUI loop.
    let rt_ref: &'static tokio::runtime::Runtime = Box::leak(Box::new(rt));
    let engine_shared = engine::EngineShared::new(&settings_now);
    rt_ref.spawn(engine::run_engine_loop(
        cmd_rx,
        ev_tx.clone(),
        engine_shared.clone(),
    ));
    if settings_now.bridge_enabled {
        rt_ref.spawn(bridge::run_bridge(port, bridge_tx, bridge_shared.clone()));
    }
    let (tray_handle, tray_rx) = if settings_now.show_tray_icon {
        match tray::spawn_tray() {
            Some((h, rx)) => (Some(h), Some(rx)),
            None => (None, None),
        }
    } else {
        (None, None)
    };

    let pending_adds = build_add_requests(&add_opts, &positionals, &settings_now);
    let preset_folder = if add_opts.folder.is_empty() {
        None
    } else {
        Some(add_opts.folder.clone())
    };
    let launch = app::AppLaunch {
        cmd_tx,
        events_rx: ev_rx,
        bridge_rx,
        tray: tray_handle,
        tray_rx,
        bridge_shared: bridge_shared.clone(),
        pending_adds,
        preset_folder,
        engine_shared,
    };

    let window_icon = iced::window::icon::from_file_data(
        include_bytes!("../assets/icons/png/diffract-64.png"),
        None,
    )
    .ok();
    let launch_shared = std::sync::Arc::new(std::sync::Mutex::new(Some(launch)));
    let result = iced::application(
        {
            let launch_shared = launch_shared.clone();
            move || {
                let launch = launch_shared
                    .lock()
                    .unwrap()
                    .take()
                    .expect("boot called twice");
                app::boot(launch)
            }
        },
        app::update,
        app::view,
    )
    .title("Diffract")
    .window(iced::window::Settings {
        size: iced::Size::new(
            settings_now.window_width.clamp(780.0, 3840.0),
            settings_now.window_height.clamp(520.0, 2160.0),
        ),
        min_size: Some(iced::Size::new(780.0, 520.0)),
        position: iced::window::Position::Centered,
        icon: window_icon,
        // REQUIRED for close-to-tray: with the default `true`, Iced
        // closes the window itself on WM_CLOSE and the
        // `window::close_requests()` subscription never fires — the
        // previous build's close-to-tray handler was dead code and
        // the app always exited. With `false`, we decide: hide to
        // tray while downloading (Auto), or close explicitly.
        exit_on_close_request: false,
        ..Default::default()
    })
    .subscription(app::subscription)
    // Dynamic theme: the old fixed `Theme::Dark` made every Iced-
    // styled widget (inputs, scrollbars, checkboxes) render dark
    // even in Light mode, fighting the app's own palette and making
    // text unreadable. Follow the Settings theme choice live.
    .theme(|app: &app::App| {
        if app.is_dark() {
            iced::Theme::Dark
        } else {
            iced::Theme::Light
        }
    })
    // One consistent UI font everywhere (labels, inputs, editors)
    // instead of mixing Segoe UI text with the renderer default in
    // input fields.
    .default_font(iced::Font {
        // Startup font from settings (runtime changes flow through
        // ui_font() in dialogs, which every text helper uses).
        family: iced::font::Family::Name(Box::leak(
            if settings_now.font_family.trim().is_empty() {
                "Segoe UI".to_string()
            } else {
                settings_now.font_family.trim().to_string()
            }
            .into_boxed_str(),
        )),
        ..Default::default()
    })
    .run();
    match result {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("Diffract failed to start: {e}");
            settings::append_debug_log(&format!("gui start failed: {e}"));
            1
        }
    }
}
