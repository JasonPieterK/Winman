//! One HTTPS GET, with Windows' own client and its proxy settings.

use std::ffi::c_void;

use windows::Win32::Networking::WinHttp::{
    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE, WINHTTP_QUERY_FLAG_NUMBER,
    WINHTTP_QUERY_STATUS_CODE, WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest,
    WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest,
    WinHttpSetTimeouts,
};
use windows::core::{HSTRING, PCWSTR, w};

struct Handle(*mut c_void);

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: opened by us, closed once.
        let _ = unsafe { WinHttpCloseHandle(self.0) };
    }
}

fn opened(handle: *mut c_void) -> Result<Handle, String> {
    if handle.is_null() {
        Err(windows::core::Error::from_thread().message())
    } else {
        Ok(Handle(handle))
    }
}

/// Host, port and path of an `https` address.
pub fn split(url: &str) -> Option<(&str, u16, &str)> {
    let rest = url.strip_prefix("https://")?;
    let (host, path) = match rest.find('/') {
        Some(at) => (&rest[..at], &rest[at..]),
        None => (rest, "/"),
    };
    let (host, port) = match host.split_once(':') {
        Some((host, port)) => (host, port.parse().ok()?),
        None => (host, 443),
    };
    (!host.is_empty() && !host.contains('@')).then_some((host, port, path))
}

/// Read what is at `url`, refusing anything longer than `limit` bytes.
pub fn get(url: &str, limit: usize) -> Result<Vec<u8>, String> {
    let (host, port, path) = split(url).ok_or("Not a secure web address.")?;
    let fail = |e: windows::core::Error| e.message();
    // SAFETY: every handle is checked, and each string lives for its call.
    unsafe {
        let session = opened(WinHttpOpen(
            w!("Conn"),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        ))?;
        WinHttpSetTimeouts(session.0, 10_000, 10_000, 15_000, 30_000).map_err(fail)?;
        let connection = opened(WinHttpConnect(session.0, &HSTRING::from(host), port, 0))?;
        // Windows refuses a redirect from https to http by default.
        let request = opened(WinHttpOpenRequest(
            connection.0,
            w!("GET"),
            &HSTRING::from(path),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        ))?;
        WinHttpSendRequest(request.0, None, None, 0, 0, 0).map_err(fail)?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut()).map_err(fail)?;
        let mut status = 0u32;
        let mut size = 4u32;
        let mut index = 0u32;
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&raw mut status).cast()),
            &mut size,
            &mut index,
        )
        .map_err(fail)?;
        if status != 200 {
            return Err(format!("The server answered {status}."));
        }
        let mut body = Vec::new();
        let mut chunk = vec![0u8; 65536];
        loop {
            let mut read = 0;
            WinHttpReadData(
                request.0,
                chunk.as_mut_ptr().cast(),
                chunk.len() as u32,
                &mut read,
            )
            .map_err(fail)?;
            if read == 0 {
                return Ok(body);
            }
            body.extend_from_slice(&chunk[..read as usize]);
            if body.len() > limit {
                return Err("The download is larger than a release can be.".to_owned());
            }
        }
    }
}
