//! Small Win32 helpers: log file, clipboard, autostart, strings, time.

use hdrsnap_core::imageio::RgbImage;
use hdrsnap_core::settings::Settings;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use windows::core::{w, BOOL, GUID, HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, GlobalFree, HANDLE, HWND, LPARAM};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::Graphics::Gdi::{BITMAPINFOHEADER, BI_RGB};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::Memory::*;
use windows::Win32::System::Ole::CF_DIB;
use windows::Win32::System::Registry::*;
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// Folder of HDRSnap.exe.
pub fn exe_dir() -> PathBuf {
    std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf)).unwrap_or_else(|| PathBuf::from("."))
}

/// Verify that Windows accepted the exclusion before displaying a capture overlay.
pub(super) fn exclude_from_capture(hwnd: HWND) -> windows::core::Result<()> {
    let mut affinity = 0;
    unsafe {
        SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE)?;
        GetWindowDisplayAffinity(hwnd, &mut affinity)?;
    }
    if affinity != WDA_EXCLUDEFROMCAPTURE.0 {
        return Err(windows::Win32::Foundation::E_FAIL.into());
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Log file (hdrsnap.log in the data folder)

static LOG: Mutex<Option<File>> = Mutex::new(None);

pub fn log_init(path: &Path) {
    let truncate = std::fs::metadata(path).map(|m| m.len() > 512 * 1024).unwrap_or(false);
    let f = OpenOptions::new().create(true).append(!truncate).write(true).truncate(truncate).open(path).ok();
    *LOG.lock().unwrap() = f;
}

pub fn log_write(msg: &str) {
    if let Ok(mut g) = LOG.lock() {
        if let Some(f) = g.as_mut() {
            let t = unsafe { GetLocalTime() };
            let _ = writeln!(
                f,
                "{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03}  {msg}",
                t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond, t.wMilliseconds
            );
            let _ = f.flush();
        }
    }
}

/// "28_10_2026_14_03_22"
pub fn timestamp() -> String {
    let t = unsafe { GetLocalTime() };
    format!("{:02}_{:02}_{:04}_{:02}_{:02}_{:02}", t.wDay, t.wMonth, t.wYear, t.wHour, t.wMinute, t.wSecond)
}

// ---------------------------------------------------------------------------
// Output folders

fn known_folder(id: &GUID) -> Option<PathBuf> {
    unsafe {
        let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const _));
        s.map(PathBuf::from)
    }
}

/// Where screenshots go: the chosen folder, or Pictures (which may be redirected, e.g. to OneDrive).
pub fn screenshots_dir(s: &Settings, exe_dir: &Path) -> PathBuf {
    s.output_dir(exe_dir, &known_folder(&FOLDERID_Pictures).unwrap_or_else(|| exe_dir.join("Screenshots")))
}

/// Where recordings go: the chosen folder, or Videos.
pub fn recordings_dir(s: &Settings, exe_dir: &Path) -> PathBuf {
    s.video_output_dir(exe_dir, &known_folder(&FOLDERID_Videos).unwrap_or_else(|| exe_dir.join("Recordings")))
}

// ---------------------------------------------------------------------------
// Name of the app being captured

fn class_name(h: HWND) -> String {
    let mut buf = [0u16; 128];
    let n = unsafe { GetClassNameW(h, &mut buf) } as usize;
    String::from_utf16_lossy(&buf[..n])
}

/// The taskbar and the flyout with hidden tray icons.
pub fn is_taskbar(h: HWND) -> bool {
    ["Shell_TrayWnd", "Shell_SecondaryTrayWnd", "NotifyIconOverflowWindow", "TopLevelWindowForOverflowXamlIsland"]
        .contains(&class_name(h).as_str())
}

fn process_id(h: HWND) -> u32 {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
    pid
}

fn exe_stem(pid: u32) -> Option<String> {
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let r = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len);
        let _ = CloseHandle(process);
        r.ok()?;
        Path::new(&String::from_utf16_lossy(&buf[..len as usize])).file_stem().map(|s| s.to_string_lossy().into_owned())
    }
}

