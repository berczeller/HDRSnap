//! Bounded HTTPS downloads using Windows' proxy and certificate settings.

use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Networking::WinHttp::*;

struct Handle(*mut core::ffi::c_void);

impl Drop for Handle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _ = WinHttpCloseHandle(self.0);
            }
        }
    }
}

fn last_error(what: &str) -> String {
    format!("{what} failed: {}", windows::core::Error::from_thread().message())
}

fn cdn(url: &str) -> Result<(&str, &str), String> {
    if let Some((host, path)) = url.strip_prefix("https://").and_then(|s| s.split_once('/')) {
        if matches!(host, "objects.githubusercontent.com" | "release-assets.githubusercontent.com") && !path.is_empty() {
            return Ok((host, path));
        }
    }
    Err("Unexpected GitHub download redirect".into())
}

pub(super) fn get(host: &str, path: &str, limit: usize) -> Result<Vec<u8>, String> {
    unsafe {
        let agent = HSTRING::from(concat!("HDRSnap/", env!("CARGO_PKG_VERSION")));
        let session = Handle(WinHttpOpen(&agent, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0));
        if session.0.is_null() {
            return Err(last_error("Opening a connection"));
        }
        WinHttpSetTimeouts(session.0, 10_000, 10_000, 15_000, 60_000).map_err(|e| e.to_string())?;
        let connect = Handle(WinHttpConnect(session.0, &HSTRING::from(host), 443, 0));
        if connect.0.is_null() {
            return Err(last_error("Connecting to GitHub"));
        }
        let request = Handle(WinHttpOpenRequest(
            connect.0,
            w!("GET"),
            &HSTRING::from(path),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        ));
        if request.0.is_null() {
            return Err(last_error("Creating the request"));
        }
        WinHttpSetOption(Some(request.0), WINHTTP_OPTION_DISABLE_FEATURE, Some(&WINHTTP_DISABLE_REDIRECTS.to_ne_bytes()))
            .map_err(|e| e.to_string())?;
        WinHttpSendRequest(request.0, None, None, 0, 0, 0).map_err(|e| format!("GitHub request failed: {e}"))?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut()).map_err(|e| format!("No response from GitHub: {e}"))?;
        let mut status = 0u32;
        let mut len = 4u32;
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some(&mut status as *mut _ as *mut _),
            &mut len,
            std::ptr::null_mut(),
        )
        .map_err(|e| e.to_string())?;
        match status {
            200 => {}
            // GitHub release assets use one signed redirect. Never follow redirects from the CDN.
            301 | 302 | 303 | 307 | 308 if host == "github.com" => {
                let mut buf = [0u16; 8192];
                let mut len = std::mem::size_of_val(&buf) as u32;
                WinHttpQueryHeaders(
                    request.0,
                    WINHTTP_QUERY_LOCATION,
                    PCWSTR::null(),
                    Some(buf.as_mut_ptr().cast()),
                    &mut len,
                    std::ptr::null_mut(),
                )
                .map_err(|e| format!("Missing download redirect: {e}"))?;
                let url = String::from_utf16(&buf[..len as usize / 2]).map_err(|e| e.to_string())?;
                let (host, path) = cdn(&url)?;
                return get(host, &format!("/{path}"), limit);
            }
            403 | 429 => return Err("GitHub refused the request. Try again later.".into()),
            code => return Err(format!("GitHub returned HTTP {code}")),
        }
        let mut body = Vec::new();
        let mut chunk = [0u8; 32 * 1024];
        loop {
            let mut read = 0;
            WinHttpReadData(request.0, chunk.as_mut_ptr().cast(), chunk.len() as u32, &mut read)
                .map_err(|e| format!("Download interrupted: {e}"))?;
            if read == 0 {
                return Ok(body);
            }
            if body.len() + read as usize > limit {
                return Err("GitHub download too large".into());
            }
            body.extend_from_slice(&chunk[..read as usize]);
        }
    }
}

#[test]
fn only_github_asset_redirects() {
    assert!(cdn("https://release-assets.githubusercontent.com/name").is_ok());
    assert!(cdn("http://release-assets.githubusercontent.com/name").is_err());
    assert!(cdn("https://objects.githubusercontent.com.example.org/name").is_err());
    assert!(cdn("https://github.com/name").is_err());
}
