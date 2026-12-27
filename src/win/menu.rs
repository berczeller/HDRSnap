//! The quick menu: a small window at the pointer with every capture action.
//!
//! It runs on the tray app's thread and message loop. Choices are posted to the
//! owner window, so nothing here starts a capture or touches settings.

mod render;

use super::overlay::Dib;
use pixel_ui::Pal;
use render::{items, Item};
use std::cell::RefCell;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const CLASS: PCWSTR = w!("HDRSnapQuickMenu");
const TIMER: usize = 1;

/// Sent to the owner as `WPARAM`. Zero asks for a fresh `Model`.
pub const REFRESH: usize = 0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
pub enum Action {
    ShotRegion = 1,
    ShotScreen,
    RecRegion,
    RecScreen,
    Stop,
    Mic,
    Mixed,
    Separate,
    Pictures,
    Videos,
    Settings,
    Exit,
}

impl Action {
    const ALL: [Action; 12] = {
        use Action::*;
        [ShotRegion, ShotScreen, RecRegion, RecScreen, Stop, Mic, Mixed, Separate, Pictures, Videos, Settings, Exit]
    };

    pub fn from_id(id: usize) -> Option<Self> {
        Self::ALL.into_iter().find(|a| *a as usize == id)
    }

    fn keeps_menu_open(self) -> bool {
        matches!(self, Self::Mic | Self::Mixed | Self::Separate)
    }

    /// The app that was in use gets the focus back before these run.
    fn returns_focus(self) -> bool {
        matches!(self, Self::ShotRegion | Self::ShotScreen | Self::RecRegion | Self::RecScreen | Self::Stop)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Audio {
    Ready,
    /// System audio is off, so there is only one track.
    MicOnly,
    Gif,
    NoFfmpeg,
}

impl Audio {
    fn has_tracks(self) -> bool {
        matches!(self, Self::Ready | Self::MicOnly)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rec {
    Idle,
    Starting,
    Active(u64),
    Saving,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Model {
    pub pal: Pal,
    /// Border of the window and its controls.
    pub edge: eframe::egui::Color32,
    pub hotkey: String,
    pub mic: bool,
    pub separate: bool,
    pub audio: Audio,
    pub rec: Rec,
}

struct State {
    hwnd: HWND,
    owner: HWND,
    owner_msg: u32,
    previous: HWND,
    model: Model,
    selected: Option<Action>,
    pressed: Option<Action>,
    scale: f32,
    dib: Dib,
    tracking: bool,
}

thread_local! {
    // Never hold this borrow across a Win32 call that can re-enter `wndproc`.
    static MENU: RefCell<Option<State>> = const { RefCell::new(None) };
}

fn with<R>(f: impl FnOnce(&mut State) -> R) -> Option<R> {
    MENU.with(|m| m.borrow_mut().as_mut().map(f))
}

pub fn is_open() -> bool {
    MENU.with(|m| m.borrow().is_some())
}

/// Top-left corner that keeps a `w` x `h` menu on `area`: below and right of
/// the pointer, or on its other side when there is no room.
fn place(pt: POINT, (w, h): (i32, i32), area: RECT) -> POINT {
    let axis = |p: i32, size: i32, lo: i32, hi: i32| {
        let start = if p + size > hi { p - size } else { p };
        start.min(hi - size).max(lo)
    };
    POINT { x: axis(pt.x, w, area.left, area.right), y: axis(pt.y, h, area.top, area.bottom) }
}

/// Open the menu at `pt`. Every choice arrives at `owner` as `owner_msg`.
pub fn open(owner: HWND, owner_msg: u32, model: Model, pt: POINT) -> windows::core::Result<()> {
    close(false);
    unsafe {
        let previous = GetForegroundWindow();
        let monitor = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        if !GetMonitorInfoW(monitor, &mut info).as_bool() {
            return Err(windows::core::Error::from_thread());
        }
        let (mut dpi, mut dpi_y) = (96, 96);
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut dpi_y);
        let scale = dpi.clamp(96, 480) as f32 / 96.0;
        let canvas = render::draw(&model, None, scale);
        let (w, h) = (canvas.w as i32, canvas.h as i32);
        let at = place(pt, (w, h), info.rcMonitor);
        let dib = Dib::new(w, h).ok_or_else(windows::core::Error::from_thread)?;

        let module = GetModuleHandleW(None)?;
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: module.into(),
            lpszClassName: CLASS,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            ..Default::default()
        });
        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            CLASS,
            w!("HDRSnap menu"),
            WS_POPUP,
            at.x,
            at.y,
            w,
            h,
            Some(owner),
            None,
            Some(module.into()),
            None,
        )?;
        let square = DWMWCP_DONOTROUND;
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, &square as *const _ as *const _, 4);
        // Keeps the menu out of a running recording and of the capture it starts.
        if let Err(error) = super::util::exclude_from_capture(hwnd) {
            // Idle captures start only after the menu closes and DWM flushes.
            if model.rec != Rec::Idle {
                let _ = DestroyWindow(hwnd);
                return Err(error);
            }
            log!("Quick menu capture exclusion unavailable: {error}");
        }
        MENU.with(|m| {
            *m.borrow_mut() =
                Some(State { hwnd, owner, owner_msg, previous, model, selected: None, pressed: None, scale, dib, tracking: false })
        });
        repaint();
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
        let _ = SetFocus(Some(hwnd));
        // Games may keep the pointer locked inside their window.
        if GetForegroundWindow() == hwnd {
            let _ = ClipCursor(None);
        }
        SetTimer(Some(hwnd), TIMER, 200, None);
    }
    Ok(())
}

