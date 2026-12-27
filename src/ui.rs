//! Settings window and first-run setup wizard (egui, pixel-ui look).
//!
//! Runs as a separate short-lived process (`HDRSnap.exe --settings` or
//! `--setup`), so the tray app never pays for a GUI toolkit while idle.
//! Every change is written to settings.json immediately and the tray app is
//! told to reload, so nothing needs a restart.

use crate::win::app::{MAIN_CLASS, MSG_RELOAD, MSG_SUSPEND_HOTKEYS, VERSION};
use crate::win::{audio as win_audio, display, record, util};
use eframe::egui::{self, RichText};
use hdrsnap_core::encoders::{self, Container};
use hdrsnap_core::hotkey;
use hdrsnap_core::settings::{Settings, PALETTES};
use pixel_ui::{self as px, Colors, Pal};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS, HWND, LPARAM, POINT, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTOPRIMARY};
use windows::Win32::System::Com::*;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

mod about;
mod audio;
mod general;
mod hdr;
mod hotkeys;
mod recording;
mod screenshots;
mod theme;
mod updates;
mod wizard;

use theme::palette_colors;
pub(crate) use theme::{Theme, DARK};

const OPEN_UPDATES: PCWSTR = w!("HDRSnap.ShowUpdates");
const TITLE_SETTINGS: &str = "HDRSnap Settings";
const TITLE_SETUP: &str = "HDRSnap Setup";
const WINDOW_W: f32 = 960.0;
const WINDOW_H: f32 = 658.0 + px::TITLE_BAR_HEIGHT;
/// Space on both sides of a page. The footer uses it too, so both line up.
const PAGE_MARGIN: i8 = 24;
const SCROLL_STRIP: i8 = 8;
const NAV_W: f32 = 180.0;
/// Width of dropdowns in setting rows.
const COMBO_W: f32 = 230.0;

/// The window at a comfortable size: about half the primary monitor's height,
/// never larger than its work area.
fn window_zoom() -> f32 {
    unsafe {
        let mon = MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY);
        let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let (mut dx, mut dy) = (96, 96);
        if !GetMonitorInfoW(mon, &mut info).as_bool() || GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy).is_err() {
            return 1.0;
        }
        let native = dx as f32 / 96.0;
        let (w, h) = ((info.rcWork.right - info.rcWork.left) as f32, (info.rcWork.bottom - info.rcWork.top) as f32);
        let wanted = h * 0.5 / WINDOW_H;
        let fit_w = (w / native - 20.0) / WINDOW_W;
        let fit_h = (h / native - 10.0) / WINDOW_H;
        (wanted / native).clamp(1.0, 2.5).min(fit_w).min(fit_h).max(0.5)
    }
}

