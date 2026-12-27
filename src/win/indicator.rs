//! A click-through recording window. Keep painting and file-size queries off
//! the capture, audio and tray threads, even when the tray menu is open.

mod render;
use super::overlay::Dib;
use super::record::{part_path, RecordConfig};
use hdrsnap_core::encoders::Container;
use hdrsnap_core::recording::{Phase, Status};
use hdrsnap_core::settings::Settings;
use render::{Frame, Renderer, HEIGHT, WIDTH};
use std::path::PathBuf;
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};
use windows::core::w;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::*;

enum Event {
    Settings(String, bool),
    Finished(bool),
}

pub(super) struct Indicator {
    tx: mpsc::Sender<Event>,
    worker: std::thread::JoinHandle<()>,
}

impl Indicator {
    pub fn start(cfg: &RecordConfig, monitor: RECT, status: Arc<Mutex<Status>>) -> Option<Self> {
        let s = &cfg.settings;
        let region = super::record::fit_region(cfg.region, &monitor);
        let (width, height) = cfg.output_size((region.right - region.left).max(1) as u32, (region.bottom - region.top).max(1) as u32);
        let fps = if Container::from_setting(&s.video_format) == Container::Gif { s.gif_fps } else { s.video_fps };
        let view = View {
            monitor,
            corner: s.record_indicator.clone(),
            parts: ["mkv", "mka"].map(|ext| part_path(&cfg.output, ext)),
            frame: Frame { elapsed: Duration::ZERO, exit: None, animated: s.indicator_animations, width, height, fps, bytes: 0 },
        };
        let (tx, rx) = mpsc::channel();
        match std::thread::Builder::new().name("indicator".into()).spawn(move || view.run(status, rx)) {
            Ok(worker) => Some(Self { tx, worker }),
            Err(e) => {
                log!("Cannot start recording indicator: {e}");
                None
            }
        }
    }

    pub fn update(&self, s: &Settings) {
        let _ = self.tx.send(Event::Settings(s.record_indicator.clone(), s.indicator_animations));
    }

    pub fn finish(&self, saved: bool) {
        let _ = self.tx.send(Event::Finished(saved));
    }

    pub fn wait(self) {
        let _ = self.worker.join();
    }
}

struct View {
    monitor: RECT,
    corner: String,
    parts: [PathBuf; 2],
    frame: Frame,
}

impl View {
    fn run(mut self, status: Arc<Mutex<Status>>, events: mpsc::Receiver<Event>) {
        let mut window = None;
        let mut saved_at: Option<Instant> = None;
        let mut next_size = Instant::now();
        let mut wait = 0;
        loop {
            match events.recv_timeout(Duration::from_millis(wait)) {
                Ok(Event::Settings(place, animated)) => {
                    self.corner = place;
                    self.frame.animated = animated;
                    if self.corner == "off" {
                        window = None;
                    }
                }
                Ok(Event::Finished(true)) if window.is_some() && self.frame.animated => saved_at = Some(Instant::now()),
                Ok(Event::Finished(_)) | Err(mpsc::RecvTimeoutError::Disconnected) => return,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
            unsafe {
                let mut msg = MSG::default();
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&msg);
                }
            }
            wait = 40;
            if let Some(saved) = saved_at {
                if !self.frame.animated || self.corner == "off" || saved.elapsed() >= Duration::from_millis(1480) {
                    return;
                }
                self.frame.exit = Some(saved.elapsed());
            } else {
                if self.corner == "off" {
                    wait = 500;
                    continue;
                }
                let phase = status.lock().unwrap().phase;
                let Phase::Capturing(start) = phase else {
                    // Freeze the last frame during muxing. Only a successful
                    // final rename may turn the red mark into a save icon.
                    continue;
                };
                self.frame.elapsed = start.elapsed();
                if Instant::now() >= next_size {
                    // Query a handle: directory entries can lag while FFmpeg has the file open.
                    let bytes =
                        self.parts.iter().filter_map(|p| std::fs::File::open(p).and_then(|f| f.metadata()).ok()).map(|m| m.len()).sum();
                    self.frame.bytes = self.frame.bytes.max(bytes);
                    next_size = Instant::now() + Duration::from_millis(250);
                }
            }
            if window.is_none() {
                match Window::new(self.monitor) {
                    Ok(w) => window = Some(w),
                    Err(e) => {
                        log!("Recording indicator unavailable: {e}");
                        return;
                    }
                }
            }
            if let Some(w) = &mut window {
                if let Err(e) = w.show(self.monitor, &self.corner, self.frame) {
                    log!("Recording indicator stopped: {e}");
                    return;
                }
            }
            wait = if !self.frame.animated {
                200
            } else if self.frame.exit.is_some() || self.frame.elapsed.as_millis() < 1160 {
                15
            } else {
                50
            };
        }
    }
}

