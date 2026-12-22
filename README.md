# Diffract

**A fast, fluid download manager for Windows — a from-scratch remake of
Free Download Manager, rebuilt in Rust + [Iced](https://iced.rs) 0.14.**

Segmented HTTP/FTP downloads with resume, BitTorrent + magnet links with
seeding, HLS streams, Metalink, batch & site-explorer imports, a weekly
scheduler, categories/tags, global + per-download speed limits, a
browser-capture bridge with **website/size/storage capture rules**,
a live tray icon that keeps Diffract running in the background while
downloads finish — and **native integration with
[Pane](https://github.com/shahittoshariear-spec/Pane)**, the companion
Rust file manager. The UI deliberately mirrors FDM's workflow (toolbar →
category sidebar → download table → bottom details panel → status bar)
with smooth, Fluent-style motion on every interaction.

![Diffract icon](assets/icons/png/diffract-128.png)

---

## ⚠ Instructions for future agents — read this first

These rules come from the project owner. Follow them in every session:

1. **Keep ALL work inside `S:\Personal Code\Diffract`** (this folder).
   Do not modify the FDM installation
   (`C:\Users\shahi\AppData\Local\Softdeluxe\Free Download Manager`),
   do not modify the Pane project (`S:\Personal Code\Pane`), and do not
   scatter scratch files elsewhere. Test artifacts belong in `%TEMP%`
   (e.g. `/tmp/dftest/…` from the Git-Bash shell) and must be cleaned up.
2. **Icons are supplied** in `Diffract-Windows-Icons.zip` (extracted to
   `assets/icons/`). `assets/icons/diffract.ico` is embedded into the
   `.exe` by `build.rs` (winresource) and the tray icon is drawn
   programmatically — do not regenerate or replace the brand artwork
   unless the owner supplies new files.
3. **Pane native support is a first-class feature** (see the
   [Pane integration](#pane-integration-native-support) section). Any
   change you make must keep `Open in Pane`, the
   `Download with Diffract…` shell verbs, and the `--folder`/`--tab`
   CLI behaviour working. If you touch Pane-side behaviour, propose the
   patch in this README — do not edit the Pane repo from here.
4. **Update this README in the same change** whenever you add, remove,
   or alter a feature, a setting, a CLI flag, a bridge endpoint, or a
   known limitation. Keep the parity matrix honest.
5. Build and test before declaring done:
   ```sh
   cargo build            # debug
   cargo test             # unit tests (bencode, parsers, util, torrent meta)
   cargo check 2>&1 | tail -n 3   # must finish with 0 warnings
   ```
   `cargo fix --bin diffract --allow-dirty --allow-no-vcs` is safe to
   run for machine-applicable warning fixes (it was used heavily here).
6. Iced **0.14** API notes that bit us (save yourself the pain):
   - Functional builder: `iced::application(boot, update, view)` where
     boot is `Fn() -> (State, Task)` — wrap one-shot launch state in
     `Arc<Mutex<Option<_>>>` because boot must be `Fn`, not `FnOnce`.
   - `Text::style` takes a closure; use `.color(Color)` instead.
   - `checkbox::Style` has **no** `Default` — set all four fields
     (`text_color` is `Option<Color>`).
   - `text_editor::Style` is passed as a closure `Fn(&Theme, Status)`.
   - Rules are free functions: `iced::widget::rule::horizontal(1.0)` /
     `vertical(1.0)` (there is no `Rule::horizontal` constructor).
   - `MouseArea` has no `.width()`/`.height()` — wrap it in a `container`.
   - `Column` has no `.style()` — wrap it in a `container`.
   - `iced::window::Event` has `FileDropped` but **no** `TextDropped`;
     mouse `ButtonPressed` carries no modifiers (track Ctrl/Shift from
     keyboard events in `app::map_event`).
   - Close-to-tray: subscribe `window::close_requests()`, then
     `window::set_mode(id, Mode::Hidden)`; restore with
     `set_mode(Windowed)` + `minimize(id, false)` + `gain_focus(id)`.
   - Canvas `Program` in 0.14 is generic:
     `impl<Theme, Renderer> canvas::Program<Message, Theme, Renderer>`
     with `Renderer: iced::advanced::graphics::geometry::Renderer`
     (the `advanced` feature is enabled for this), and paths are built
     with `Path::new(|p| …)` (`p.quadratic_curve_to(ctrl, to)`).
   - The windows crate is pinned to **0.58** (same as Pane):
     `Win32::System::Diagnostics::ToolHelp`, `HKEY` lives in
     `Win32::System::Registry`, `HICON`/`DestroyIcon` live in
     `Win32::UI::WindowsAndMessaging`, `MessageBeep` lives in
     `Win32::System::Diagnostics::Debug`, `PCWSTR::null()` (no
     `default()`), `SPI_GETCLIENTAREAANIMATION`.
7. The dev shell is Git Bash (`sh`) on Windows: `/tmp/…` maps to
   `C:\Users\shahi\AppData\Local\Temp\…` for native exes but **Python
   sees `/tmp` differently** — in Python checks use the explicit
   `C:/Users/shahi/AppData/Local/Temp/…` path. Background servers die
   when their shell exits: start the test server and the client **in
   the same shell invocation**.
8. Headless downloads that seed (BitTorrent) run until cancelled —
   expected. Use `timeout` in tests and verify the file on disk.

---

## Quick start

```sh
cargo build --release
# → target\release\diffract.exe   (icon embedded, windows-subsystem)

target\release\diffract.exe            # open the GUI
target\release\diffract.exe --register # magnet:/.torrent + Pane shell verbs (HKCU, reversible)
```

Requirements: Windows 10/11, Rust ≥ 1.88 (for Iced 0.14). No runtime
dependencies; `ffmpeg.exe` is used opportunistically for the media
converters when found (PATH, next to `diffract.exe`, or FDM's bundled
copy).

**Installer (v0.2.0):** `setup.exe` installs per-user to
`%LOCALAPPDATA%\Programs\Diffract\diffract.exe` (no admin rights),
creates Desktop + Start Menu shortcuts, registers magnet/.torrent
associations, adds an HKCU uninstall entry (Uninstall via Settings ▸
Apps or `uninstall.exe --uninstall`), and supports `--silent` /
`--no-launch`. Source: `installer/Setup.cs`; rebuild with
`sh scripts/build-installer.sh` → `dist/diffract.exe`, `dist/setup.exe`.

### Smoke tests shipped in `scripts/`

| Script | What it does |
| --- | --- |
| `scripts/testserver.py 8791` | Range-capable HTTP server: segmented file, redirect, HLS playlist + segments, link page, batch list |
| `scripts/bt-test-seeder.py out.torrent` | UDP tracker + BT seeder (BEP 9 metadata too); prints a magnet link |
| `scripts/ftp-test-server.py 39021` | Passive FTP server with one deterministic file |
| `scripts/gui-smoke.sh` + `scripts/screenshot.ps1` | Launch the GUI, add downloads via the bridge, screenshot / click via Win32 |

Verified end-to-end during development (byte-exact hashes):
segmented HTTP download, kill-and-resume of a throttled segmented
download, HLS assembly, **AES-128 encrypted HLS** (key fetch + IV
derivation from the media sequence, verified against an
openssl-encrypted local stream), FTP download, `.torrent` download via UDP
tracker, magnet metadata + download, GUI bridge add → completion,
association register/unregister. `cargo test`: **17 unit tests pass,
0 warnings**. Also verified in the 2026-12 overhaul: throttled
downloads report live progress at the configured rate, close-to-tray
(Auto: hide while downloading, exit when idle; requires
`exit_on_close_request: false`), capture-rule routing/filtering via
`POST /capture`, and headless yt-dlp downloads (generic extractor
against the local test server; YouTube extraction depends on the
installed yt-dlp + network conditions). The polish pass verified
native title-bar theme sync (dark + light), the speed-limiter dialog
(apply persists `global_speed_limit` live), window-size restore, and
drag-resizing the bottom details panel (persists `bottom_panel_height`).

---

## CLI reference

```
diffract                        Open the GUI (forwards to the running instance if any)
diffract <url|magnet|file>…     Open the GUI with the Add dialog prefilled
diffract --add <url> [opts]     Same, with options:
  --folder DIR  --filename/--out NAME  --category NAME  --tags a,b
  --connections N  --speed-limit 10MiB/s  --username U  --password P
  --user-agent UA  --referer URL  --cookies STR  --no-start
  --yt-dlp         Force yt-dlp extraction (site video, see below)
diffract --folder <path>        GUI + Add dialog preset to a folder
diffract --tab <path>           Pane-compatible alias of --folder
diffract download <url> [opts]  Headless foreground download (scripting/CI).
                                Prints progress; Ctrl+C pauses & persists the
                                chunk map; exit 0 done / 2 paused / 1 failed.
diffract resume <id|all>        Headless: resume in the foreground
                                (forwards to the GUI when it is running)
diffract pause <id|all>         Pause (forwards to GUI, else edits downloads.json)
diffract delete <id>            Remove from the list (same forwarding rules)
diffract list [--json]          Show downloads (bridge summary if GUI runs)
diffract probe <url> [--json]   Size / range support / suggested filename
diffract --register             HKCU: magnet:, .torrent, "Download with Diffract…"
diffract --unregister           Remove those registrations
diffract --version / --help
```

Environment: `DIFFRACT_HOME` (data dir override — used by all tests),
`DIFFRACT_PORT` (bridge port override), `DIFFRACT_PANE_EXE` / `PANE_EXE`
(Pane executable override), `DIFFRACT_BT_DEBUG=1` (protocol traces on
stderr for the metadata fetcher).

Data lives in `%LOCALAPPDATA%\Diffract\` (`settings.json`,
`downloads.json`, `torrents\*.torrent`, `diffract.log`); falls back to
`<exe dir>\.diffract` when `%LOCALAPPDATA%` is unset.

---

## Bridge API (localhost only, `127.0.0.1:32145`)

The bridge enables browser capture, single-instance forwarding, and
scripting. CORS is wide open locally; the port is configurable in
Settings ▸ Capture & Browser (applies after restart).

| Endpoint | Description |
| --- | --- |
| `GET /ping` | `{"app":"Diffract","version":…,"pid":…}` |
| `GET /add?url=…&filename=&folder=&category=&tags=&connections=&speed_limit=&priority=&autoStart=true&magnet=&torrent_file=` | Add a download (also used for single-instance forwarding; bare `/add` raises the window) |
| `POST /add` | JSON body; fields mirror the query params plus `mirrors[]`, `username`, `password`, `userAgent`, `referer`, `cookies`, `headers`, `checksumAlgo`/`checksum`, `comment` |
| `POST /capture` | Browser-extension payload (same fields; `download` sub-object also accepted). Capture rules (below) gate automatic captures; explicit adds (`"explicit":true`) always pass. Missing `filename` is auto-guessed |
| `GET /rules` | Current capture rules as published by the GUI |
| `GET /downloads` | JSON summaries: id, name, status, progress, speed, size, downloaded |
| `GET /speed` | `{"down_bps":…,"up_bps":…,"active":…}` |
| `POST /command` | `{"action":"pause|resume|delete|pause_all|resume_all","id":…}` |

A ready-made MV3 capture extension lives in
[`scripts/browser-extension/`](scripts/browser-extension/README.md)
(install via `chrome://extensions` → Developer mode → Load unpacked).
For **Helium Browser** there is a dedicated Chromium MV3 extension in
[`scripts/browser-extension-helium/`](scripts/browser-extension-helium/README.md):
it auto-captures downloads at/above a configurable threshold (default
**1 GB**, GB or MB) and starts them in Diffract automatically (toggle in
the popup), with a right-click “Download with Diffract…” action.
It cancels Chrome's own download **only after** Diffract confirms
`{"captured":true}` (see capture rules below), forwards cookies and
the file size, and adds a “Download with Diffract…” link context menu.

### Capture rules — website · size · storage (Settings ▸ Capture & Browser)

A rule says: *downloads started anywhere (browser extension,
clipboard monitor, bridge) from this website, of at least/…
at most this size, of these types, are caught by Diffract and saved
to this folder* — with optional category/tags, connections, speed
limit and auto-start choice. The editor is on
**Settings ▸ Capture & Browser ▸ Capture rules**:

- **Website**: a host (`example.com` also matches subdomains),
  `*.example.com`, a URL prefix (`https://files.example.com/dir`),
  or empty for *any* website.
- **Size**: min/max in MiB (plain numbers are MiB; `512KiB`,
  `1.5GiB`, `200MB` also parse; empty/`0` = no bound). When the
  browser hasn't reported a size yet, the bridge probes the URL
  (HEAD, then a 1-byte range request) before deciding; a failed
  probe never loses the download (unknown size passes).
- **Storage/routing**: destination folder (empty = default/category
  folder), category, tags, connections, per-download speed limit,
  start-immediately vs. queued.
- **Semantics**: with rules configured and *Use capture rules* on,
  an *automatic* browser capture that matches no rule is answered
  `{"captured":false}` and the browser keeps its own download.
  Explicit actions (extension context menu, CLI `--add`, the Add
  dialog, clipboard-toast clicks) are **always** accepted and
  merely routed by a matching rule. Rules are matched in list
  order; the first match wins. Clipboard links are gated the same
  way (size unknown there, so the size gate passes optimistically).
  Duplicate automatic captures of the same URL+file are de-duplicated.

Payload fields the bridge understands for this: `size`/`fileSize`,
`explicit` (bool), `source` (`browser`/`clipboard`/`cli`), and
`ytDlp:true` to force yt-dlp extraction.

---

## Pane integration (native support)

Diffract and Pane are sibling Rust apps by the same author; they talk
through Pane's existing, stable surfaces — **no Pane changes needed**:

**Diffract → Pane (implemented in `src/platform.rs`):**
- `find_pane_exe()` locates Pane via: settings override →
  `PANE_EXE`/`DIFFRACT_PANE_EXE` env → HKCU App Paths → well-known
  installs (`%LOCALAPPDATA%\Programs\Pane\pane.exe`, the dev checkouts
  under `S:\Personal Code\Pane\target\…`) → PATH → next to `diffract.exe`.
- “Open containing folder **in Pane**” (row context menu, General tab,
  toasts) launches `pane.exe <folder>`. Pane's own single-instance
  `WM_COPYDATA` forwarding then opens a **new tab in the running Pane
  window and raises it** — exactly like double-clicking a folder.
- The Add dialog's folder-picker has a Pane button that opens the
  folder in Pane first, so you can navigate visually, then type/pick.
- The status bar shows Pane detection/running state
  (`is_pane_running()` via ToolHelp32 snapshot).
- Setting *File manager for “Open folder” actions*:
  Auto (Pane if found, else Explorer) / Pane / Explorer.

**Pane → Diffract (registry, HKCU — reversible, no elevation):**
`diffract --register` writes:
- `Software\Classes\Applications\diffract.exe\shell\open\command`
- `.torrent` → `Diffract.Torrent` → `diffract.exe "%1"`
- `magnet` URL protocol → `diffract.exe "%1"`
- `Folder`/`Directory` shell verb **“Download with Diffract…”** →
  `diffract.exe --folder "%1"` (plus `Directory\Background` with `%V`)

Because Pane opens files through `ShellExecuteW` (`ops.rs`), `.torrent`
files and magnet links opened *from inside Pane* now route to Diffract
natively, and the folder verb appears in shell context menus.

**Future Pane-side patch (one menu item, for whoever touches Pane
next — keep it in sync with this section):** add a “Download with
Diffract…” command that spawns
`diffract.exe --add <clipboard-or-url> --folder <current-folder>`
(or, with no URL: `diffract.exe --folder <current-folder>`), using
Pane's existing `ops::open_in_shell`-style spawning. Diffract accepts
`--tab <path>` as an alias of `--folder` for exactly this forwarding
pattern, mirroring Pane's own `--tab` argument.

---

## Feature parity vs Free Download Manager

Honest matrix. **Implemented** = works today; **Partial** = UI/setting
exists but behaviour is limited; **Roadmap** = not yet (tracked here).

| FDM feature | Diffract | Notes |
| --- | --- | --- |
| HTTP/HTTPS multi-connection segmented downloads | ✅ Implemented | Byte-range chunks, work-stealing, mirror failover |
| Resume (pause/restart/app restart) | ✅ Implemented | Persisted chunk map in `downloads.json` + `.part` file; kill-resume verified |
| FTP downloads | ✅ Implemented | Passive, REST resume, retries/mirror failover |
| BitTorrent (.torrent, file selection, seeding, ratios/time limits) | ✅ Implemented | HTTP+UDP trackers, rarest-first, SHA-1 piece verify, incoming+outgoing peers, listen port. Right-click ▸ Torrent mode: Normal / **Upload only** (never requests pieces) / **Download only** (never serves pieces, finishes instead of seeding) — live-switchable, persisted per download |
| Magnet links | ✅ Implemented | BEP 9 `ut_metadata` fetch; resolved metadata is cached as a real `.torrent` in the data dir |
| DHT / LSD / PEX / uTP / PE | 🚧 Roadmap | Setting stored; magnet links currently need tracker-returned peers |
| HLS/M3U8 stream downloads | ✅ Implemented | Master→variant pick, concurrent segments, `.dfparts` resume, concat, **AES-128 decryption** (`EXT-X-KEY` fetch, explicit or media-sequence IVs, key rotation, `METHOD=NONE`); unsupported methods fail with a clear error |
| M3U playlists & batch URL import | ✅ Implemented | Batch tab + Import tab (.txt/.m3u/.metalink) |
| Metalink (.metalink/.meta4) | ✅ Implemented | Mirrors + checksums parsed; import tab |
| Site explorer (grab files from a page) | ✅ Implemented | Link extraction, extension filter, multi-select |
| Add dialog: filename/folder/category/tags/comment/mirrors/auth/UA/referer/cookies/headers/checksum/connections/priority | ✅ Implemented | Advanced section mirrors FDM's fields; Probe button |
| Global & per-download speed limits | ✅ Implemented | Live-adjustable per item (context menu) plus a **Speed limiter** dialog opened from the status-bar limit chip (download/upload presets or custom rates, applied immediately and persisted) |
| Simultaneous downloads + connections-per-download caps | ✅ Implemented | Engine queue is priority-aware |
| Scheduler (weekly timetable: normal/pause/limit per hour) | ✅ Implemented | Auto-pauses and resumes only what it paused |
| Categories (auto by extension, folder routing, colours) | ✅ Implemented | Settings ▸ Categories manager |
| Tags, search, filters, sorting, grouping by category | ✅ Implemented | Sidebar + header sort (name/size/progress/downloaded/speed/ETA/status/date/category) + search box (`Ctrl+F` focuses, clear button) |
| Bottom panel: General / Statistics / Resources / Files / Log | ✅ Implemented | Speed graph canvas, mirror/peer/trackers, torrent file toggles, per-item log |
| Browser integration (capture Chrome/Edge/Firefox downloads) | ✅ Implemented | Localhost bridge + shipped MV3 extension; **capture rules** (website/size/type → folder/category/limits) gate automatic captures; clipboard monitor with prompt toast |
| Site-video downloads (YouTube/Vimeo/Twitch/social) | ✅ Implemented | Via external `yt-dlp.exe` when installed (PATH / beside exe / `DIFFRACT_YTDLP`); auto-classifies known sites, `--yt-dlp` forces any URL; resume reuses yt-dlp's `.part` |
| Clipboard URL monitoring | ✅ Implemented | Setting-gated; toast with Add action or direct dialog |
| System tray icon with progress + speed; close-to-tray | ✅ Implemented | Hand-drawn Win32 tray icon (gradient tile, progress bar, completion check), popup menu. Close behaviour (General settings): *Only while downloading* (default — hides to the tray/notification overflow if a download is active or queued, exits when idle), *Always hide to tray*, *Always exit*; tray ▸ Exit always quits for real |
| Notifications on completion | ✅ Implemented | Windows toast (+ optional MessageBeep chime) |
| Startup with Windows | ✅ Implemented | HKCU Run key, reversible |
| Extension/file associations | ✅ Implemented | `magnet:`, `.torrent`, folder verbs (`--register`) |
| MP3/MP4 converters | ✅ Implemented (ffmpeg) | Runs after completion when enabled; ffmpeg is located on PATH / beside the exe / in FDM's folder |
| Export/import settings; download list persistence | ✅ Implemented | JSON in data dir; Settings ▸ Advanced |
| Checksum verification (MD5/SHA-1/SHA-256) | ✅ Implemented | On completion and on demand |
| Drag & drop links/files/torrents/folders onto the window | ✅ Implemented | |
| Command-line automation (`download`, `resume`, `list`, `probe`, …) | ✅ Implemented | See CLI reference |
| Themes (system/dark/light), zoom, compact view, column picker, reduced motion | ✅ Implemented | Settings ▸ Interface: presets (System/Dark/Light/Midnight/Ocean/Forest/Sunset) + **Custom** theme (accent + background colour swatches or exact hex; panels/text derived from the background), **font family** (Segoe UI/Calibri/Arial/Verdana/Tahoma/Georgia), **font size** (90–140%, independent of zoom), **sidebar mode** (Full / Compact icons-only / Hidden; header button cycles) with **drag-resizable widths** — drag the divider beside the vertical tabs (sidebar in the main window, nav column in Settings); widths persist. The Iced theme follows the setting live (inputs/**slim themed scrollbars**/checkboxes included); ≥12px labels, ≥4.5:1 dim/faint contrast, integer-snapped font sizes for crisp glyphs. **Settings previews live**: changing preset/custom colours, font, font size or zoom repaints the whole window immediately; cancelling Settings rolls the preview back. The **native Windows title bar follows the active (or previewed) theme** via DWM (dark-mode flag + caption/text/border colours, seamless with the in-app header). **Window size** restores on next launch; the **bottom details panel** is drag-resizable from its top edge and its height persists |
| Dialogues | ✅ Implemented | All modals are **draggable** by their grip strip and clamp to the window; clicking the dimmed backdrop never dismisses Settings/Add (simple confirmations still close that way; Esc/✕ always work). The Add dialog body scrolls when Advanced options are expanded or the window is small, and URL mode has a **Paste** button; its primary action reads “Download now” or “Add to list” to match Start-immediately. **Toasts** are bottom-right cards with kind-specific icons (success/info/warn/error), an action button and dismiss, placed clear of header/list columns. Context menu: Open file (double-click a row too), Open file location / in Pane, Copy link/path, Rename, Priority, Speed limit, Torrent mode, Category, Verify checksum, Properties, Delete… and Remove from list; the menu clamps inside the window and scrolls if taller than a small window. Text fields (Add-dialog editors/inputs, search box) support **right-click Paste/Copy/Cut** as well as Ctrl+V; starting a download empties the Add form so previous links aren't re-offered. The Add dialog's URL input **auto-pastes**: with the URL tab open and the field empty, a fresh link appearing on the clipboard is filled in automatically (never overwriting typed text, never re-filling a link it already filled or that was just submitted). Categories show their icon in their colour (sidebar, both full and compact modes; the CATEGORIES header has a quick “+” to the Categories settings); the sidebar starts below the list-header band so rows line up, and Name gets the widest column. List header labels align exactly with row cells; progress bars are rounded pills; status is a tinted pill; long names/errors ellipsize. Search has a clear button |
| Multi-language UI | 🚧 Roadmap | Language setting is stored; UI strings are English-only for now |
| Automatic update checks | ✅ Implemented (opt-in URL) | General toggle + Advanced ▸ update-check URL returning `{"version":"x.y.z"}`; checked at startup, newer versions announced by toast. No URL is configured by default (never phones home unconfigured) |
| YouTube / social-site video extraction | ✅ Implemented (yt-dlp) | See “Site-video downloads” above; success follows the installed yt-dlp/network (some sites need cookies) |
| FDM plugin system / JavaScript rules | ⚠️ Partial | Capture rules cover the common “grab downloads from this site, of this size, into that folder” case declaratively; no JS plugin API |
| Portable mode | ✅ Implemented | `DIFFRACT_HOME` env var (or `.diffract` beside the exe when `%LOCALAPPDATA%` is unset) |

### Keyboard shortcuts

`Ctrl+N` Add · `Ctrl+F` focus search · `Ctrl+,` Settings · `Ctrl+A` select
visible · `Ctrl+C` copy links · `Ctrl+Q` quit · `Ctrl+Shift+C` copy file
paths · `Ctrl+P`/`Ctrl+R` pause/resume selection · `Del` delete · `F2`
rename · `Enter` open · `Esc` close menu/dialog or clear selection ·
double-click a row opens the file. Click the status-bar limit chip for the
Speed limiter dialog; drag the sidebar/settings divider or the top edge of
the bottom details panel to resize (sizes persist).
(Ctrl/Shift-click = multi/range select.)

---

## Architecture

```
src/
  main.rs        CLI parsing, single-instance forwarding, GUI boot (tokio runtime + engine + bridge + tray)
  app.rs         Iced state & update: tick (16ms busy / 120ms idle), engine-event drain,
                 scheduler, clipboard monitor, tray/bridge publishing, all dialog logic
  ui/mod.rs      Main layout: header, sidebar, animated list, bottom panel, status bar, overlays
  ui/dialogs.rs  Add modal (URL/Torrent/Batch/Site/Import), Settings pages, scheduler grid,
                 categories editor, rename/delete/about modals, context menu, toasts
  ui/graph.rs    Canvas speed graph (smooth curves + pulsing live head)
  engine/mod.rs  Engine loop (priority queue), leaky-bucket limiters (global + live per-item), HTTP client
  engine/http.rs Segmented range downloader (probe HEAD→ranged GET, chunk workers, mirror failover)
  engine/ftp.rs  Passive FTP with REST resume
  engine/hls.rs  M3U8 master/variant resolution, segment concurrency, concat
  engine/parse.rs M3U/M3U8/Metalink/HTML-link parsers
  engine/torrent.rs Bencode, HTTP+UDP trackers, peer wire protocol, BEP 9 metadata, seeding
  engine/ytdlp.rs  yt-dlp subprocess runner (site video; progress-template parsing, cookie file, resume via yt-dlp `.part`)
  model.rs       DownloadItem/persisted state, EngineCmd/EngineEvent
  settings.rs    Settings + downloads.json persistence, scheduler cells, categories
  bridge.rs      127.0.0.1 HTTP bridge + sync client helpers (single-instance, CLI)
  platform.rs    Pane discovery/invocation, ShellExecute, HKCU registry (associations, Run key), ffmpeg lookup, toasts
  tray.rs        Hand-rolled Win32 tray (own message-pump thread, GDI-drawn live icon, popup menu)
  icons.rs       Inline SVG stroke icon set (no emoji/PUA glyphs anywhere)
  theme.rs       Palette (dark/light), widget styles, Fluent easing helpers
  add.rs         AddRequest → DownloadItem conversion (shared by GUI/CLI/bridge)
  cli.rs         Headless download/resume/list/probe implementations
  util.rs        Formatting, filename guessing/sanitizing, rate parsing, file kinds
```

Threading model: the Iced (winit) main thread owns the UI state and
polls std-mpsc channels on its tick; a 4-worker tokio runtime hosts the
engine loop, per-download workers, the bridge server, and reporter
tasks; the tray runs on its own Win32 message-pump thread and talks
back through an mpsc channel. Downloads persist continuously
(pause-safe chunk maps) and are saved debounced (8s; progress-only saves lag a few seconds by design) plus on every
structural change.

Animation system (the “much smoother” part): row entrance
slide/fade with per-row stagger, exponential-approach smoothing of
progress bars and speeds (frame-rate independent), hover fills,
modal scale-in + backdrop fade, settings page transitions, toast
slide-in/out, a canvas speed graph with a pulsing head — all on
Fluent-style easing (`cubic-bezier(0.2, 0, 0, 1)` family), and all
instantly disabled when *Reduce motion* is on or Windows client-area
animations are off.

2026-12 overhaul fixes behind the “jagged / barely works” reports:
segmented downloads now publish live byte counters (the snapshot was
only synced at start/end, so progress sat at 0% then jumped to
100%); speed sampling uses a fixed 250ms window instead of per-tick
deltas (which spiked between every engine report); the rate limiter
reserves bounded-horizon sub-steps and HTTP writes in 32KiB
pay-and-write steps (throttled downloads no longer stall at 0
bytes); SVG icon handles and the brand image are cached instead of
re-parsed/re-decoded every frame; full-window mouse-move events are
quantised to 4px so hovering doesn't rebuild the whole view per
pixel; and `exit_on_close_request: false` finally makes
`window::close_requests()` fire so close-to-tray works. Settings
loading is per-field (`#[serde(default)]`) — an older/newer
`settings.json` no longer resets everything, and `downloads.json`
recovers per-item instead of all-or-nothing. Large lists (>120 rows, ungrouped) render through a windowed slice driven by the scroll offset (measured: 300-row idle CPU 1.17s → 0.27s per 10s in debug), the idle/hidden tick backs off to 250–500ms, and per-tick caches avoid cloning item ids. Right-clicking empty list space opens the background menu (Add / Pause all / Resume all / Settings…); Ctrl+Q quits for real.

2026-12 polish pass: the native Windows title bar now follows the app
theme (DWM immersive dark mode + caption/text/border colours, updated
live during Settings preview); window size and bottom-panel height are
persisted; the bottom details panel has a draggable top edge; the
sidebar/settings divider no longer renders as a glaring white bar (the
old `alpha()` call replaced an already-translucent border's alpha and
produced a 7px white strip); default Iced scrollbars were replaced by
slim themed rails everywhere; list headers align with row cells and use plain clickable labels
(no full-width hover pill), column widths/row heights scale with
zoom + font size so headers and status pills never clip, rows use
rounded progress pills and tinted status pills with long text
ellipsized, and the empty state was redesigned. Rows no longer repeat
the speed under the filename; the right side shows Progress, Done /
Total, Speed, Time left and Status plus an inline pause/resume (or
open) button. Detail-panel values are single-line/ellipsized so long
URLs/magnets never overflow into the neighbouring column, and row
content is vertically centred inside its highlight bar; toasts moved to the
bottom-right with typed icons; the status-bar speed-limit chip opens a
live Speed limiter dialog (download/upload presets, custom rates); the
search box has a clear button and `Ctrl+F` focus, `Ctrl+,` opens
Settings, and the Add dialog/Paste button/checkboxes/scheduler grid
were polished (at narrow widths header actions collapse to icons, the
search field/status-bar extras adapt, the scheduler grid scales and the
Settings nav scrolls); Statistics tiles wrap inside a scrollable tab;
malformed `settings.json` is backed up to `.json.bak`
before defaults are written; and HLS gained AES-128-CBC decryption with
key fetching, key rotation, explicit or media-sequence IVs, and
PKCS#7 unpadding.

---

## Known limitations (current build)

- **DHT/LSD/PEX/uTP/encryption are not implemented.** Trackerless
  magnets with no reachable peers will fail with a clear error.
  Incoming peer connections *are* accepted on the listen port.
- **FTP** is a single-stream passive client (no segmented parallel FTP,
  no FTPS explicit-TLS).
- **HLS** decrypts `AES-128` segments, but `SAMPLE-AES` / DRM
  encryptions are not supported (the download fails with a clear
  message), and fMP4 `EXT-X-MAP` init-segment stitching is not
  implemented (segments are concatenated as downloaded).
- **Localization** is settings-only for now (see matrix). Update
  checks work when an update URL is configured (Advanced settings);
  no endpoint ships by default.
- **Site video** needs an installed `yt-dlp.exe` and follows its
  rules: some sites require cookies/logins, and extraction quality
  varies with the yt-dlp version. Without yt-dlp, known-site URLs
  fall back to plain HTTP (which cannot download the actual media).
- **Capture-rule size gates** are exact when the browser reports a
  size or the bridge probe succeeds; unknown sizes pass the gate
  (a failed probe must never lose a download), so a min-size rule
  can occasionally catch a small file whose size nobody could
  determine up front.
- Bridge port changes require a restart; the bridge binds at launch.
- Resume of a segmented download trusts the persisted chunk map +
  `.part` file pair — if a user truncates/edits the `.part` file by
  hand, force a *Re-download* (context menu) instead.
- Torrent boundary pieces (spanning selected + deselected files) are
  accepted on in-session block completeness; after a restart they are
  re-fetched (hash re-check cannot cover the deselected bytes).

## Credits

- Original FDM-behaviour reference: Free Download Manager 6
  (`%LOCALAPPDATA%\Softdeluxe\Free Download Manager`, Qt/QML build) —
  studied for workflow parity only; no FDM code or assets are used,
  except that its bundled `ffmpeg.exe` is *detected* (not copied) for
  the optional converters.
- Brand artwork: the supplied Diffract icon pack
  (`Diffract-Windows-Icons.zip` → `assets/icons/`).
- Pane integration targets the sibling project
  `S:\Personal Code\Pane` (Rust + Slint) at its stable CLI/shell seams.