pub fn run(exe_dir: &Path, wizard: bool) {
    unsafe {
        // Development builds can run beside an installed copy.
        let lock = if cfg!(debug_assertions) { w!("Local\\HDRSnap.SettingsWindow.Dev") } else { w!("Local\\HDRSnap.SettingsWindow") };
        let m = CreateMutexW(None, false, lock);
        if GetLastError() == ERROR_ALREADY_EXISTS {
            for t in [TITLE_SETTINGS, TITLE_SETUP] {
                if let Ok(h) = FindWindowW(PCWSTR::null(), &HSTRING::from(t)) {
                    if t == TITLE_SETTINGS && std::env::args().any(|a| a == "--page=updates") {
                        let _ = SetPropW(h, OPEN_UPDATES, Some(windows::Win32::Foundation::HANDLE(1usize as _)));
                    }
                    let _ = ShowWindow(h, SW_RESTORE);
                    let _ = SetForegroundWindow(h);
                }
            }
            return;
        }
        std::mem::forget(m);
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }

    let (settings, _) = Settings::load(exe_dir);
    let title = if wizard { TITLE_SETUP } else { TITLE_SETTINGS };
    // `--zoom=<factor>` overrides the automatic size (handy for docs screenshots).
    let zoom = std::env::args()
        .find_map(|a| a.strip_prefix("--zoom=").and_then(|v| v.parse::<f32>().ok()))
        .filter(|z| z.is_finite())
        .map_or_else(window_zoom, |z| z.clamp(0.5, 3.0));
    let icon = egui::IconData { rgba: crate::icon_grid::render(64, DARK.accent.to_array()), width: 64, height: 64 };
    let viewport = egui::ViewportBuilder::default()
        .with_title(title)
        .with_decorations(false)
        .with_inner_size([WINDOW_W * zoom, WINDOW_H * zoom])
        .with_resizable(false)
        .with_maximize_button(false)
        .with_icon(Arc::new(icon));
    let options = eframe::NativeOptions { viewport, centered: true, ..Default::default() };
    let exe_dir = exe_dir.to_path_buf();
    let _ = eframe::run_native(
        title,
        options,
        Box::new(move |cc| {
            square_corners(title);
            // The fixed viewport has no horizontal scrolling to recover clipped controls.
            cc.egui_ctx.options_mut(|opts| opts.zoom_with_keyboard = false);
            cc.egui_ctx.set_zoom_factor(zoom);
            px::install_fonts(&cc.egui_ctx);
            Ok(Box::new(UiApp::new(exe_dir, settings, wizard)))
        }),
    );
    notify_main(MSG_SUSPEND_HOTKEYS, 0); // never leave hotkeys suspended
}

/// Windows 11 rounds undecorated windows too; the pixel look wants them square.
fn square_corners(title: &str) {
    unsafe {
        if let Ok(h) = FindWindowW(PCWSTR::null(), &HSTRING::from(title)) {
            let pref = DWMWCP_DONOTROUND;
            let _ = DwmSetWindowAttribute(h, DWMWA_WINDOW_CORNER_PREFERENCE, &pref as *const _ as *const _, 4);
        }
    }
}

fn notify_main(msg: PCWSTR, wparam: usize) {
    unsafe {
        if let Ok(h) = FindWindowW(MAIN_CLASS, PCWSTR::null()) {
            let id = RegisterWindowMessageW(msg);
            let _ = PostMessageW(Some(h), id, WPARAM(wparam), LPARAM(0));
        }
    }
}

/// Native folder picker (IFileOpenDialog).
fn pick_folder(start: &Path) -> Option<PathBuf> {
    unsafe {
        let dlg: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let opts = dlg.GetOptions().ok()?;
        dlg.SetOptions(opts | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM).ok()?;
        if start.is_dir() {
            if let Ok(item) = SHCreateItemFromParsingName::<_, _, IShellItem>(&HSTRING::from(start.as_os_str()), None) {
                let _ = dlg.SetFolder(&item);
            }
        }
        let owner = GetForegroundWindow();
        dlg.Show(Some(owner)).ok()?;
        let item = dlg.GetResult().ok()?;
        let p = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const _));
        s.map(PathBuf::from)
    }
}

fn open_path(p: &Path) {
    let _ = std::fs::create_dir_all(p);
    unsafe {
        ShellExecuteW(Some(HWND::default()), w!("open"), &HSTRING::from(p.as_os_str()), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL);
    }
}

/// Small red line under a row, for problems the user should fix.
fn error_note(ui: &mut egui::Ui, pal: Pal, text: &str) {
    ui.add(egui::Label::new(RichText::new(text).small().color(pal.error)).wrap());
    ui.add_space(4.0);
}

// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Page {
    General,
    Hotkeys,
    Screenshots,
    Recording,
    Hdr,
    About,
}

