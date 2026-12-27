//! Tray application: hidden message window, tray icon, quick menu and its
//! hotkey, screenshots (full screen / region) and recording.

use super::capture::{self, Capture, CaptureOptions};
use super::display::{self, Monitor};
use super::overlay::{self, Border};
use super::record::{self, RecordConfig, RecordResult, Recorder};
use super::{cursor, gpu, menu, util};
use hdrsnap_core::encoders::Container;
use hdrsnap_core::hotkey;
use hdrsnap_core::imageio::{self, RgbImage};
use hdrsnap_core::settings::Settings;
use hdrsnap_core::tonemap::{HdrParams, ToneMapMode};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const MAIN_CLASS: PCWSTR = w!("HDRSnapMessageWindow");

pub const STOP_FOR_UPDATE: u32 = WM_APP + 7;
const WM_UPDATE_FOUND: u32 = WM_APP + 8;
static FOUND: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
const TIMER_UPDATE: usize = 4;
const WM_TRAY: u32 = WM_APP + 1;
const WM_READY: u32 = WM_APP + 4;
type Ready = (Settings, PathBuf, String, bool, Result<Capture, String>);
const WM_CAPTURE_DONE: u32 = WM_APP + 2;
const WM_RECORD_DONE: u32 = WM_APP + 3;
const NIN_BALLOONUSERCLICK: u32 = WM_USER + 5;
const TRAY_ID: u32 = 1;
const TIMER_TRAY_RETRY: usize = 1;
const TIMER_HOTKEY_RESUME: usize = 2;
const TIMER_REC_TIP: usize = 3;

const HK_MENU: i32 = 1;
const WM_MENU: u32 = WM_APP + 9;

/// Messages other HDRSnap processes (settings window, a second launch) send.
pub const MSG_RELOAD: PCWSTR = w!("HDRSnap.Reload");
pub const MSG_SUSPEND_HOTKEYS: PCWSTR = w!("HDRSnap.SuspendHotkeys");
pub const MSG_OPEN_SETTINGS: PCWSTR = w!("HDRSnap.OpenSettings");
pub const MSG_OPEN_MENU: PCWSTR = w!("HDRSnap.OpenMenu");

static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);
static TRAY_TRIES: AtomicU32 = AtomicU32::new(0);
static MSG_IDS: [AtomicU32; 4] = [const { AtomicU32::new(0) }; 4];

struct Recording {
    rec: Recorder,
    _border: Option<Border>,
}

