//! A small upload, to see if the upload cap holds. Sends only zeros.

use std::ffi::c_void;
use std::io::{self, BufRead, Write};
use std::time::Instant;

use windows::Win32::Networking::WinHttp::{
    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE, WINHTTP_QUERY_FLAG_NUMBER,
    WINHTTP_QUERY_STATUS_CODE, WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest,
    WinHttpQueryHeaders, WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetTimeouts,
    WinHttpWriteData,
};
use windows::core::{PCWSTR, w};

/// Cloudflare's public speed test, which accepts and discards uploads.
pub const HOST: &str = "speed.cloudflare.com";

const CHUNK: usize = 64 * 1024;
const LARGEST: usize = 50 * 1024 * 1024;

struct Handle(*mut c_void);

impl Handle {
    fn new(raw: *mut c_void) -> io::Result<Self> {
        if raw.is_null() {
            Err(io::Error::last_os_error())
        } else {
            Ok(Self(raw))
        }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: the handle came from WinHTTP and is closed once.
        let _ = unsafe { WinHttpCloseHandle(self.0) };
    }
}

/// Upload `bytes` zeros and return bytes per second.
fn upload(bytes: usize) -> io::Result<f64> {
    let failed = |e: windows::core::Error| io::Error::other(e.message());
    // SAFETY: constant strings; every returned handle is checked and owned.
    let session = Handle::new(unsafe {
        WinHttpOpen(
            w!("conn-proof"),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        )
    })?;
    // SAFETY: the session is open.
    unsafe { WinHttpSetTimeouts(session.0, 15_000, 15_000, 60_000, 60_000) }.map_err(failed)?;
    // SAFETY: the session is open and the host is a constant string.
    let connection =
        Handle::new(unsafe { WinHttpConnect(session.0, w!("speed.cloudflare.com"), 443, 0) })?;
    // SAFETY: the connection is open.
    let request = Handle::new(unsafe {
        WinHttpOpenRequest(
            connection.0,
            w!("POST"),
            w!("/__up"),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        )
    })?;
    let total = u32::try_from(bytes).map_err(|_| io::Error::other("too large"))?;
    let zeros = vec![0u8; CHUNK];
    let start = Instant::now();
    // SAFETY: the request is open; no headers or body are passed here.
    unsafe { WinHttpSendRequest(request.0, None, None, 0, total, 0) }.map_err(failed)?;
    let mut left = bytes;
    while left > 0 {
        let size = u32::try_from(left.min(CHUNK)).expect("a chunk is small");
        let mut written = 0;
        // SAFETY: `zeros` holds at least `size` bytes.
        unsafe { WinHttpWriteData(request.0, Some(zeros.as_ptr().cast()), size, &mut written) }
            .map_err(failed)?;
        if written == 0 {
            return Err(io::Error::other("upload stalled"));
        }
        left = left.saturating_sub(written as usize);
    }
    // SAFETY: the request was sent in full.
    unsafe { WinHttpReceiveResponse(request.0, std::ptr::null_mut()) }.map_err(failed)?;
    let seconds = start.elapsed().as_secs_f64();

    let mut status = 0u32;
    let mut length = 4u32;
    // SAFETY: `status` is a four byte number and `length` says so.
    unsafe {
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some(std::ptr::from_mut(&mut status).cast()),
            &mut length,
            std::ptr::null_mut(),
        )
    }
    .map_err(failed)?;
    if status != 200 {
        return Err(io::Error::other(format!("server answered {status}")));
    }
    Ok(bytes as f64 / seconds)
}

/// Upload when told. Answers `rate <bytes per second>` or `err <why>`.
pub fn worker() -> io::Result<()> {
    let mut out = io::stdout();
    for line in io::stdin().lock().lines() {
        let line = line?;
        let Some(bytes) = line
            .strip_prefix("send ")
            .and_then(|v| v.parse::<usize>().ok())
        else {
            break;
        };
        match upload(bytes.min(LARGEST)) {
            Ok(rate) => writeln!(out, "rate {rate}")?,
            Err(e) => writeln!(out, "err {e}")?,
        }
    }
    Ok(())
}
