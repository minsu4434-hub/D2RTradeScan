//! Windows native `winhttp.dll` HTTPS client (TLS 1.3, no redirects, no cookies, bounded streaming reads).
//! Loaded dynamically from `System32\winhttp.dll` with zero external DLLs or C compiler dependencies.

use libloading::Library;
use std::ffi::c_void;
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, Instant};
use url::Url;

type HInternet = *mut c_void;
type Dword = u32;
type Bool = i32;
type Word = u16;
type Lpcwstr = *const u16;

const WINHTTP_ACCESS_TYPE_NO_PROXY: Dword = 1;
const WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY: Dword = 4;
const WINHTTP_FLAG_SECURE: Dword = 0x0080_0000;
const WINHTTP_OPTION_DISABLE_FEATURE: Dword = 63;
const WINHTTP_DISABLE_COOKIES: Dword = 0x0000_0001;
const WINHTTP_DISABLE_REDIRECTS: Dword = 0x0000_0002;
const WINHTTP_OPTION_DECOMPRESSION: Dword = 118;
const WINHTTP_DECOMPRESSION_FLAG_ALL: Dword = 0x0000_0003; // gzip + deflate
const WINHTTP_QUERY_STATUS_CODE: Dword = 19;
const WINHTTP_QUERY_CONTENT_TYPE: Dword = 1;
const WINHTTP_QUERY_CUSTOM: Dword = 65535;
const WINHTTP_QUERY_FLAG_NUMBER: Dword = 0x2000_0000;
const WINHTTP_ADDREQ_FLAG_ADD: Dword = 0x2000_0000;
const WINHTTP_ADDREQ_FLAG_REPLACE: Dword = 0x8000_0000;

type FnWinHttpOpen = unsafe extern "system" fn(Lpcwstr, Dword, Lpcwstr, Lpcwstr, Dword) -> HInternet;
type FnWinHttpConnect = unsafe extern "system" fn(HInternet, Lpcwstr, Word, Dword) -> HInternet;
type FnWinHttpOpenRequest =
    unsafe extern "system" fn(HInternet, Lpcwstr, Lpcwstr, Lpcwstr, Lpcwstr, *const Lpcwstr, Dword) -> HInternet;
type FnWinHttpSetTimeouts = unsafe extern "system" fn(HInternet, i32, i32, i32, i32) -> Bool;
type FnWinHttpSetOption = unsafe extern "system" fn(HInternet, Dword, *const c_void, Dword) -> Bool;
type FnWinHttpAddRequestHeaders = unsafe extern "system" fn(HInternet, Lpcwstr, Dword, Dword) -> Bool;
type FnWinHttpSendRequest =
    unsafe extern "system" fn(HInternet, Lpcwstr, Dword, *const c_void, Dword, Dword, usize) -> Bool;
type FnWinHttpReceiveResponse = unsafe extern "system" fn(HInternet, *mut c_void) -> Bool;
type FnWinHttpQueryHeaders =
    unsafe extern "system" fn(HInternet, Dword, Lpcwstr, *mut c_void, *mut Dword, *mut Dword) -> Bool;
type FnWinHttpQueryDataAvailable = unsafe extern "system" fn(HInternet, *mut Dword) -> Bool;
type FnWinHttpReadData = unsafe extern "system" fn(HInternet, *mut c_void, Dword, *mut Dword) -> Bool;
type FnWinHttpCloseHandle = unsafe extern "system" fn(HInternet) -> Bool;

struct WinHttpApi {
    _lib: Library,
    open: FnWinHttpOpen,
    connect: FnWinHttpConnect,
    open_request: FnWinHttpOpenRequest,
    set_timeouts: FnWinHttpSetTimeouts,
    set_option: FnWinHttpSetOption,
    add_request_headers: FnWinHttpAddRequestHeaders,
    send_request: FnWinHttpSendRequest,
    receive_response: FnWinHttpReceiveResponse,
    query_headers: FnWinHttpQueryHeaders,
    query_data_available: FnWinHttpQueryDataAvailable,
    read_data: FnWinHttpReadData,
    close_handle: FnWinHttpCloseHandle,
}