const PAGES: [(Page, &str); 6] = [
    (Page::General, "General"),
    (Page::Hotkeys, "Hotkeys"),
    (Page::Screenshots, "Screenshots"),
    (Page::Recording, "Recording"),
    (Page::Hdr, "HDR"),
    (Page::About, "About"),
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Probe {
    Checking,
    Yes,
    No,
}

struct MonitorRow {
    name: String,
    w: i32,
    h: i32,
    hdr: bool,
    sdr_nits: f32,
    peak: f32,
}

struct UiApp {
    exe_dir: PathBuf,
    s: Settings,
    /// What settings.json holds right now.
    saved: Settings,
    /// Settings when the window opened, for Revert.
    original: Settings,
    theme: Theme,
    applied_theme: Option<(Theme, f32)>,
    was_focused: bool,
    page: Page,
    updates: updates::State,
    wizard: Option<usize>,
    wizard_from_settings: bool,
    /// Waiting for the user to press a new shortcut.
    listening: bool,
    probes: Arc<Mutex<HashMap<&'static str, Probe>>>,
    ffmpeg: Option<PathBuf>,
    ffmpeg_version: Arc<Mutex<String>>,
    monitors: Vec<MonitorRow>,
    /// Microphones as (endpoint ID, name).
    mics: Vec<(String, String)>,
    mic_scan: Option<std::thread::JoinHandle<Vec<(String, String)>>>,
    /// An open editor keeps provisional modifiers while the key is Off.
    hk_custom: Option<[bool; 4]>,
    /// Windows gives Print Screen to the Snipping Tool.
    prtsc_snipping: bool,
    last_change: Option<Instant>,
    save_error: Option<String>,
    finished: bool,
}

impl UiApp {
    fn new(exe_dir: PathBuf, s: Settings, wizard: bool) -> Self {
        let ffmpeg = record::ffmpeg_path(&exe_dir);
        let probes: Arc<Mutex<HashMap<&'static str, Probe>>> = Arc::new(Mutex::new(HashMap::new()));
        let ffmpeg_version = Arc::new(Mutex::new(String::new()));
        if let Some(ff) = &ffmpeg {
            for e in encoders::ENCODERS {
                probes.lock().unwrap().insert(e.id, Probe::Checking);
            }
            // Probe encoders in the background (a few at a time).
            for chunk in encoders::ENCODERS.chunks(4) {
                let ids: Vec<&'static str> = chunk.iter().map(|e| e.id).collect();
                let (ff, probes) = (ff.clone(), probes.clone());
                std::thread::spawn(move || {
                    for id in ids {
                        let ok = record::encoder_available(&ff, id);
                        probes.lock().unwrap().insert(id, if ok { Probe::Yes } else { Probe::No });
                    }
                });
            }
            let (ff, ver) = (ff.clone(), ffmpeg_version.clone());
            std::thread::spawn(move || {
                use std::os::windows::process::CommandExt;
                if let Ok(o) = std::process::Command::new(ff).arg("-version").creation_flags(0x0800_0000).output() {
                    let text = String::from_utf8_lossy(&o.stdout);
                    *ver.lock().unwrap() = text.lines().next().unwrap_or("").to_string();
                }
            });
        }
        let monitors = display::enumerate()
            .map(|ms| {
                ms.iter()
                    .map(|m| MonitorRow {
                        name: if m.friendly_name.is_empty() {
                            m.device_name.clone()
                        } else {
                            format!("{} ({})", m.friendly_name, m.device_name)
                        },
                        w: m.width(),
                        h: m.height(),
                        hdr: m.hdr,
                        sdr_nits: m.sdr_white_scale * 80.0,
                        peak: m.max_nits,
                    })
                    .collect()
            })
            .unwrap_or_default();
        let mut s = s;
        if s.start_with_windows && util::autostart_disabled_by_windows() {
            s.start_with_windows = false; // switched off in Windows' Startup apps
        }
        // `--page=<name>` / `--step=<n>` open a specific page (handy for docs).
        let arg = |k: &str| std::env::args().find_map(|a| a.strip_prefix(k).map(String::from));
        let page = match arg("--page=").as_deref() {
            Some("hotkeys") => Page::Hotkeys,
            Some("screenshots") => Page::Screenshots,
            Some("recording") => Page::Recording,
            Some("hdr") => Page::Hdr,
            // Updates live on the About page.
            Some("updates" | "about") => Page::About,
            _ => Page::General,
        };
        let step = arg("--step=").and_then(|v| v.parse::<usize>().ok()).unwrap_or(0).min(wizard::STEPS.len() - 1);
        Self {
            exe_dir,
            saved: s.clone(),
            original: s.clone(),
            theme: Theme::new(&s.palette),
            applied_theme: None,
            was_focused: true,
            s,
            page,
            updates: updates::State::default(),
            wizard: if wizard { Some(step) } else { None },
            wizard_from_settings: false,
            listening: false,
            probes,
            ffmpeg,
            ffmpeg_version,
            monitors,
            // own thread: COM there is MTA, whatever the UI thread uses
            mics: Vec::new(),
            mic_scan: Some(std::thread::spawn(win_audio::list_microphones)),
            hk_custom: None,
            prtsc_snipping: util::print_screen_opens_snipping_tool(),
            last_change: None,
            save_error: None,
            finished: false,
        }
    }

    fn max_width(&self) -> u32 {
        self.monitors
            .iter()
            .map(|m| encoders::video_size(m.w.max(0) as u32, m.h.max(0) as u32, self.s.video_max_height).0)
            .max()
            .unwrap_or(1920)
    }

    fn save_now(&mut self) -> bool {
        self.last_change = None;
        let next = match self.s.save_changes(&self.exe_dir, &self.saved) {
            Ok(next) => next,
            Err(e) => {
                self.save_error = Some(e.to_string());
                return false;
            }
        };
        self.save_error = None;
        self.s = next.clone();
        self.saved = next;
        notify_main(MSG_RELOAD, 0);
        true
    }

    fn set_listening(&mut self, on: bool) {
        if self.listening != on {
            notify_main(MSG_SUSPEND_HOTKEYS, on as usize);
        }
        self.listening = on;
    }

    /// The quick menu also changes settings. Pick those up when this window
    /// comes back to the front, so saving here can't undo them.
    fn reload_if_changed(&mut self, focused: bool) {
        let returned = focused && !self.was_focused;
        self.was_focused = focused;
        if !returned {
            return;
        }
        let (disk, None) = Settings::load(&self.exe_dir) else { return };
        if disk != self.saved {
            let Ok(draft) = self.s.merged(&self.saved, &disk) else { return };
            self.s = draft;
            self.saved = disk;
        }
    }

    /// Palette changes apply on the next frame, so the picker click itself repaints.
    fn apply_palette(&mut self, ctx: &egui::Context) {
        self.theme = Theme::new(&self.s.palette);
        // Line widths depend on the display scale, so moving to another monitor counts too.
        let look = Some((self.theme, ctx.pixels_per_point()));
        if self.applied_theme != look {
            self.applied_theme = look;
            self.theme.apply(ctx);
        }
        if self.s.palette == "Windows" {
            // Follow color changes made in Windows while this window is open.
            ctx.request_repaint_after(Duration::from_secs(1));
        }
    }

    /// One pixel line on the sidebar's right edge, from the title bar to the window's end.
    fn sidebar_divider(ui: &egui::Ui, pal: Pal) {
        let r = ui.clip_rect();
        let line = px::hairline(ui.ctx());
        let right = ui.max_rect().max.x + 10.0;
        ui.painter().rect_filled(egui::Rect::from_x_y_ranges(right - line..=right, r.y_range()), 0.0, pal.card_border);
    }

    /// One pixel line along the footer's top edge.
    fn footer_divider(ui: &egui::Ui, pal: Pal) {
        let r = ui.clip_rect();
        let top = ui.max_rect().min.y - 10.0;
        ui.painter().rect_filled(egui::Rect::from_x_y_ranges(r.x_range(), top..=top + px::hairline(ui.ctx())), 0.0, pal.card_border);
    }

    /// The scrolling part of a page. It reaches the title bar and the footer, so
    /// cards scroll under them instead of being cut off in the open.
    fn scroll_page(ctx: &egui::Context, pal: Pal, id: impl std::hash::Hash, add: impl FnOnce(&mut egui::Ui)) {
        // The strip on the right keeps the scroll bar off the window border.
        let strip = egui::Margin { right: SCROLL_STRIP, ..Default::default() };
        egui::CentralPanel::default().frame(egui::Frame::NONE.fill(pal.bg).inner_margin(strip)).show(ctx, |ui| {
            egui::ScrollArea::vertical().id_salt(id).auto_shrink([false, false]).show(ui, |ui| {
                egui::Frame::NONE
                    .inner_margin(egui::Margin { left: PAGE_MARGIN, right: PAGE_MARGIN - SCROLL_STRIP, top: 16, bottom: 12 })
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        add(ui)
                    });
            });
        });
    }

    fn settings_ui(&mut self, ctx: &egui::Context) {
        let pal = self.theme.base;
        egui::SidePanel::left("nav")
            .resizable(false)
            .exact_width(NAV_W)
            .show_separator_line(false)
            .frame(egui::Frame::NONE.fill(pal.bg).inner_margin(egui::Margin::symmetric(10, 12)))
            .show(ctx, |ui| {
                for (p, name) in PAGES {
                    if px::tab(ui, pal, self.page == p, name).clicked() {
                        self.set_listening(false);
                        self.page = p;
                    }
                    ui.add_space(px::snap_len(ctx, 2.0));
                }
                Self::sidebar_divider(ui, pal);
            });

        egui::TopBottomPanel::bottom("actions")
            .show_separator_line(false)
            .frame(egui::Frame::NONE.fill(pal.bg).inner_margin(egui::Margin::symmetric(PAGE_MARGIN, 10)))
            .show(ctx, |ui| {
                Self::footer_divider(ui, pal);
                ui.horizontal(|ui| {
                    if let Some(err) = &self.save_error {
                        ui.label(RichText::new("Not saved").color(pal.error)).on_hover_text(err);
                        if px::button(ui, self.theme.buttons, "Retry").clicked() {
                            self.save_now();
                        }
                    } else {
                        ui.label(RichText::new("Changes apply right away").small().color(pal.weak));
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if px::button(ui, self.theme.buttons, "Defaults").on_hover_text("Reset every setting to its default").clicked() {
                            self.set_listening(false);
                            self.hk_custom = None;
                            self.s = Settings { setup_completed: self.s.setup_completed, ..Settings::default() };
                        }
                        let changed = self.s != self.original;
                        let revert = ui
                            .add_enabled_ui(changed, |ui| px::button(ui, self.theme.buttons, "Revert"))
                            .inner
                            .on_hover_text("Go back to how everything was when this window opened");
                        if revert.clicked() {
                            self.set_listening(false);
                            self.hk_custom = None;
                            self.s = self.original.clone();
                        }
                    });
                });
            });

        Self::scroll_page(ctx, pal, ("page", self.page), |ui| match self.page {
            Page::General => self.page_general(ui),
            Page::Hotkeys => self.page_hotkeys(ui),
            Page::Screenshots => self.page_screenshots(ui),
            Page::Recording => self.page_recording(ui),
            Page::Hdr => self.page_hdr(ui),
            Page::About => self.page_about(ui),
        });
    }
}