struct App {
    exe: PathBuf,
    exe_dir: PathBuf,
    settings: Settings,
    hwnd: HWND,
    tray_icon: HICON,
    busy: Arc<AtomicBool>,
    in_overlay: bool,
    last_file: Option<PathBuf>,
    /// App in use when the menu opened. Files are named after it.
    capture_app: String,
    recording: Option<Recording>,
    indicator: Option<super::indicator::Indicator>,
    starting_record: bool,
    hotkeys_suspended: bool,
    notified_version: Option<String>,
    update_balloon: bool,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// Borrow app state briefly. Never call anything that pumps messages
/// (MessageBox, the menu, the overlay...) inside the closure.
fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> R {
    APP.with(|a| f(a.borrow_mut().as_mut().expect("app not initialised")))
}

struct Outcome {
    path: Option<PathBuf>,
    error: Option<String>,
    clipboard: Option<RgbImage>,
    summary: String,
}

// ---------------------------------------------------------------------------

pub fn run() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
    }
    let exe_dir = util::exe_dir();
    let args: Vec<String> = std::env::args().collect();
    let has = |a: &str| args.iter().any(|x| x == a);

    // Settings window / setup wizard run as a separate short-lived process
    // so the tray app itself stays tiny.
    if has("--settings") || has("--setup") || has("--page=updates") {
        crate::ui::run(&exe_dir, has("--setup"));
        return;
    }

    util::log_init(&exe_dir.join("hdrsnap.log"));
    std::panic::set_hook(Box::new(|info| log!("PANIC: {info}")));

    if has("--selftest-gpu") {
        let r = gpu::selftest();
        let text = match &r {
            Ok(t) => format!("GPU tone mapping self test passed.\n\n{t}"),
            Err(e) => format!("GPU tone mapping self test FAILED.\n\n{e}"),
        };
        log!("selftest: {}", text.replace('\n', " "));
        unsafe {
            MessageBoxW(None, &HSTRING::from(text), w!("HDRSnap"), MB_OK);
        }
        return;
    }

    let _activity = if has("--capture") || args.iter().any(|arg| arg.starts_with("--record=")) {
        match std::env::current_exe().and_then(|path| super::install::capture_lock(&path)) {
            Ok(lock) => Some(lock),
            Err(e) => {
                log!("Cannot lock app for capture: {e}");
                return;
            }
        }
    } else {
        None
    };

    // `HDRSnap.exe --capture`: one full screen shot with current settings.
    if has("--capture") {
        let (settings, _) = Settings::load(&exe_dir);
        let r = capture_screens(&settings, false).and_then(|c| save_capture(&settings, &exe_dir, &util::active_app(), c));
        match r {
            Ok(o) => log!("--capture: {}", o.path.map(|p| p.display().to_string()).unwrap_or_default()),
            Err(e) => log!("--capture failed: {e}"),
        }
        return;
    }

    // `HDRSnap.exe --record=<seconds>`: record the primary monitor (or the one
    // set in Settings) for that long with current settings, then exit.
    if let Some(secs) = std::env::args().find_map(|a| a.strip_prefix("--record=").and_then(|v| v.parse::<f64>().ok())) {
        let (settings, _) = Settings::load(&exe_dir);
        match record_for(&settings, &exe_dir, Duration::from_secs_f64(secs.clamp(0.5, 3600.0))) {
            Ok(p) => log!("--record: {p}"),
            Err(e) => log!("--record failed: {e}"),
        }
        return;
    }

    unsafe {
        let mutex = CreateMutexW(None, false, w!("Local\\HDRSnap.SingleInstance"));
        if GetLastError() == ERROR_ALREADY_EXISTS {
            // Already running: open its menu or settings instead of a second tray icon.
            if let Ok(h) = FindWindowW(MAIN_CLASS, None) {
                // Pass on this process's right to bring a window to the front.
                let _ = AllowSetForegroundWindow(ASFW_ANY);
                let msg = if has("--menu") { MSG_OPEN_MENU } else { MSG_OPEN_SETTINGS };
                let _ = PostMessageW(Some(h), RegisterWindowMessageW(msg), WPARAM(0), LPARAM(0));
            }
            return;
        }
        std::mem::forget(mutex);
    }

    if let Some(id) = args.iter().find_map(|s| s.strip_prefix("--updated-from=")) {
        super::install::cleanup(&exe_dir, id);
    }
    log!("---- HDRSnap {VERSION} starting from {}", exe_dir.display());
    let (mut settings, err) = Settings::load(&exe_dir);
    let loaded = settings.clone();
    if let Some(e) = &err {
        log!("{e}");
    }
    if settings.start_with_windows && util::autostart_disabled_by_windows() {
        // Switched off in Task Manager / Settings > Apps > Startup: show that.
        log!("start with Windows was disabled in Windows' Startup apps");
        settings.start_with_windows = false;
    }
    if err.is_none() {
        match settings.save_changes(&exe_dir, &loaded) {
            Ok(saved) => settings = saved,
            Err(e) => log!("could not write settings.json: {e}"),
        }
    }
    log_displays();

    let hwnd = match unsafe { create_window() } {
        Ok(h) => h,
        Err(e) => {
            log!("CreateWindow failed: {e}");
            return;
        }
    };
    let first_run = !settings.setup_completed;
    APP.with(|a| {
        *a.borrow_mut() = Some(App {
            exe: std::env::current_exe().unwrap_or_default(),
            exe_dir,
            settings,
            hwnd,
            tray_icon: unsafe { load_icon(2) },
            busy: Arc::new(AtomicBool::new(false)),
            in_overlay: false,
            last_file: None,
            capture_app: String::new(),
            recording: None,
            indicator: None,
            starting_record: false,
            hotkeys_suspended: false,
            notified_version: None,
            update_balloon: false,
        })
    });

    apply_shell_entries(false);
    ensure_tray_icon(hwnd);
    set_update_timer(hwnd);
    register_hotkeys(true);
    if let Some(e) = err {
        balloon("Settings problem", &e);
    }
    if first_run {
        launch_ui("--setup");
    } else if has("--menu") {
        open_menu(hwnd);
    }
    let exe_dir = with_app(|a| a.exe_dir.clone());
    if let Some(ff) = record::ffmpeg_path(&exe_dir) {
        let w = display::enumerate().map(|m| m.iter().map(|m| m.width().max(0) as u32).max().unwrap_or(1920)).unwrap_or(1920);
        record::warm_up_probes(ff, w);
    }

    unsafe {
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    log!("exit");
}

unsafe fn create_window() -> windows::core::Result<HWND> {
    unsafe {
        let hinst = GetModuleHandleW(None)?;
        let wc = WNDCLASSW { lpfnWndProc: Some(wndproc), hInstance: hinst.into(), lpszClassName: MAIN_CLASS, ..Default::default() };
        RegisterClassW(&wc);
        TASKBAR_CREATED.store(RegisterWindowMessageW(w!("TaskbarCreated")), Ordering::Relaxed);
        for (i, name) in [MSG_RELOAD, MSG_SUSPEND_HOTKEYS, MSG_OPEN_SETTINGS, MSG_OPEN_MENU].iter().enumerate() {
            MSG_IDS[i].store(RegisterWindowMessageW(*name), Ordering::Relaxed);
        }
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            MAIN_CLASS,
            w!("HDRSnap"),
            WS_OVERLAPPED,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(hinst.into()),
            None,
        )?;
        // Let the (same user, same integrity) settings process reach us.
        for id in &MSG_IDS {
            let _ = ChangeWindowMessageFilterEx(hwnd, id.load(Ordering::Relaxed), MSGFLT_ALLOW, None);
        }
        Ok(hwnd)
    }
}

unsafe fn load_icon(id: u16) -> HICON {
    unsafe {
        let hinst = GetModuleHandleW(None).ok();
        let cx = GetSystemMetrics(SM_CXSMICON);
        let cy = GetSystemMetrics(SM_CYSMICON);
        match LoadImageW(hinst.map(Into::into), PCWSTR(id as usize as _), IMAGE_ICON, cx, cy, LR_DEFAULTCOLOR) {
            Ok(h) => HICON(h.0),
            Err(_) => LoadIconW(None, IDI_APPLICATION).unwrap_or_default(),
        }
    }
}

fn set_update_timer(hwnd: HWND) {
    unsafe {
        let _ = KillTimer(Some(hwnd), TIMER_UPDATE);
        if with_app(|a| a.settings.check_updates) {
            SetTimer(Some(hwnd), TIMER_UPDATE, 60_000, None);
        }
    }
}