static API: OnceLock<Result<WinHttpApi, String>> = OnceLock::new();

fn load_api() -> Result<&'static WinHttpApi, String> {
    let res = API.get_or_init(|| unsafe {
        let lib = Library::new(r"C:\Windows\System32\winhttp.dll")
            .or_else(|_| Library::new("winhttp.dll"))
            .map_err(|e| format!("winhttp.dll load failed: {e}"))?;
        macro_rules! sym {
            ($name:literal, $ty:ty) => {{
                let s: libloading::Symbol<$ty> = lib
                    .get($name)
                    .map_err(|e| format!("missing winhttp symbol: {e}"))?;
                *s
            }};
        }
        Ok(WinHttpApi {
            open: sym!(b"WinHttpOpen\0", FnWinHttpOpen),
            connect: sym!(b"WinHttpConnect\0", FnWinHttpConnect),
            open_request: sym!(b"WinHttpOpenRequest\0", FnWinHttpOpenRequest),
            set_timeouts: sym!(b"WinHttpSetTimeouts\0", FnWinHttpSetTimeouts),
            set_option: sym!(b"WinHttpSetOption\0", FnWinHttpSetOption),
            add_request_headers: sym!(b"WinHttpAddRequestHeaders\0", FnWinHttpAddRequestHeaders),
            send_request: sym!(b"WinHttpSendRequest\0", FnWinHttpSendRequest),
            receive_response: sym!(b"WinHttpReceiveResponse\0", FnWinHttpReceiveResponse),
            query_headers: sym!(b"WinHttpQueryHeaders\0", FnWinHttpQueryHeaders),
            query_data_available: sym!(b"WinHttpQueryDataAvailable\0", FnWinHttpQueryDataAvailable),
            read_data: sym!(b"WinHttpReadData\0", FnWinHttpReadData),
            close_handle: sym!(b"WinHttpCloseHandle\0", FnWinHttpCloseHandle),
            _lib: lib,
        })
    });
    res.as_ref().map_err(Clone::clone)
}

struct HandleGuard {
    api: &'static WinHttpApi,
    raw: HInternet,
}

