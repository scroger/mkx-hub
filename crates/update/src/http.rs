//! Synchronous WinHTTP on the background worker. Automatic redirects disabled.
//! Release assets may follow one validated hop to GitHub storage.
use super::check::{Endpoint, Metadata};
use std::ffi::c_void;
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};
use windows_sys::Win32::Networking::WinHttp::*;

struct Handle(*mut c_void);
impl Handle {
    fn new(raw: *mut c_void) -> Option<Self> {
        (!raw.is_null()).then_some(Self(raw))
    }
}
impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: sole owner of a non-null synchronous WinHTTP handle.
        unsafe {
            WinHttpCloseHandle(self.0);
        }
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

pub(super) fn get(which: Endpoint) -> Option<Metadata> {
    let (host, path) = match which {
        Endpoint::Stable => ("api.github.com", "/repos/scroger/mkx-hub/releases/latest"),
        Endpoint::List => (
            "api.github.com",
            "/repos/scroger/mkx-hub/releases?per_page=30",
        ),
        Endpoint::Redirect => ("github.com", "/scroger/mkx-hub/releases/latest"),
    };
    let response = request(host, path, 0)?;
    if which == Endpoint::Redirect {
        if !response.redirect() {
            return None;
        }
        return Some(Metadata::Data(
            response.header(WINHTTP_QUERY_LOCATION)?.into_bytes(),
        ));
    }
    if which == Endpoint::Stable && response.status == 404 {
        return Some(Metadata::StableNotFound);
    }
    if response.status != 200 {
        return None;
    }
    let mut body = Vec::new();
    response
        .copy(&mut body, Duration::from_secs(15), 2 * 1024 * 1024)
        .ok()?;
    Some(Metadata::Data(body))
}

struct Response {
    request: Handle,
    _connection: Handle,
    _session: Handle,
    status: u32,
    started: Instant,
}

fn request(host: &str, path: &str, offset: u64) -> Option<Response> {
    let headers = if offset > 0 {
        wide(&format!("Range: bytes={offset}-\r\n"))
    } else {
        wide("")
    };
    let ua = wide(concat!("MKX-Hub/", env!("CARGO_PKG_VERSION")));
    let started = Instant::now();
    // SAFETY: use only NUL-terminated inputs, synchronous calls, and
    // byte counts within the respective buffers. Handles drop in reverse order.
    unsafe {
        let session = Handle::new(WinHttpOpen(
            ua.as_ptr(),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            null(),
            null(),
            0,
        ))?;
        if WinHttpSetTimeouts(session.0, 3000, 4000, 4000, 5000) == 0 {
            return None;
        }
        let connection = Handle::new(WinHttpConnect(session.0, wide(host).as_ptr(), 443, 0))?;
        let request = Handle::new(WinHttpOpenRequest(
            connection.0,
            wide("GET").as_ptr(),
            wide(path).as_ptr(),
            null(),
            null(),
            null(),
            WINHTTP_FLAG_SECURE,
        ))?;
        let disable =
            WINHTTP_DISABLE_AUTHENTICATION | WINHTTP_DISABLE_REDIRECTS | WINHTTP_DISABLE_COOKIES;
        if WinHttpSetOption(
            request.0,
            WINHTTP_OPTION_DISABLE_FEATURE,
            (&raw const disable).cast(),
            4,
        ) == 0
            || WinHttpSendRequest(
                request.0,
                headers.as_ptr(),
                (headers.len() - 1) as u32,
                null(),
                0,
                0,
                0,
            ) == 0
            || WinHttpReceiveResponse(request.0, null_mut()) == 0
        {
            return None;
        }
        let mut status = 0u32;
        let mut size = 4;
        if WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            null(),
            (&raw mut status).cast(),
            &mut size,
            null_mut(),
        ) == 0
        {
            return None;
        }
        Some(Response {
            request,
            _connection: connection,
            _session: session,
            status,
            started,
        })
    }
}

impl Response {
    fn redirect(&self) -> bool {
        matches!(self.status, 301 | 302 | 303 | 307 | 308)
    }
    fn header(&self, which: u32) -> Option<String> {
        let mut buf = [0u16; 4096];
        let mut size = size_of_val(&buf) as u32;
        // SAFETY: size describes the writable buffer in bytes.
        if unsafe {
            WinHttpQueryHeaders(
                self.request.0,
                which,
                null(),
                buf.as_mut_ptr().cast(),
                &mut size,
                null_mut(),
            )
        } == 0
        {
            return None;
        }
        String::from_utf16(&buf[..size as usize / 2]).ok()
    }
    fn copy(
        &self,
        out: &mut dyn std::io::Write,
        timeout: Duration,
        limit: u64,
    ) -> std::io::Result<u64> {
        use std::io::ErrorKind;
        let mut total = 0;
        let mut buf = [0u8; 32768];
        while self.started.elapsed() < timeout {
            let mut n = 0;
            // SAFETY: synchronous read into a live buffer of the supplied length.
            if unsafe {
                WinHttpReadData(
                    self.request.0,
                    buf.as_mut_ptr().cast(),
                    buf.len() as u32,
                    &mut n,
                )
            } == 0
            {
                return Err(ErrorKind::ConnectionReset.into());
            }
            if n == 0 {
                return Ok(total);
            }
            total += u64::from(n);
            if total > limit {
                return Err(ErrorKind::InvalidData.into());
            }
            out.write_all(&buf[..n as usize])?;
        }
        Err(ErrorKind::TimedOut.into())
    }
}

pub(super) fn asset(
    version: &str,
    name: &str,
    offset: u64,
    out: &mut dyn std::io::Write,
) -> std::io::Result<()> {
    use std::io::ErrorKind::{ConnectionReset, InvalidData, UnexpectedEof, Unsupported};
    let path = format!("/scroger/mkx-hub/releases/download/v{version}/{name}");
    let mut r = request("github.com", &path, offset).ok_or(ConnectionReset)?;
    if r.redirect() {
        let url = r.header(WINHTTP_QUERY_LOCATION).ok_or(InvalidData)?;
        let (host, path) = super::transfer::redirect(&url).ok_or(InvalidData)?;
        r = request(host, path, offset).ok_or(ConnectionReset)?;
    }
    if offset > 0 && matches!(r.status, 200 | 416) {
        return Err(Unsupported.into());
    }
    let length = r
        .header(WINHTTP_QUERY_CONTENT_LENGTH)
        .and_then(|v| v.parse::<u64>().ok());
    let expected = match (offset, r.status) {
        (0, 200) => length,
        (_, 206) if offset > 0 => {
            let value = r.header(WINHTTP_QUERY_CONTENT_RANGE).ok_or(InvalidData)?;
            let remaining = super::transfer::remaining(&value, offset).ok_or(InvalidData)?;
            if length.is_some_and(|n| n != remaining) {
                return Err(InvalidData.into());
            }
            Some(remaining)
        }
        _ => return Err(InvalidData.into()),
    };
    let written = r.copy(out, Duration::from_secs(180), expected.unwrap_or(u64::MAX))?;
    if expected.is_some_and(|n| n != written) {
        return Err(UnexpectedEof.into());
    }
    Ok(())
}