fn check_for_update(hwnd: HWND) {
    if !with_app(|a| a.settings.check_updates) {
        return;
    }
    unsafe {
        SetTimer(Some(hwnd), TIMER_UPDATE, 6 * 60 * 60 * 1000, None);
    }
    let raw = hwnd.0 as isize;
    std::thread::spawn(move || match super::update::check() {
        Ok(Some(release)) => {
            *FOUND.lock().unwrap() = Some(release.version);
            unsafe {
                let _ = PostMessageW(Some(HWND(raw as _)), WM_UPDATE_FOUND, WPARAM(0), LPARAM(0));
            }
        }
        Ok(None) => {}
        Err(e) => log!("Automatic update check: {e}"),
    });
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            STOP_FOR_UPDATE => {
                let idle = with_app(|a| !a.in_overlay && !a.starting_record && a.recording.is_none() && !a.busy.load(Ordering::Acquire));
                if !idle {
                    return LRESULT(1);
                }
                if DestroyWindow(hwnd).is_ok() {
                    LRESULT(2)
                } else {
                    LRESULT(0)
                }
            }
            WM_UPDATE_FOUND => {
                let Some(version) = FOUND.lock().unwrap().take() else { return LRESULT(0) };
                if with_app(|a| a.settings.check_updates && a.notified_version.as_ref() != Some(&version)) {
                    log!("HDRSnap {version} is available");
                    if with_app(|a| a.settings.show_notification) {
                        balloon("HDRSnap update available", &format!("Version {version} is ready. Open Settings > About to install."));
                        with_app(|a| {
                            a.notified_version = Some(version);
                            a.update_balloon = true;
                        });
                    }
                }
                LRESULT(0)
            }
            WM_HOTKEY => {
                if wp.0 as i32 == HK_MENU {
                    menu_hotkey(hwnd);
                }
                LRESULT(0)
            }
            WM_MENU => {
                menu_action(hwnd, wp.0, lp.0 != 0);
                LRESULT(0)
            }
            WM_TRAY => {
                match lp.0 as u32 {
                    WM_LBUTTONUP => {
                        if with_app(|a| a.recording.is_some()) {
                            stop_recording();
                        }
                    }
                    WM_RBUTTONUP | WM_CONTEXTMENU => open_menu(hwnd),
                    WM_LBUTTONDBLCLK => {
                        if with_app(|a| a.recording.is_none()) {
                            launch_ui("--settings");
                        }
                    }
                    NIN_BALLOONUSERCLICK => {
                        if with_app(|a| a.update_balloon) {
                            launch_ui("--page=updates");
                        } else if let Some(p) = with_app(|a| a.last_file.clone()) {
                            shell_open(&p);
                        }
                    }
                    _ => {}
                }
                LRESULT(0)
            }
            WM_READY => {
                let (s, dir, app, region, cap) = *Box::from_raw(lp.0 as *mut Ready);
                select_and_save(s, dir, app, region, cap);
                LRESULT(0)
            }
            WM_CAPTURE_DONE => {
                let out = Box::from_raw(lp.0 as *mut Outcome);
                finish_capture(*out);
                with_app(|a| a.busy.store(false, Ordering::Release));
                LRESULT(0)
            }
            WM_RECORD_DONE => {
                let r = Box::from_raw(lp.0 as *mut Result<RecordResult, String>);
                finish_recording(*r);
                LRESULT(0)
            }
            WM_TIMER => {
                match wp.0 {
                    TIMER_TRAY_RETRY => {
                        if add_tray_icon() || TRAY_TRIES.fetch_add(1, Ordering::Relaxed) > 60 {
                            let _ = KillTimer(Some(hwnd), TIMER_TRAY_RETRY);
                        }
                    }
                    TIMER_HOTKEY_RESUME => {
                        let _ = KillTimer(Some(hwnd), TIMER_HOTKEY_RESUME);
                        with_app(|a| a.hotkeys_suspended = false);
                        register_hotkeys(false);
                    }
                    TIMER_UPDATE => check_for_update(hwnd),
                    TIMER_REC_TIP => update_record_tooltip(),
                    _ => {}
                }
                LRESULT(0)
            }
            WM_DESTROY => {
                if let Some(r) = with_app(|a| a.recording.take()) {
                    // let ffmpeg finish the file (GIF palette pass included)
                    r.rec.stop_and_wait(std::time::Duration::from_secs(60));
                }
                remove_tray_icon();
                PostQuitMessage(0);
                LRESULT(0)
            }
            m if m != 0 && m == TASKBAR_CREATED.load(Ordering::Relaxed) => {
                ensure_tray_icon(hwnd);
                LRESULT(0)
            }
            m if m != 0 && m == MSG_IDS[0].load(Ordering::Relaxed) => {
                reload_settings();
                LRESULT(0)
            }
            m if m != 0 && m == MSG_IDS[1].load(Ordering::Relaxed) => {
                if wp.0 != 0 {
                    // The settings window is recording a new hotkey: release
                    // ours so the key press reaches it. Auto-resume as a safety net.
                    with_app(|a| a.hotkeys_suspended = true);
                    unregister_hotkeys();
                    SetTimer(Some(hwnd), TIMER_HOTKEY_RESUME, 60_000, None);
                } else {
                    let _ = KillTimer(Some(hwnd), TIMER_HOTKEY_RESUME);
                    with_app(|a| a.hotkeys_suspended = false);
                    register_hotkeys(false);
                }
                LRESULT(0)
            }
            m if m != 0 && m == MSG_IDS[2].load(Ordering::Relaxed) => {
                launch_ui("--settings");
                LRESULT(0)
            }
            m if m != 0 && m == MSG_IDS[3].load(Ordering::Relaxed) => {
                open_menu(hwnd);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

// ---------------------------------------------------------------------------
// Tray

fn tray_data() -> NOTIFYICONDATAW {
    with_app(|a| NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: a.hwnd,
        uID: TRAY_ID,
        hIcon: a.tray_icon,
        ..Default::default()
    })
}

fn add_tray_icon() -> bool {
    let mut nid = tray_data();
    nid.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
    nid.uCallbackMessage = WM_TRAY;
    util::wide_fill(&mut nid.szTip, &format!("HDRSnap {VERSION}"));
    unsafe { Shell_NotifyIconW(NIM_ADD, &nid).as_bool() || Shell_NotifyIconW(NIM_MODIFY, &nid).as_bool() }
}

fn ensure_tray_icon(hwnd: HWND) {
    if !add_tray_icon() {
        log!("tray not ready, retrying");
        TRAY_TRIES.store(0, Ordering::Relaxed);
        unsafe {
            SetTimer(Some(hwnd), TIMER_TRAY_RETRY, 2000, None);
        }
    }
}

fn remove_tray_icon() {
    let nid = tray_data();
    unsafe {
        let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
    }
}

fn set_tray(tip: &str) {
    let mut nid = tray_data();
    nid.uFlags = NIF_ICON | NIF_TIP;
    util::wide_fill(&mut nid.szTip, tip);
    unsafe {
        let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
    }
}

fn balloon(title: &str, text: &str) {
    with_app(|a| a.update_balloon = false);
    let mut nid = tray_data();
    nid.uFlags = NIF_INFO;
    nid.dwInfoFlags = NIIF_INFO | NIIF_NOSOUND;
    util::wide_fill(&mut nid.szInfoTitle, title);
    util::wide_fill(&mut nid.szInfo, text);
    unsafe {
        let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
    }
}

fn hk_label(s: &str) -> String {
    hotkey::parse(s).map(hotkey::format).unwrap_or_default()
}

// ---------------------------------------------------------------------------
// Quick menu

fn menu_model() -> menu::Model {
    use hdrsnap_core::recording::Phase;
    let (s, phase, has_ffmpeg) = with_app(|a| {
        (a.settings.clone(), a.recording.as_ref().map(|r| r.rec.status.lock().unwrap().phase), record::ffmpeg_path(&a.exe_dir).is_some())
    });
    let theme = crate::ui::Theme::new(&s.palette);
    menu::Model {
        pal: theme.base,
        edge: theme.base.control_border,
        hotkey: hk_label(&s.hotkey_menu),
        mic: s.record_microphone,
        separate: s.audio_tracks == "separate",
        audio: if !has_ffmpeg {
            menu::Audio::NoFfmpeg
        } else if Container::from_setting(&s.video_format) == Container::Gif {
            menu::Audio::Gif
        } else if s.record_system_audio {
            menu::Audio::Ready
        } else {
            menu::Audio::MicOnly
        },
        rec: match phase {
            None => menu::Rec::Idle,
            Some(Phase::Starting) => menu::Rec::Starting,
            Some(Phase::Capturing(t)) => menu::Rec::Active(t.elapsed().as_secs()),
            Some(Phase::Finalizing) => menu::Rec::Saving,
        },
    }
}

/// Open the menu at the pointer: shortcut, tray icon or desktop menu.
fn open_menu(hwnd: HWND) {
    if with_app(|a| a.in_overlay) {
        return;
    }
    // Name files after the app in use, before the menu takes its place.
    let app = util::active_app();
    with_app(|a| a.capture_app = app);
    if let Err(e) = menu::open(hwnd, WM_MENU, menu_model(), cursor_point()) {
        log!("could not open the menu: {e}");
    }
}

/// The shortcut stops a recording, cancels a selection, or toggles the menu.
fn menu_hotkey(hwnd: HWND) {
    if with_app(|a| a.recording.is_some()) {
        menu::close(true);
        stop_recording();
    } else if with_app(|a| a.in_overlay) {
        overlay::cancel();
    } else if menu::is_open() {
        menu::close(true);
    } else {
        open_menu(hwnd);
    }
}

fn menu_action(hwnd: HWND, id: usize, enable_mic: bool) {
    use menu::Action::*;
    let Some(action) = menu::Action::from_id(id) else {
        if menu::is_open() {
            menu::update(menu_model());
        }
        return;
    };
    if matches!(action, ShotRegion | ShotScreen | RecRegion | RecScreen) {
        // Let the desktop redraw without the menu before anything is captured.
        for _ in 0..2 {
            let _ = unsafe { windows::Win32::Graphics::Dwm::DwmFlush() };
        }
    }
    match action {
        ShotRegion => screenshot(true),
        ShotScreen => screenshot(false),
        // The state can change between the click and this message.
        RecRegion | RecScreen if with_app(|a| a.recording.is_some()) => {}
        RecRegion => start_record(true),
        RecScreen => start_record(false),
        Stop => {
            if with_app(|a| a.recording.is_some()) {
                stop_recording();
            }
        }
        Mic => change_setting(|s| s.record_microphone = enable_mic),
        Mixed => change_setting(|s| s.audio_tracks = "mixed".into()),
        Separate => change_setting(|s| s.audio_tracks = "separate".into()),
        Pictures => open_dir(with_app(|a| util::screenshots_dir(&a.settings, &a.exe_dir))),
        Videos => open_dir(with_app(|a| util::recordings_dir(&a.settings, &a.exe_dir))),
        Settings => launch_ui("--settings"),
        Exit => unsafe {
            let _ = DestroyWindow(hwnd);
        },
    }
}

fn change_setting(edit: impl FnOnce(&mut Settings)) {
    let dir = with_app(|a| a.exe_dir.clone());
    let saved = Settings::update(&dir, |mut draft| {
        edit(&mut draft);
        Ok(draft)
    });
    match saved {
        Ok(next) => with_app(|a| {
            // Leave unrelated changes for MSG_RELOAD and its side effects.
            a.settings.record_microphone = next.record_microphone;
            a.settings.audio_tracks = next.audio_tracks;
        }),
        Err(e) => {
            log!("could not write settings.json: {e}");
            balloon("Settings problem", &e.to_string());
        }
    }
    menu::update(menu_model());
}

fn launch_ui(arg: &str) {
    let exe = with_app(|a| a.exe.clone());
    if let Err(e) = std::process::Command::new(exe).arg(arg).spawn() {
        log!("could not open settings: {e}");
    }
}

fn reload_settings() {
    let checks = with_app(|a| a.settings.check_updates);
    let (s, err) = with_app(|a| Settings::load(&a.exe_dir));
    if let Some(e) = err {
        balloon("Settings problem", &e);
        return;
    }
    let switched_on = with_app(|a| {
        let switched_on = s.start_with_windows && !a.settings.start_with_windows;
        if let Some(indicator) = &a.indicator {
            indicator.update(&s);
        }
        a.settings = s;
        switched_on
    });
    if checks != with_app(|a| a.settings.check_updates) {
        set_update_timer(with_app(|a| a.hwnd));
    }
    log!("settings reloaded");
    apply_shell_entries(switched_on);
    register_hotkeys(true);
    if menu::is_open() {
        menu::update(menu_model());
    }
}

fn unregister_hotkeys() {
    let hwnd = with_app(|a| a.hwnd);
    unsafe {
        let _ = UnregisterHotKey(Some(hwnd), HK_MENU);
    }
}

fn register_hotkeys(notify_failures: bool) {
    unregister_hotkeys();
    let (hwnd, s, suspended) = with_app(|a| (a.hwnd, a.settings.clone(), a.hotkeys_suspended));
    if suspended {
        return; // settings window is listening for a key combo
    }
    let text = s.hotkey_menu.trim();
    if text.is_empty() {
        return;
    }
    let Some(hk) = hotkey::parse(text) else {
        log!("could not parse hotkey '{text}'");
        balloon("Shortcut unavailable", &format!("\"{text}\" isn't a valid shortcut. Change it in Settings > Hotkeys."));
        return;
    };
    let name = hotkey::format(hk);
    match unsafe { RegisterHotKey(Some(hwnd), HK_MENU, HOT_KEY_MODIFIERS(hk.mods) | MOD_NOREPEAT, hk.vk) } {
        Ok(()) => log!("hotkey menu = {name}"),
        Err(e) => {
            log!("RegisterHotKey {name} failed: {e}");
            if notify_failures {
                balloon("Shortcut unavailable", &format!("Another app already uses {name}. Change it in Settings > Hotkeys."));
            }
        }
    }
}

/// Keep Windows' startup and desktop menu entries in line with the settings.
/// `user_choice`: the user just switched startup on (see util::set_autostart_with).
fn apply_shell_entries(user_choice: bool) {
    let (s, exe) = with_app(|a| (a.settings.clone(), a.exe.clone()));
    if !s.setup_completed {
        return; // the setup wizard asks first
    }
    if let Err(e) = util::set_autostart_with(s.start_with_windows, &exe, user_choice) {
        log!("autostart: {e}");
    }
    if let Err(e) = util::set_desktop_menu(s.desktop_menu, &exe) {
        log!("desktop menu: {e}");
    }
}

fn open_dir(dir: PathBuf) {
    let _ = std::fs::create_dir_all(&dir);
    shell_open(&dir);
}

fn shell_open(p: &Path) {
    unsafe {
        ShellExecuteW(None, w!("open"), &HSTRING::from(p.as_os_str()), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL);
    }
}

fn log_displays() {
    match display::enumerate() {
        Ok(ms) => {
            for m in &ms {
                log!("display: {}", m.describe());
            }
        }
        Err(e) => log!("display enumeration failed: {e}"),
    }
}

fn post_box_to<T>(hwnd_raw: isize, msg: u32, v: T) -> bool {
    let p = Box::into_raw(Box::new(v));
    unsafe {
        if PostMessageW(Some(HWND(hwnd_raw as _)), msg, WPARAM(0), LPARAM(p as isize)).is_err() {
            drop(Box::from_raw(p));
            return false;
        }
        true
    }
}

fn cursor_point() -> POINT {
    let mut pt = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut pt);
    }
    pt
}

