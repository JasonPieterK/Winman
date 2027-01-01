//! One HTTPS GET, with Windows' own client and its proxy settings.

use std::ffi::c_void;
use std::io::Write as _;
use std::path::Path;

use windows::Win32::Networking::WinHttp::{
    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_ADDREQ_FLAG_ADD, WINHTTP_FLAG_SECURE,
    WINHTTP_QUERY_CONTENT_LENGTH, WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE,
    WinHttpAddRequestHeaders, WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest,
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
    let mut body = Vec::new();
    fetch(url, 0, |_, _, chunk| {
        body.extend_from_slice(chunk);
        if body.len() > limit {
            return Err("The download is larger than a release can be.".to_owned());
        }
        Ok(())
    })?;
    Ok(body)
}

/// Read `url` into the file `to`, carrying on from what an earlier try left
/// there, and give the whole file. A try that breaks off keeps its part.
/// `progress` is told the bytes so far and in all (0 when not known).
pub fn download(
    url: &str,
    limit: usize,
    to: &Path,
    mut progress: impl FnMut(u64, u64),
) -> Result<Vec<u8>, String> {
    let had = std::fs::metadata(to).map_or(0, |m| m.len());
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(to)
        .map_err(|e| e.to_string())?;
    let mut size = had;
    let mut whole = 0;
    fetch(url, had, |partial, length, chunk| {
        // The server sent the whole file again: start over.
        if !partial && size == had && had > 0 {
            file.set_len(0).map_err(|e| e.to_string())?;
            size = 0;
        }
        size += chunk.len() as u64;
        if size > limit as u64 {
            return Err("The download is larger than a release can be.".to_owned());
        }
        file.write_all(chunk).map_err(|e| e.to_string())?;
        whole = match length {
            0 => 0,
            n if partial => had + n,
            n => n,
        };
        progress(size, whole);
        Ok(())
    })
    // 416: the part already holds everything.
    .or_else(|e| {
        (had > 0 && e == "The server answered 416.")
            .then_some(())
            .ok_or(e)
    })?;
    if size < whole {
        return Err("The download ended early.".to_owned());
    }
    std::fs::read(to).map_err(|e| e.to_string())
}

/// One GET from byte `from` on. `take` is told whether the answer is only the
/// rest of the file, how long it is, and each piece of it.
fn fetch(
    url: &str,
    from: u64,
    mut take: impl FnMut(bool, u64, &[u8]) -> Result<(), String>,
) -> Result<(), String> {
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
        if from > 0 {
            let range: Vec<u16> = format!("Range: bytes={from}-").encode_utf16().collect();
            WinHttpAddRequestHeaders(request.0, &range, WINHTTP_ADDREQ_FLAG_ADD).map_err(fail)?;
        }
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
        let partial = status == 206;
        if status != 200 && !(partial && from > 0) {
            return Err(format!("The server answered {status}."));
        }
        let mut length = 0u32;
        let mut size = 4u32;
        // Not every answer says how long it is.
        if WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_CONTENT_LENGTH | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&raw mut length).cast()),
            &mut size,
            &mut index,
        )
        .is_err()
        {
            length = 0;
        }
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
                return Ok(());
            }
            take(partial, u64::from(length), &chunk[..read as usize])?;
        }
    }
}