/// Close the menu, optionally handing the focus back to the previous app.
pub fn close(return_focus: bool) {
    let Some(state) = MENU.with(|m| m.borrow_mut().take()) else { return };
    unsafe {
        if return_focus && IsWindow(Some(state.previous)).as_bool() && !super::util::is_taskbar(state.previous) {
            let _ = SetForegroundWindow(state.previous);
        }
        let _ = DestroyWindow(state.hwnd);
    }
}

pub fn update(model: Model) {
    let changed = with(|s| {
        let changed = s.model != model;
        if s.model.mic != model.mic && s.pressed == Some(Action::Mic) {
            s.pressed = None;
        }
        s.model = model;
        if !items(&s.model).iter().any(|i| i.enabled && Some(i.action) == s.selected) {
            s.selected = None;
        }
        changed
    });
    if changed == Some(true) {
        repaint();
    }
}

fn repaint() {
    let hwnd = with(|s| {
        let canvas = render::draw(&s.model, s.selected, s.scale);
        // A top-down 32-bit DIB has no padding between scanlines.
        unsafe { std::slice::from_raw_parts_mut(s.dib.bits, canvas.w * canvas.h * 4) }.copy_from_slice(canvas.px.as_flattened());
        s.hwnd
    });
    if let Some(hwnd) = hwnd {
        unsafe {
            let _ = InvalidateRect(Some(hwnd), None, false);
        }
    }
}

fn select(action: Option<Action>) {
    if with(|s| std::mem::replace(&mut s.selected, action) != action) == Some(true) {
        repaint();
    }
}

fn choose(action: Action) {
    // A settings reload can run before the owner processes this message.
    // Send the requested microphone state, never a blind toggle.
    let Some((owner, msg, enable_mic)) = with(|s| (s.owner, s.owner_msg, action == Action::Mic && !s.model.mic)) else { return };
    if !action.keeps_menu_open() {
        close(action.returns_focus());
    }
    unsafe {
        let _ = PostMessageW(Some(owner), msg, WPARAM(action as usize), LPARAM(enable_mic as isize));
    }
}

/// The nearest enabled item in the direction of an arrow key.
fn neighbor(items: &[Item], from: Option<Action>, (dx, dy): (i32, i32)) -> Option<Action> {
    let enabled = || items.iter().filter(|i| i.enabled);
    let Some(current) = enabled().find(|i| Some(i.action) == from) else {
        return if dx + dy > 0 { enabled().next() } else { enabled().next_back() }.map(|i| i.action);
    };
    let center = |i: &Item| (i.rect.x + i.rect.w / 2, i.rect.y + i.rect.h / 2);
    let (cx, cy) = center(current);
    enabled()
        .filter_map(|i| {
            let (x, y) = center(i);
            let (ahead, aside) = if dx != 0 { ((x - cx) * dx, (y - cy).abs()) } else { ((y - cy) * dy, (x - cx).abs()) };
            // Left and right stay on the same line.
            let same_line = dx == 0 || (i.rect.y < current.rect.y + current.rect.h && current.rect.y < i.rect.y + i.rect.h);
            (ahead > 0 && same_line).then_some((ahead * 4 + aside, i.action))
        })
        .min_by_key(|(distance, _)| *distance)
        .map(|(_, action)| action)
        .or(from)
}