fn monitor_at(ms: &[Monitor], pt: POINT) -> Option<&Monitor> {
    ms.iter().find(|m| pt.x >= m.rect.left && pt.x < m.rect.right && pt.y >= m.rect.top && pt.y < m.rect.bottom)
}

// ---------------------------------------------------------------------------
// Screenshots

fn hdr_params(s: &Settings) -> HdrParams {
    HdrParams {
        mode: if s.tonemap_mode == "clip" { ToneMapMode::Clip } else { ToneMapMode::Auto },
        knee: s.tonemap_knee,
        highlight_desaturation: s.highlight_desaturation,
        ..Default::default()
    }
}

/// Capture (and tone map) the monitors a screenshot needs. `all` = every
/// monitor (region selection); otherwise follows the full screen setting.
fn capture_screens(s: &Settings, all: bool) -> Result<Capture, String> {
    let monitors = display::enumerate().map_err(|e| format!("display enumeration: {e}"))?;
    if monitors.is_empty() {
        return Err("no displays found".into());
    }
    let selected: Vec<&Monitor> = if !all && s.fullscreen_target == "cursor_monitor" {
        monitor_at(&monitors, cursor_point()).map(|m| vec![m]).unwrap_or_else(|| monitors.iter().collect())
    } else {
        monitors.iter().collect()
    };
    let opts = CaptureOptions { force_gdi: s.capture_method == "gdi", keep_raw_hdr: s.save_raw_hdr_exr, params: hdr_params(s) };
    let mut cap = capture::capture_monitors(&selected, &opts).map_err(|e| format!("capture: {e}"))?;
    if s.include_cursor_screenshot {
        if let Some((pos, h)) = cursor::current() {
            if let Some(img) = cursor::render(h) {
                cursor::blend_into(&mut cap.image, cap.origin, pos, &img);
            }
        }
    }
    Ok(cap)
}