impl eframe::App for UiApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if let Some(scan) = &self.mic_scan {
            if scan.is_finished() {
                self.mics = self.mic_scan.take().unwrap().join().unwrap_or_default();
            } else {
                ctx.request_repaint_after(Duration::from_millis(100));
            }
        }
        let focused = ctx.input(|i| i.focused);
        self.reload_if_changed(focused);
        if self.wizard.is_none() && focused {
            let hwnd = unsafe { GetForegroundWindow() };
            if !hwnd.is_invalid() && unsafe { RemovePropW(hwnd, OPEN_UPDATES) }.is_ok() {
                self.set_listening(false);
                self.page = Page::About;
                if matches!(self.updates, updates::State::Current | updates::State::Failed(_)) {
                    self.updates = updates::State::Idle
                }
            }
        }
        self.poll_update(ctx);
        if matches!(self.updates, updates::State::Restarting) {
            return;
        }
        self.handle_hotkey_input(ctx);
        self.apply_palette(ctx);
        px::title_bar(ctx, self.theme.base, "HDRSnap", |size, pal| crate::icon_grid::render(size, pal.accent.to_array()));
        if self.wizard.is_some() {
            self.wizard_ui(ctx);
        } else {
            self.settings_ui(ctx);
            // Live apply (debounced while dragging sliders).
            if self.s == self.saved {
                self.save_error = None;
                self.last_change = None;
            } else if self.wizard.is_some() {
                // Cancel must restore edits made just before opening the wizard.
                if !self.save_now() {
                    self.leave_wizard(ctx);
                }
            } else if self.save_error.is_none() {
                let t = *self.last_change.get_or_insert_with(Instant::now);
                if t.elapsed() > Duration::from_millis(250) {
                    self.save_now();
                } else {
                    ctx.request_repaint_after(Duration::from_millis(260));
                }
            }
        }
        // keep encoder probe results flowing in
        if self.probes.lock().unwrap().values().any(|p| *p == Probe::Checking) {
            ctx.request_repaint_after(Duration::from_millis(300));
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.set_listening(false);
        if self.wizard.is_some() && !self.wizard_from_settings && !self.finished {
            // Closing the first-run wizard counts as "skip": don't ask again.
            self.s = self.saved.clone();
            self.s.setup_completed = true;
        } else if self.wizard.is_some() || self.s == self.saved {
            return;
        }
        if save_before_exit(&self.s, &self.saved, &self.exe_dir, |error| {
            let message = format!(
                "Could not save {}.\n{error}\n\nRetry attempts to save again. Cancel discards unsaved changes and closes the window.",
                Settings::file_path(&self.exe_dir).display()
            );
            unsafe { MessageBoxW(None, &HSTRING::from(message), w!("HDRSnap Settings"), MB_ICONERROR | MB_RETRYCANCEL) == IDRETRY }
        }) {
            notify_main(MSG_RELOAD, 0);
        }
    }
}