/// Store apps are drawn inside ApplicationFrameHost.exe: find the app's own process.
fn hosted_process(frame: HWND) -> Option<u32> {
    unsafe extern "system" fn child(h: HWND, lp: LPARAM) -> BOOL {
        unsafe {
            let found = &mut *(lp.0 as *mut (u32, u32));
            let pid = process_id(h);
            if pid != 0 && pid != found.0 {
                found.1 = pid;
            }
            BOOL::from(found.1 == 0)
        }
    }
    let mut found = (process_id(frame), 0u32);
    unsafe {
        let _ = EnumChildWindows(Some(frame), Some(child), LPARAM(&mut found as *mut _ as isize));
    }
    (found.1 != 0).then_some(found.1)
}

/// First app window in z-order, for when the taskbar holds the focus.
fn top_app_window() -> Option<HWND> {
    unsafe extern "system" fn window(h: HWND, lp: LPARAM) -> BOOL {
        unsafe {
            let mut cloaked = 0u32;
            let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloaked as *mut _ as *mut _, 4);
            let tool = GetWindowLongPtrW(h, GWL_EXSTYLE) as u32 & (WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0) != 0;
            if !IsWindowVisible(h).as_bool() || IsIconic(h).as_bool() || cloaked != 0 || tool || is_taskbar(h) {
                return BOOL::from(true);
            }
            *(lp.0 as *mut Option<HWND>) = Some(h);
            BOOL::from(false)
        }
    }
    let mut found: Option<HWND> = None;
    unsafe {
        let _ = EnumWindows(Some(window), LPARAM(&mut found as *mut _ as isize));
    }
    found
}

/// Name of the .exe in use, without its extension. The desktop counts as "explorer".
pub fn active_app() -> String {
    let mut h = unsafe { GetForegroundWindow() };
    if h.is_invalid() || is_taskbar(h) {
        h = top_app_window().unwrap_or_default();
    }
    if h.is_invalid() {
        return "explorer".into();
    }
    let mut pid = process_id(h);
    if class_name(h) == "ApplicationFrameWindow" {
        pid = hosted_process(h).unwrap_or(pid);
    }
    exe_stem(pid).filter(|s| !s.trim().is_empty()).unwrap_or_else(|| "Capture".into())
}

// ---------------------------------------------------------------------------
// Windows' own colors

pub struct WindowsColors {
    pub light: bool,
    /// Lightest to darkest; the fourth is the color picked in Windows' settings.
    pub accents: [[u8; 3]; 7],
}

pub fn windows_colors() -> WindowsColors {
    let light = reg_read("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize", "AppsUseLightTheme")
        .is_some_and(|b| b.first() == Some(&1));
    let stored = reg_read("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Accent", "AccentPalette");
    let accents = match stored {
        Some(b) if b.len() >= 28 => std::array::from_fn(|i| [b[i * 4], b[i * 4 + 1], b[i * 4 + 2]]),
        // Windows' default blue.
        _ => [[153, 235, 255], [76, 194, 255], [0, 145, 248], [0, 120, 212], [0, 103, 192], [0, 62, 146], [0, 26, 104]],
    };
    WindowsColors { light, accents }
}

pub fn wide_fill(dst: &mut [u16], s: &str) {
    let n = dst.len() - 1;
    let mut i = 0;
    for c in s.encode_utf16().take(n) {
        dst[i] = c;
        i += 1;
    }
    dst[i] = 0;
}

// ---------------------------------------------------------------------------
// Clipboard (CF_DIB, 24-bit bottom-up)