fn screenshot(region: bool) {
    let (s, exe_dir, app, busy, in_overlay) =
        with_app(|a| (a.settings.clone(), a.exe_dir.clone(), a.capture_app.clone(), a.busy.clone(), a.in_overlay));
    if in_overlay || busy.swap(true, Ordering::SeqCst) {
        return;
    }
    let hwnd = with_app(|a| a.hwnd.0 as isize);
    std::thread::spawn(move || {
        let t = Instant::now();
        let cap = std::panic::catch_unwind(|| capture_screens(&s, region)).unwrap_or_else(|_| Err("Screenshot worker failed".into()));
        log!("captured in {} ms", t.elapsed().as_millis());
        if !post_box_to(hwnd, WM_READY, (s, exe_dir, app, region, cap)) {
            busy.store(false, Ordering::Release);
        }
    });
}
fn select_and_save(s: Settings, exe_dir: PathBuf, app: String, region: bool, cap: Result<Capture, String>) {
    let busy = with_app(|a| a.busy.clone());
    let mut cap = match cap {
        Ok(c) => c,
        Err(e) => {
            busy.store(false, Ordering::Release);
            log!("capture failed: {e}");
            balloon("Screenshot failed", &e);
            return;
        }
    };
    if region {
        let rects: Vec<RECT> = display::enumerate().map(|m| m.iter().map(|m| m.rect).collect()).unwrap_or_default();
        with_app(|a| a.in_overlay = true);
        let sel = overlay::select_region(
            &cap.image,
            cap.origin,
            &rects,
            "Drag to select  ·  Shift: square  ·  Click a window  ·  Enter: whole monitor  ·  Esc: cancel",
            with_app(|a| a.recording.is_some()),
        );
        with_app(|a| a.in_overlay = false);
        let Some(r) = sel else {
            busy.store(false, Ordering::Release);
            return;
        };
        let (x, y) = ((r.left - cap.origin.0) as usize, (r.top - cap.origin.1) as usize);
        cap.image = cap.image.crop(x, y, (r.right - r.left) as usize, (r.bottom - r.top) as usize);
    }

    let hwnd_raw = with_app(|a| a.hwnd.0 as isize);
    std::thread::spawn(move || {
        let out = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| save_capture(&s, &exe_dir, &app, cap)))
            .unwrap_or_else(|_| Err("internal error while saving (see hdrsnap.log)".into()))
            .unwrap_or_else(|e| {
                log!("save failed: {e}");
                Outcome { path: None, error: Some(e), clipboard: None, summary: String::new() }
            });
        if !post_box_to(hwnd_raw, WM_CAPTURE_DONE, out) {
            busy.store(false, Ordering::Release);
        }
    });
}