struct Handle(HWND);

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.0);
        }
    }
}

struct Window {
    hwnd: Handle,
    size: SIZE,
    dib: Dib,
    renderer: Renderer,
    visible: bool,
}

fn origin(monitor: RECT, place: &str, size: SIZE) -> POINT {
    // Anchor the visible card, not the transparent travel and shadow area.
    let margin = (size.cx * 32 + WIDTH as i32 / 2) / WIDTH as i32;
    let card_height = (size.cy * 57 + HEIGHT as i32 / 2) / HEIGHT as i32;
    let x = if place.ends_with("right") { monitor.right - size.cx } else { monitor.left + margin };
    let y = if place.starts_with("bottom") { monitor.bottom - card_height - margin } else { monitor.top + margin };
    POINT { x, y }
}

impl Window {
    fn new(monitor: RECT) -> windows::core::Result<Self> {
        unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
            unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
        }
        unsafe {
            let module = GetModuleHandleW(None)?;
            let class = w!("HDRSnapRecordingIndicator");
            RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc), hInstance: module.into(), lpszClassName: class, ..Default::default() });
            let hwnd = Handle(CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_TRANSPARENT | WS_EX_LAYERED | WS_EX_NOACTIVATE,
                class,
                w!("HDRSnap recording"),
                WS_POPUP,
                monitor.left,
                monitor.top,
                WIDTH as i32,
                HEIGHT as i32,
                None,
                None,
                Some(module.into()),
                None,
            )?);
            // Never show an overlay that Windows cannot exclude from capture.
            SetWindowDisplayAffinity(hwnd.0, WDA_EXCLUDEFROMCAPTURE)?;
            let mut affinity = 0;
            GetWindowDisplayAffinity(hwnd.0, &mut affinity)?;
            if affinity != WDA_EXCLUDEFROMCAPTURE.0 {
                return Err(E_FAIL.into());
            }
            let dpi = GetDpiForWindow(hwnd.0).clamp(96, 480) as i32;
            let size = SIZE { cx: (WIDTH as i32 * dpi + 48) / 96, cy: (HEIGHT as i32 * dpi + 48) / 96 };
            let dib = Dib::new(size.cx, size.cy).ok_or_else(windows::core::Error::from_thread)?;
            Ok(Self { hwnd, size, dib, renderer: Renderer::new(), visible: false })
        }
    }

    fn show(&mut self, monitor: RECT, place: &str, frame: Frame) -> windows::core::Result<()> {
        let pixels = self.renderer.render(frame);
        let (w, h) = (self.size.cx as usize, self.size.cy as usize);
        let dest = origin(monitor, place, self.size);
        unsafe {
            // A top-down 32-bit DIB has no padding between scanlines.
            let out = std::slice::from_raw_parts_mut(self.dib.bits, w * h * 4);
            if (w, h) == (WIDTH, HEIGHT) {
                out.copy_from_slice(pixels);
            } else {
                for (i, pixel) in out.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                    let src = 4 * ((i / w * HEIGHT / h) * WIDTH + i % w * WIDTH / w);
                    pixel.copy_from_slice(&pixels[src..src + 4]);
                }
            }
            let blend =
                BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8, BlendFlags: 0 };
            UpdateLayeredWindow(
                self.hwnd.0,
                None,
                Some(&dest),
                Some(&self.size),
                Some(self.dib.dc),
                Some(&POINT::default()),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            )?;
            if !self.visible {
                let _ = ShowWindow(self.hwnd.0, SW_SHOWNOACTIVATE);
                self.visible = true;
                log!(
                    "Recording indicator visible at {},{} ({}x{}, {} fps, excluded from capture)",
                    dest.x,
                    dest.y,
                    frame.width,
                    frame.height,
                    frame.fps
                );
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn anchors_visible_card_on_negative_coordinate_display() {
        let monitor = RECT { left: -1920, top: -200, right: 0, bottom: 880 };
        let size = SIZE { cx: WIDTH as i32, cy: HEIGHT as i32 };
        for (place, x, y) in
            [("top_left", -1888, -168), ("top_right", -222, -168), ("bottom_left", -1888, 791), ("bottom_right", -222, 791)]
        {
            assert_eq!(origin(monitor, place, size), POINT { x, y });
        }
    }
}