pub fn copy_image_to_clipboard(hwnd: HWND, img: &RgbImage) -> windows::core::Result<()> {
    let row = (img.width * 3).div_ceil(4) * 4;
    let hdr_size = size_of::<BITMAPINFOHEADER>();
    let total = hdr_size + row * img.height;
    unsafe {
        let mem = GlobalAlloc(GMEM_MOVEABLE, total)?;
        let p = GlobalLock(mem) as *mut u8;
        if p.is_null() {
            let e = windows::core::Error::from_thread();
            let _ = GlobalFree(Some(mem));
            return Err(e);
        }
        let bih = BITMAPINFOHEADER {
            biSize: hdr_size as u32,
            biWidth: img.width as i32,
            biHeight: img.height as i32, // bottom-up
            biPlanes: 1,
            biBitCount: 24,
            biCompression: BI_RGB.0,
            biSizeImage: (row * img.height) as u32,
            ..Default::default()
        };
        std::ptr::copy_nonoverlapping(&bih as *const _ as *const u8, p, hdr_size);
        let bits = std::slice::from_raw_parts_mut(p.add(hdr_size), row * img.height);
        for y in 0..img.height {
            let src = &img.data[y * img.width * 3..(y + 1) * img.width * 3];
            let dst = &mut bits[(img.height - 1 - y) * row..(img.height - 1 - y) * row + img.width * 3];
            for (s, d) in src.as_chunks::<3>().0.iter().zip(dst.as_chunks_mut::<3>().0.iter_mut()) {
                d[0] = s[2];
                d[1] = s[1];
                d[2] = s[0];
            }
        }
        let _ = GlobalUnlock(mem);
        // Other apps (clipboard history, RDP, managers) can hold the
        // clipboard briefly; retry before giving up.
        let mut opened = OpenClipboard(Some(hwnd));
        for _ in 0..10 {
            if opened.is_ok() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(30));
            opened = OpenClipboard(Some(hwnd));
        }
        if let Err(e) = opened {
            let _ = GlobalFree(Some(mem));
            return Err(e);
        }
        let _ = EmptyClipboard();
        let r = SetClipboardData(CF_DIB.0 as u32, Some(HANDLE(mem.0)));
        let _ = CloseClipboard();
        if r.is_err() {
            let _ = GlobalFree(Some(mem));
        }
        r.map(|_| ())
    }
}

// ---------------------------------------------------------------------------
// Start with Windows (HKCU Run key, pointing at wherever the exe lives now)

const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const RUN_VALUE: &str = "HDRSnap";

/// Task Manager > Startup apps / Settings > Apps > Startup keep their own
/// on/off switch per Run entry: first byte 2 = enabled, 3 = disabled.
const STARTUP_APPROVED_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run";

/// Raw registry value under HKCU (None if missing).
pub fn reg_read(subkey: &str, value: &str) -> Option<Vec<u8>> {
    unsafe {
        let (sk, v) = (HSTRING::from(subkey), HSTRING::from(value));
        let mut size = 0u32;
        if RegGetValueW(HKEY_CURRENT_USER, &sk, &v, RRF_RT_ANY, None, None, Some(&mut size)).is_err() {
            return None;
        }
        let mut buf = vec![0u8; size as usize];
        if RegGetValueW(HKEY_CURRENT_USER, &sk, &v, RRF_RT_ANY, None, Some(buf.as_mut_ptr() as *mut _), Some(&mut size)).is_err() {
            return None;
        }
        buf.truncate(size as usize);
        Some(buf)
    }
}

/// HDRSnap is in the Run key but switched off in Windows' Startup apps list.
pub fn autostart_disabled_by_windows() -> bool {
    reg_read(STARTUP_APPROVED_KEY, RUN_VALUE).and_then(|b| b.first().copied()).map(|b| b & 1 == 1).unwrap_or(false)
}

/// Windows 11 "Use the Print screen key to open screen capture" (the
/// Snipping Tool then takes the plain Print Screen key).
pub fn print_screen_opens_snipping_tool() -> bool {
    reg_read("Control Panel\\Keyboard", "PrintScreenKeyForSnippingEnabled").map(|b| b.first().copied().unwrap_or(0) != 0).unwrap_or(false)
}

/// Turn "Start with Windows" on or off. `user_choice` = the user just
/// switched it on in HDRSnap, which also clears a "disabled" mark Windows'
/// Startup apps list may hold (otherwise the Run entry would be ignored).
/// At normal app start that mark is respected instead.
pub fn set_autostart_with(enable: bool, exe: &Path, user_choice: bool) -> Result<(), String> {
    if enable && user_choice {
        unsafe {
            let mut key = HKEY::default();
            if RegOpenKeyExW(HKEY_CURRENT_USER, &HSTRING::from(STARTUP_APPROVED_KEY), None, KEY_SET_VALUE, &mut key).is_ok() {
                let _ = RegDeleteValueW(key, &HSTRING::from(RUN_VALUE));
                let _ = RegCloseKey(key);
            }
        }
    }
    set_autostart(enable, exe)
}