fn save_capture(s: &Settings, exe_dir: &Path, app: &str, cap: Capture) -> Result<Outcome, String> {
    let t0 = Instant::now();
    let dir = util::screenshots_dir(s, exe_dir);
    std::fs::create_dir_all(&dir).map_err(|e| format!("create folder {}: {e}", dir.display()))?;
    let ext = if s.is_jpg() { "jpg" } else { "png" };
    let stem = unique_stem(&dir, &format!("{app}_{}", util::timestamp()), ext);
    let path = dir.join(format!("{stem}.{ext}"));
    let r = if s.is_jpg() {
        imageio::save_jpg(&cap.image, &path, s.jpg_quality as u8)
    } else {
        imageio::save_png(&cap.image, &path, s.png_level())
    };
    r.map_err(|e| format!("save {}: {e}", path.display()))?;

    let mut hdr_notes = Vec::new();
    for m in &cap.monitors {
        match &m.report {
            Some(r) => {
                log!(
                    "  {} via {} {} : hdr_pixels={:.3}% peak={:.2}x SDR white rolloff={} ({} ms)",
                    m.name,
                    m.method,
                    m.format,
                    r.hdr_pixel_fraction * 100.0,
                    r.source_peak,
                    r.rolloff_applied,
                    m.millis
                );
                hdr_notes.push(if r.rolloff_applied { "HDR highlights rolled off" } else { "HDR -> SDR" });
            }
            None => log!("  {} via {} {} ({} ms)", m.name, m.method, m.format, m.millis),
        }
        if let Some(raw) = &m.raw_hdr {
            if let capture::Pixels::Rgba16f(px) = &raw.pixels {
                let name: String = m.name.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
                let exr = dir.join(format!("{stem}_{name}_raw.exr"));
                if let Err(e) = imageio::save_exr_half(px, raw.width * 4, raw.width, raw.height, &exr) {
                    log!("save exr: {e}");
                }
            }
        }
    }
    log!("saved {} ({}x{}, {} ms)", path.display(), cap.image.width, cap.image.height, t0.elapsed().as_millis());
    let mut summary = format!("{}x{}", cap.image.width, cap.image.height);
    if let Some(n) = hdr_notes.iter().find(|n| n.contains("rolled")).or(hdr_notes.first()) {
        summary += &format!(" · {n}");
    }
    Ok(Outcome { path: Some(path), error: None, clipboard: if s.copy_to_clipboard { Some(cap.image) } else { None }, summary })
}