impl Drop for HandleGuard {
    fn drop(&mut self) {
        if !self.raw.is_null() {
            unsafe {
                (self.api.close_handle)(self.raw);
            }
        }
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

#[derive(Debug)]
pub struct HttpResponse {
    pub status: u16,
    pub content_type: String,
    pub cf_mitigated: bool,
    pub body: Vec<u8>,
    pub exceeded_limit: bool,
}

fn query_header_string(api: &WinHttpApi, req: HInternet, level: Dword, custom_name: Option<&str>) -> Option<String> {
    let name_w = custom_name.map(wide);
    let name_ptr = name_w.as_ref().map_or(ptr::null(), |v| v.as_ptr());
    let mut buf_bytes: Dword = 0;
    unsafe {
        (api.query_headers)(req, level, name_ptr, ptr::null_mut(), &mut buf_bytes, ptr::null_mut());
    }
    if buf_bytes == 0 || buf_bytes > 65536 {
        return None;
    }
    let mut u16_buf = vec![0u16; (buf_bytes as usize / 2) + 2];
    let mut len = (u16_buf.len() * 2) as Dword;
    let ok = unsafe {
        (api.query_headers)(
            req,
            level,
            name_ptr,
            u16_buf.as_mut_ptr() as *mut c_void,
            &mut len,
            ptr::null_mut(),
        )
    };
    if ok == 0 {
        return None;
    }
    let units = (len as usize) / 2;
    let slice = &u16_buf[..units.min(u16_buf.len())];
    let trimmed = slice.iter().take_while(|&&c| c != 0).copied().collect::<Vec<u16>>();
    Some(String::from_utf16_lossy(&trimmed))
}

fn check_cancel_deadline(
    cancel: Option<&AtomicBool>,
    deadline: Instant,
    max_ms: i32,
) -> Result<i32, String> {
    if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
        return Err("cancelled".into());
    }
    let now = Instant::now();
    if now >= deadline {
        return Err("deadline exceeded".into());
    }
    let rem = deadline.saturating_duration_since(now).as_millis();
    let clamped = (rem.min(max_ms.max(100) as u128) as i32).max(100);
    Ok(clamped)
}

pub fn request(
    method: &str,
    url_str: &str,
    headers: &[(&str, &str)],
    body: Option<&[u8]>,
    max_bytes: usize,
    no_proxy: bool,
    timeout_ms: i32,
) -> Result<HttpResponse, String> {
    request_with_cancel(method, url_str, headers, body, max_bytes, no_proxy, timeout_ms, None)
}

pub fn request_with_cancel(
    method: &str,
    url_str: &str,
    headers: &[(&str, &str)],
    body: Option<&[u8]>,
    max_bytes: usize,
    no_proxy: bool,
    timeout_ms: i32,
    cancel: Option<&AtomicBool>,
) -> Result<HttpResponse, String> {
    let total_ms = timeout_ms.max(1000);
    let deadline = Instant::now() + Duration::from_millis(total_ms as u64);
    let rem0 = check_cancel_deadline(cancel, deadline, total_ms)?;
    let api = load_api()?;
    let parsed = Url::parse(url_str).map_err(|e| format!("invalid url: {e}"))?;
    let is_https = match parsed.scheme() {
        "https" => true,
        "http" => false,
        other => return Err(format!("unsupported scheme: {other}")),
    };
    let host = parsed.host_str().ok_or("missing host")?;
    let port = parsed.port_or_known_default().unwrap_or(if is_https { 443 } else { 80 });
    let path_and_query = match parsed.query() {
        Some(q) => format!("{}?{q}", parsed.path()),
        None => parsed.path().to_string(),
    };

    let ua = headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("user-agent"))
        .map(|(_, v)| *v)
        .unwrap_or("D2RTradeScan/1.0 (local personal use)");
    let ua_w = wide(ua);
    let access = if no_proxy {
        WINHTTP_ACCESS_TYPE_NO_PROXY
    } else {
        WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY
    };
    let session = unsafe { (api.open)(ua_w.as_ptr(), access, ptr::null(), ptr::null(), 0) };
    if session.is_null() {
        return Err("WinHttpOpen failed".into());
    }
    let _session_guard = HandleGuard { api, raw: session };
    unsafe {
        (api.set_timeouts)(session, rem0, rem0, rem0, rem0);
    }

    let host_w = wide(host);
    let conn = unsafe { (api.connect)(session, host_w.as_ptr(), port, 0) };
    if conn.is_null() {
        return Err("WinHttpConnect failed".into());
    }
    let _conn_guard = HandleGuard { api, raw: conn };

    let method_w = wide(method);
    let path_w = wide(&path_and_query);
    let flags = if is_https { WINHTTP_FLAG_SECURE } else { 0 };
    let req = unsafe {
        (api.open_request)(
            conn,
            method_w.as_ptr(),
            path_w.as_ptr(),
            ptr::null(),
            ptr::null(),
            ptr::null(),
            flags,
        )
    };
    if req.is_null() {
        return Err("WinHttpOpenRequest failed".into());
    }
    let _req_guard = HandleGuard { api, raw: req };

    // Disable automatic redirects & cookies (strict no-redirect / anonymous policy)
    let disable_flags: Dword = WINHTTP_DISABLE_REDIRECTS | WINHTTP_DISABLE_COOKIES;
    unsafe {
        (api.set_option)(
            req,
            WINHTTP_OPTION_DISABLE_FEATURE,
            (&disable_flags as *const Dword) as *const c_void,
            std::mem::size_of::<Dword>() as Dword,
        );
        let decomp: Dword = WINHTTP_DECOMPRESSION_FLAG_ALL;
        (api.set_option)(
            req,
            WINHTTP_OPTION_DECOMPRESSION,
            (&decomp as *const Dword) as *const c_void,
            std::mem::size_of::<Dword>() as Dword,
        );
    }