fn save_before_exit(settings: &Settings, base: &Settings, dir: &Path, mut retry: impl FnMut(&std::io::Error) -> bool) -> bool {
    while let Err(error) = settings.save_changes(dir, base) {
        if !retry(&error) {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_exit_save_can_cancel_or_retry() {
        let dir = std::env::temp_dir().join(format!("hdrsnap-exit-{}-{:?}", std::process::id(), std::thread::current().id()));
        assert!(!dir.exists());
        let settings = Settings { palette: "Light".into(), ..Settings::default() };
        let base = Settings::default();
        assert!(!save_before_exit(&settings, &base, &dir, |_| false));
        assert!(save_before_exit(&settings, &base, &dir, |_| {
            std::fs::create_dir(&dir).unwrap();
            true
        }));
        assert_eq!(Settings::load(&dir).0.palette, "Light");
        std::fs::remove_file(Settings::file_path(&dir)).unwrap();
        std::fs::remove_file(dir.join("settings.json.lock")).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn settings_text_layout_is_identical_across_palettes() {
        let dir = tempfile::tempdir().unwrap();
        let settings = Settings { check_updates: false, ..Default::default() };
        let mut app = UiApp::new(dir.path().to_owned(), settings, false);
        app.ffmpeg = Some(dir.path().join("ffmpeg.exe"));
        for scale in [1.0, 1.25] {
            for (page, label) in PAGES {
                app.page = page;
                let layouts = PALETTES.map(|palette| {
                    app.s.palette = palette.into();
                    app.applied_theme = None;
                    let ctx = egui::Context::default();
                    px::install_fonts(&ctx);
                    app.apply_palette(&ctx);
                    let mut input = egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(WINDOW_W, WINDOW_H))),
                        ..Default::default()
                    };
                    input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap().native_pixels_per_point = Some(scale);
                    let output = ctx.run(input, |ctx| app.settings_ui(ctx));
                    output
                        .shapes
                        .into_iter()
                        .filter_map(|item| {
                            if let egui::Shape::Text(text) = item.shape {
                                Some((text.galley.text().to_owned(), text.pos, text.galley.size()))
                            } else {
                                None
                            }
                        })
                        .collect::<Vec<_>>()
                });
                assert!(layouts[0].iter().any(|(s, _, _)| s == label));
                assert_eq!(layouts[0], layouts[1], "{label} at scale {scale}");
                assert_eq!(layouts[0], layouts[2], "{label} at scale {scale}");
            }
        }
    }

    #[test]
    fn returning_to_the_window_keeps_changes_made_in_the_quick_menu() {
        let dir = tempfile::tempdir().unwrap();
        let settings = Settings { setup_completed: true, check_updates: false, ..Default::default() };
        settings.save_changes(dir.path(), &Settings::default()).unwrap();
        let mut app = UiApp::new(dir.path().to_owned(), settings.clone(), false);
        Settings { record_microphone: true, ..settings.clone() }.save_changes(dir.path(), &settings).unwrap();
        app.reload_if_changed(true);
        assert!(!app.s.record_microphone); // never lost the focus
        app.reload_if_changed(false);
        app.reload_if_changed(true);
        assert!(app.s.record_microphone && app.s == app.saved);
    }

    #[test]
    fn wizard_and_delayed_exit_keep_quick_menu_audio_edits() {
        let dir = tempfile::tempdir().unwrap();
        let original = Settings { record_microphone: true, check_updates: false, ..Default::default() };
        original.save_changes(dir.path(), &Settings::default()).unwrap();
        let mut app = UiApp::new(dir.path().to_owned(), original.clone(), true);
        app.s.video_fps = 30;
        app.reload_if_changed(false);
        let muted = Settings { record_microphone: false, ..original.clone() };
        muted.save_changes(dir.path(), &original).unwrap();
        app.reload_if_changed(true);
        assert!(!app.s.record_microphone && !app.saved.record_microphone);
        assert_eq!(app.s.video_fps, 30);
        assert_eq!(app.saved.video_fps, 60);

        // A second edit can arrive after the last focus change.
        let tracks = Settings { audio_tracks: "separate".into(), ..muted.clone() };
        tracks.save_changes(dir.path(), &muted).unwrap();
        assert!(save_before_exit(&app.s, &app.saved, dir.path(), |_| false));
        assert_eq!(Settings::load(dir.path()).0, Settings { video_fps: 30, ..tracks });
    }

    #[test]
    fn concurrent_writers_preserve_both_edits_and_leave_invalid_files_alone() {
        let dir = tempfile::tempdir().unwrap();
        let base = Settings::default();
        let barrier = std::sync::Barrier::new(2);
        let write = |s: Settings| {
            barrier.wait();
            s.save_changes(dir.path(), &base).unwrap();
        };
        std::thread::scope(|scope| {
            scope.spawn(|| write(Settings { video_fps: 30, ..base.clone() }));
            write(Settings { record_microphone: true, ..base.clone() });
        });
        assert_eq!(Settings::load(dir.path()).0, Settings { record_microphone: true, video_fps: 30, ..base.clone() });
        let path = Settings::file_path(dir.path());
        std::fs::write(&path, "{broken").unwrap();
        assert!(base.save_changes(dir.path(), &base).is_err());
        assert_eq!(std::fs::read_to_string(path).unwrap(), "{broken");
    }

    #[test]
    fn dark_and_light_have_their_own_accents() {
        assert_ne!(palette_colors("Dark").accent, palette_colors("Light").accent);
    }
}