pub fn set_autostart(enable: bool, exe: &Path) -> Result<(), String> {
    unsafe {
        let mut key = HKEY::default();
        let r = RegOpenKeyExW(HKEY_CURRENT_USER, &HSTRING::from(RUN_KEY), None, KEY_SET_VALUE | KEY_QUERY_VALUE, &mut key);
        if r.is_err() {
            return Err(format!("open Run key: {r:?}"));
        }
        let name = HSTRING::from(RUN_VALUE);
        let result = if enable {
            let cmd = format!("\"{}\" --autostart", exe.display());
            let wide: Vec<u16> = cmd.encode_utf16().chain(std::iter::once(0)).collect();
            let bytes = std::slice::from_raw_parts(wide.as_ptr() as *const u8, wide.len() * 2);
            let r = RegSetValueExW(key, PCWSTR(name.as_ptr()), None, REG_SZ, Some(bytes));
            if r.is_err() {
                Err(format!("set Run value: {r:?}"))
            } else {
                Ok(())
            }
        } else {
            let _ = RegDeleteValueW(key, PCWSTR(name.as_ptr()));
            Ok(())
        };
        let _ = RegCloseKey(key);
        result
    }
}

// ---------------------------------------------------------------------------
// Entry in the menu Windows opens on the desktop

const DESKTOP_MENU_KEY: &str = "Software\\Classes\\DesktopBackground\\Shell\\HDRSnap";

fn set_text(subkey: &str, name: PCWSTR, text: &str) -> Result<(), String> {
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let r = unsafe {
        RegSetKeyValueW(HKEY_CURRENT_USER, &HSTRING::from(subkey), name, REG_SZ.0, Some(wide.as_ptr() as *const _), (wide.len() * 2) as u32)
    };
    r.ok().map_err(|e| format!("write {subkey}: {e}"))
}

/// Add or remove "HDRSnap" in the desktop's right-click menu. Only the copy
/// that owns the entry removes it, so a second copy can't delete it.
pub fn set_desktop_menu(enable: bool, exe: &Path) -> Result<(), String> {
    desktop_menu_at(DESKTOP_MENU_KEY, enable, exe)
}

fn desktop_menu_at(key: &str, enable: bool, exe: &Path) -> Result<(), String> {
    let command_key = format!("{key}\\command");
    let command = format!("\"{}\" --menu", exe.display());
    if enable {
        set_text(key, PCWSTR::null(), "HDRSnap")?;
        set_text(key, w!("Icon"), &format!("\"{}\",0", exe.display()))?;
        return set_text(&command_key, PCWSTR::null(), &command);
    }
    let Some(stored) = reg_read(&command_key, "") else { return Ok(()) };
    let stored: Vec<u16> = stored.as_chunks::<2>().0.iter().map(|b| u16::from_le_bytes(*b)).take_while(|&c| c != 0).collect();
    if !String::from_utf16_lossy(&stored).eq_ignore_ascii_case(&command) {
        return Ok(());
    }
    unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(key)) }.ok().map_err(|e| format!("remove {key}: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamps_are_day_first_and_safe_in_file_names() {
        let t = timestamp();
        let parts: Vec<&str> = t.split('_').collect();
        assert_eq!(parts.iter().map(|p| p.len()).collect::<Vec<_>>(), [2, 2, 4, 2, 2, 2]);
        assert!(t.chars().all(|c| c.is_ascii_digit() || c == '_'));
    }

    #[test]
    fn process_names_have_no_path_or_extension() {
        let own = std::env::current_exe().unwrap();
        assert_eq!(exe_stem(std::process::id()).unwrap(), own.file_stem().unwrap().to_string_lossy());
        assert!(!active_app().is_empty());
    }

    #[test]
    fn windows_folders_resolve() {
        for id in [&FOLDERID_Pictures, &FOLDERID_Videos] {
            assert!(known_folder(id).unwrap().is_absolute());
        }
    }

    #[test]
    fn desktop_entry_is_only_removed_by_its_owner() {
        let key = format!("Software\\HDRSnapTest{}", std::process::id());
        let (ours, other) = (Path::new("C:\\A b\\HDRSnap.exe"), Path::new("D:\\HDRSnap.exe"));
        let present = || reg_read(&format!("{key}\\command"), "").is_some();
        desktop_menu_at(&key, true, ours).unwrap();
        assert!(present());
        desktop_menu_at(&key, false, other).unwrap();
        assert!(present());
        desktop_menu_at(&key, false, ours).unwrap();
        assert!(!present());
        assert!(reg_read(&key, "").is_none());
    }
}