    for &(k, v) in headers {
        if k.eq_ignore_ascii_case("user-agent") {
            continue;
        }
        let line = format!("{k}: {v}\r\n");
        let line_w = wide(&line);
        unsafe {
            (api.add_request_headers)(
                req,
                line_w.as_ptr(),
                (line_w.len() - 1) as Dword,
                WINHTTP_ADDREQ_FLAG_ADD | WINHTTP_ADDREQ_FLAG_REPLACE,
            );
        }
    }

    let rem_send = check_cancel_deadline(cancel, deadline, total_ms)?;
    unsafe { (api.set_timeouts)(req, rem_send, rem_send, rem_send, rem_send); }
    let (body_ptr, body_len) = match body {
        Some(b) if !b.is_empty() => (b.as_ptr() as *const c_void, b.len() as Dword),
        _ => (ptr::null(), 0),
    };
    let sent = unsafe {
        (api.send_request)(req, ptr::null(), 0, body_ptr, body_len, body_len, 0)
    };
    if sent == 0 {
        return Err("WinHttpSendRequest failed".into());
    }
    let rem_recv = check_cancel_deadline(cancel, deadline, total_ms)?;
    unsafe { (api.set_timeouts)(req, rem_recv, rem_recv, rem_recv, rem_recv); }
    let recvd = unsafe { (api.receive_response)(req, ptr::null_mut()) };
    if recvd == 0 {
        return Err("WinHttpReceiveResponse failed".into());
    }
    check_cancel_deadline(cancel, deadline, total_ms)?;

    let mut status_num: Dword = 0;
    let mut status_len: Dword = std::mem::size_of::<Dword>() as Dword;
    let ok_st = unsafe {
        (api.query_headers)(
            req,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            ptr::null(),
            (&mut status_num as *mut Dword) as *mut c_void,
            &mut status_len,
            ptr::null_mut(),
        )
    };
    if ok_st == 0 {
        return Err("WinHttpQueryHeaders status failed".into());
    }

    let content_type = query_header_string(api, req, WINHTTP_QUERY_CONTENT_TYPE, None)
        .unwrap_or_default();
    let cf_mitigated = query_header_string(api, req, WINHTTP_QUERY_CUSTOM, Some("cf-mitigated"))
        .is_some_and(|s| !s.trim().is_empty());

    // Bounded streaming read with per-chunk cancel check & absolute deadline
    let mut out = Vec::new();
    let mut exceeded_limit = false;
    loop {
        let rem_rd = check_cancel_deadline(cancel, deadline, total_ms)?;
        unsafe { (api.set_timeouts)(req, rem_rd, rem_rd, rem_rd, rem_rd); }
        let mut avail: Dword = 0;
        let ok_av = unsafe { (api.query_data_available)(req, &mut avail) };
        if ok_av == 0 {
            return Err("WinHttpQueryDataAvailable failed".into());
        }
        let rem_rd2 = check_cancel_deadline(cancel, deadline, total_ms)?;
        if avail == 0 {
            break;
        }
        unsafe { (api.set_timeouts)(req, rem_rd2, rem_rd2, rem_rd2, rem_rd2); }
        let remain = max_bytes.saturating_sub(out.len()) + 1;
        let to_read = (avail as usize).min(remain).min(65536);
        let mut chunk = vec![0u8; to_read];
        let mut read_n: Dword = 0;
        let ok_rd = unsafe {
            (api.read_data)(req, chunk.as_mut_ptr() as *mut c_void, to_read as Dword, &mut read_n)
        };
        if ok_rd == 0 {
            return Err("WinHttpReadData failed".into());
        }
        check_cancel_deadline(cancel, deadline, total_ms)?;
        if read_n == 0 {
            break;
        }
        out.extend_from_slice(&chunk[..read_n as usize]);
        if out.len() > max_bytes {
            exceeded_limit = true;
            break;
        }
    }
    check_cancel_deadline(cancel, deadline, total_ms)?;

    Ok(HttpResponse {
        status: status_num as u16,
        content_type,
        cf_mitigated,
        body: out,
        exceeded_limit,
    })
}