fn unique_stem(dir: &Path, base: &str, ext: &str) -> String {
    let mut stem = base.to_string();
    let mut i = 2;
    while dir.join(format!("{stem}.{ext}")).exists() {
        stem = format!("{base}_{i}");
        i += 1;
    }
    stem
}

fn finish_capture(out: Outcome) {
    let (hwnd, notify) = with_app(|a| {
        if out.path.is_some() {
            a.last_file = out.path.clone();
        }
        (a.hwnd, a.settings.show_notification)
    });
    if let Some(img) = &out.clipboard {
        if let Err(e) = util::copy_image_to_clipboard(hwnd, img) {
            log!("clipboard: {e}");
        }
    }
    if let Some(e) = &out.error {
        balloon("Screenshot failed", e);
    } else if notify {
        let name = out.path.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        balloon("Screenshot saved", &format!("{name}\n{}", out.summary));
    }
}

// ---------------------------------------------------------------------------
// Recording

fn start_record(region: bool) {
    let (s, exe_dir, app, in_overlay, starting) =
        with_app(|a| (a.settings.clone(), a.exe_dir.clone(), a.capture_app.clone(), a.in_overlay, a.starting_record));
    if in_overlay || starting || (region && with_app(|a| a.busy.load(Ordering::Acquire))) {
        return;
    }
    let Some(ffmpeg) = record::ffmpeg_path(&exe_dir) else {
        balloon("Recording needs FFmpeg", "Put ffmpeg.exe next to HDRSnap.exe (it ships in the release zip).");
        return;
    };
    let monitors = match display::enumerate() {
        Ok(m) if !m.is_empty() => m,
        _ => {
            balloon("Recording failed", "Could not list displays.");
            return;
        }
    };

    let (mon_idx, rect) = if region {
        let cap = match capture_screens(&s, true) {
            Ok(c) => c,
            Err(e) => {
                balloon("Recording failed", &e);
                return;
            }
        };
        let rects: Vec<RECT> = monitors.iter().map(|m| m.rect).collect();
        with_app(|a| a.in_overlay = true);
        let sel = overlay::select_region(
            &cap.image,
            cap.origin,
            &rects,
            "Select the area to record  ·  Shift: square  ·  Click a window  ·  Enter: whole monitor  ·  Esc: cancel",
            false,
        );
        with_app(|a| a.in_overlay = false);
        let Some(r) = sel else {
            return;
        };
        let center = POINT { x: (r.left + r.right) / 2, y: (r.top + r.bottom) / 2 };
        let idx = monitors.iter().position(|m| monitor_at(std::slice::from_ref(m), center).is_some()).unwrap_or(0);
        let m = &monitors[idx].rect;
        if r.left < m.left || r.top < m.top || r.right > m.right || r.bottom > m.bottom {
            balloon("Recording one monitor", "The selection crossed monitors, so it was trimmed to one monitor.");
        }
        (idx, r)
    } else {
        let idx = if s.record_target == "primary" {
            monitors.iter().position(|m| m.rect.left == 0 && m.rect.top == 0)
        } else {
            let pt = cursor_point();
            monitors.iter().position(|m| monitor_at(std::slice::from_ref(m), pt).is_some())
        }
        .unwrap_or(0);
        (idx, monitors[idx].rect)
    };
    let mon = &monitors[mon_idx];
    let rect = record::fit_region(rect, &mon.rect);

    let container = Container::from_setting(&s.video_format);
    let dir = util::recordings_dir(&s, &exe_dir);
    if let Err(e) = std::fs::create_dir_all(&dir) {
        balloon("Recording failed", &format!("Can't create {}: {e}", dir.display()));
        return;
    }
    let ext = container.ext();
    let stem = unique_stem(&dir, &format!("{app}_{}", util::timestamp()), ext);
    let output = dir.join(format!("{stem}.{ext}"));

    let show_border = s.show_record_border && rect != mon.rect;
    let hwnd_raw = with_app(|a| {
        a.starting_record = true;
        a.hwnd.0 as isize
    });
    let cfg = RecordConfig { device_name: mon.device_name.clone(), region: rect, settings: s, exe_dir, ffmpeg, output };
    let (rec, indicator) = record::start(
        cfg,
        mon.rect,
        Box::new(move |r| {
            post_box_to(hwnd_raw, WM_RECORD_DONE, r);
        }),
    );
    let border = if show_border { Border::show(rect) } else { None };
    with_app(|a| {
        a.starting_record = false;
        a.indicator = indicator;
        a.recording = Some(Recording { rec, _border: border });
    });
    set_tray("Starting recording...");
    unsafe {
        SetTimer(Some(with_app(|a| a.hwnd)), TIMER_REC_TIP, 1000, None);
    }
}