fn key(vk: VIRTUAL_KEY) {
    let Some((list, selected)) = with(|s| (items(&s.model), s.selected)) else { return };
    let run = |wanted: &[Action]| {
        if let Some(i) = list.iter().find(|i| i.enabled && wanted.contains(&i.action)) {
            choose(i.action);
        }
    };
    match vk {
        VK_ESCAPE => close(true),
        VK_UP => select(neighbor(&list, selected, (0, -1))),
        VK_DOWN => select(neighbor(&list, selected, (0, 1))),
        VK_LEFT => select(neighbor(&list, selected, (-1, 0))),
        VK_RIGHT => select(neighbor(&list, selected, (1, 0))),
        VK_TAB => {
            let enabled: Vec<Action> = list.iter().filter(|i| i.enabled).map(|i| i.action).collect();
            let back = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
            let n = enabled.len();
            let next = match enabled.iter().position(|a| Some(*a) == selected) {
                Some(i) if back => (i + n - 1) % n,
                Some(i) => (i + 1) % n,
                None if back => n - 1,
                None => 0,
            };
            select(Some(enabled[next]));
        }
        VK_RETURN | VK_SPACE => {
            if let Some(a) = selected {
                run(&[a]);
            }
        }
        VK_1 | VK_NUMPAD1 => run(&[Action::ShotRegion]),
        VK_2 | VK_NUMPAD2 => run(&[Action::ShotScreen]),
        VK_3 | VK_NUMPAD3 => run(&[Action::RecRegion, Action::Stop]),
        VK_4 | VK_NUMPAD4 => run(&[Action::RecScreen]),
        VK_M => run(&[Action::Mic]),
        _ => {}
    }
}

fn hit(lp: LPARAM) -> Option<Action> {
    let (x, y) = ((lp.0 & 0xffff) as i16 as f32, ((lp.0 >> 16) & 0xffff) as i16 as f32);
    with(|s| {
        let (x, y) = ((x / s.scale) as i32, (y / s.scale) as i32);
        items(&s.model).iter().find(|i| i.enabled && i.rect.contains(x, y)).map(|i| i.action)
    })
    .flatten()
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_MOUSEMOVE => {
                if with(|s| std::mem::replace(&mut s.tracking, true)) == Some(false) {
                    let mut t = TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    let _ = TrackMouseEvent(&mut t);
                }
                select(hit(lp));
                LRESULT(0)
            }
            WM_MOUSELEAVE => {
                with(|s| s.tracking = false);
                select(None);
                LRESULT(0)
            }
            WM_LBUTTONDOWN => {
                let action = hit(lp);
                with(|s| s.pressed = action);
                SetCapture(hwnd);
                LRESULT(0)
            }
            WM_CAPTURECHANGED => {
                with(|s| s.pressed = None);
                LRESULT(0)
            }
            WM_LBUTTONUP => {
                let pressed = with(|s| s.pressed.take()).flatten();
                if GetCapture() == hwnd {
                    let _ = ReleaseCapture();
                }
                if let Some(a) = pressed.filter(|a| hit(lp) == Some(*a)) {
                    choose(a);
                }
                LRESULT(0)
            }
            // Alt may still be down right after the shortcut.
            WM_KEYDOWN | WM_SYSKEYDOWN => {
                let vk = VIRTUAL_KEY(wp.0 as u16);
                let repeated = lp.0 & (1 << 30) != 0;
                if !repeated || matches!(vk, VK_UP | VK_DOWN | VK_LEFT | VK_RIGHT | VK_TAB) {
                    key(vk);
                }
                LRESULT(0)
            }
            // Without this, releasing Alt opens the (missing) window menu.
            WM_KEYUP | WM_SYSKEYUP | WM_SYSCHAR => LRESULT(0),
            WM_CLOSE => {
                close(true);
                LRESULT(0)
            }
            WM_ACTIVATE if wp.0 & 0xffff == WA_INACTIVE as usize => {
                close(false);
                LRESULT(0)
            }
            WM_TIMER => {
                if let Some((owner, msg)) = with(|s| (s.owner, s.owner_msg)) {
                    let _ = PostMessageW(Some(owner), msg, WPARAM(REFRESH), LPARAM(0));
                }
                // If Windows refused the focus there is no WM_ACTIVATE: watch for clicks elsewhere.
                if GetForegroundWindow() != hwnd {
                    let mut pt = POINT::default();
                    let _ = GetCursorPos(&mut pt);
                    let pressed = [VK_LBUTTON, VK_RBUTTON].iter().any(|b| GetAsyncKeyState(b.0 as i32) < 0);
                    if pressed && WindowFromPoint(pt) != hwnd {
                        close(false);
                    }
                }
                LRESULT(0)
            }
            WM_ERASEBKGND => LRESULT(1),
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let dc = BeginPaint(hwnd, &mut ps);
                with(|s| {
                    let mut r = RECT::default();
                    let _ = GetClientRect(hwnd, &mut r);
                    let _ = BitBlt(dc, 0, 0, r.right, r.bottom, Some(s.dib.dc), 0, 0, SRCCOPY);
                });
                let _ = EndPaint(hwnd, &ps);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

#[cfg(test)]
mod tests;