/// Command-line recording (`--record=<seconds>`), no tray / border.
fn record_for(s: &Settings, exe_dir: &Path, dur: Duration) -> Result<String, String> {
    let ffmpeg = record::ffmpeg_path(exe_dir).ok_or("ffmpeg.exe not found next to HDRSnap.exe")?;
    let monitors = display::enumerate().map_err(|e| format!("displays: {e}"))?;
    let idx = if s.record_target == "primary" {
        monitors.iter().position(|m| m.rect.left == 0 && m.rect.top == 0)
    } else {
        monitors.iter().position(|m| monitor_at(std::slice::from_ref(m), cursor_point()).is_some())
    }
    .unwrap_or(0);
    let mon = monitors.get(idx).ok_or("no display")?;
    let container = Container::from_setting(&s.video_format);
    let dir = util::recordings_dir(s, exe_dir);
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let ext = container.ext();
    let stem = unique_stem(&dir, &format!("{}_{}", util::active_app(), util::timestamp()), ext);
    let output = dir.join(format!("{stem}.{ext}"));
    let cfg = RecordConfig {
        device_name: mon.device_name.clone(),
        region: mon.rect,
        settings: s.clone(),
        exe_dir: exe_dir.to_path_buf(),
        ffmpeg,
        output,
    };
    let (tx, rx) = std::sync::mpsc::channel();
    let (rec, indicator) = record::start(
        cfg,
        mon.rect,
        Box::new(move |r| {
            let _ = tx.send(r);
        }),
    );
    use hdrsnap_core::recording::Phase;
    use std::sync::mpsc::RecvTimeoutError;
    let startup = Instant::now();
    let r = loop {
        let phase = rec.status.lock().unwrap().phase;
        let wait = match phase {
            Phase::Starting if startup.elapsed() < Duration::from_secs(90) => Duration::from_millis(25),
            Phase::Starting => {
                rec.stop();
                return Err("Recording startup timed out".into());
            }
            Phase::Capturing(t) => dur.saturating_sub(t.elapsed()),
            Phase::Finalizing => Duration::ZERO,
        };
        if wait.is_zero() {
            rec.stop();
            break rx.recv().map_err(|_| "recorder vanished")??;
        }
        match rx.recv_timeout(wait) {
            Ok(result) => break result?,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => return Err("recorder vanished".into()),
        }
    };
    if let Some(indicator) = indicator {
        indicator.finish(true);
        indicator.wait();
    }
    let mut report = format!("{} ({} frames, {} dropped, {:.1}s, hdr={})", r.path.display(), r.frames, r.dropped, r.seconds, r.hdr);
    for warning in r.warning.iter().chain(&rec.status.lock().unwrap().warnings) {
        report.push_str(&format!("\nWarning: {warning}"));
    }
    Ok(report)
}

fn stop_recording() {
    with_app(|a| {
        if let Some(r) = &a.recording {
            r.rec.stop();
        }
    });
    set_tray("Saving recording...");
}

fn update_record_tooltip() {
    use hdrsnap_core::recording::Phase;
    if let Some(status) = with_app(|a| a.recording.as_ref().map(|r| r.rec.status.clone())) {
        let (phase, warnings, latest) = {
            let mut s = status.lock().unwrap();
            (s.phase, s.new_warnings(), s.warnings.last().cloned())
        };
        let mut tip = match phase {
            Phase::Starting => "Starting recording...".into(),
            Phase::Finalizing => "Saving recording...".into(),
            Phase::Capturing(t) => {
                let s = t.elapsed().as_secs();
                format!("Recording {}:{:02} - click to stop", s / 60, s % 60)
            }
        };
        if let Some(message) = latest {
            tip.push_str(&format!("\nWarning: {message}"));
        }
        set_tray(&tip);
        if !warnings.is_empty() {
            balloon("Recording warning", &warnings);
        }
    }
}

fn finish_recording(r: Result<RecordResult, String>) {
    with_app(|a| {
        if let Some(indicator) = &a.indicator {
            indicator.finish(r.is_ok());
        }
    });
    let pending = with_app(|a| a.recording.as_ref().map(|r| r.rec.status.lock().unwrap().warnings.join("\n")).unwrap_or_default());
    let hwnd = with_app(|a| {
        a.recording = None; // drops the border
        a.hwnd
    });
    unsafe {
        let _ = KillTimer(Some(hwnd), TIMER_REC_TIP);
    }
    set_tray(&format!("HDRSnap {VERSION}"));
    match r {
        Ok(res) => {
            let notify = with_app(|a| {
                a.last_file = Some(res.path.clone());
                a.settings.show_notification
            });
            if let Some(warning) = res.warning {
                balloon("Partial recording saved", &format!("{warning}\n{}\n{pending}", res.path.display()));
            } else if !pending.is_empty() {
                balloon("Recording saved with warnings", &pending);
            } else if notify {
                let name = res.path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                log!("recording finished via {}", res.method);
                let text = format!("{name}\n{:.0}s · {}{}", res.seconds, res.encoder, if res.hdr { " · HDR tone mapped" } else { "" });
                balloon("Recording saved", &text);
            }
        }
        Err(e) => balloon("Recording failed", &e),
    }
}
