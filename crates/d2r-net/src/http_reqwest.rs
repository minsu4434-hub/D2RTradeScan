//! Portable (non-Windows / Android) HTTPS client built on `reqwest` blocking + rustls.
//! Mirrors the `http_win` API exactly (no redirects, no cookies, bounded streaming reads,
//! per-chunk cancel checks and an absolute deadline) so call sites stay platform-agnostic.

use reqwest::blocking::Client;
use reqwest::header::{CONTENT_TYPE, HeaderMap, HeaderName, HeaderValue};
use reqwest::redirect::Policy;
use std::io::Read;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, Instant};
use url::Url;

#[derive(Debug)]
pub struct HttpResponse {
    pub status: u16,
    pub content_type: String,
    pub cf_mitigated: bool,
    pub body: Vec<u8>,
    pub exceeded_limit: bool,
}

static CLIENTS: OnceLock<Result<(Client, Client), String>> = OnceLock::new();

/// Two shared clients: (system-proxy aware, no-proxy). Built lazily, reused for connection pooling.
fn clients() -> Result<&'static (Client, Client), String> {
    let res = CLIENTS.get_or_init(|| {
        let build = |no_proxy: bool| {
            let mut b = Client::builder()
                .redirect(Policy::none())
                .connect_timeout(Duration::from_secs(8))
                .user_agent("D2RTradeScan/1.0 (local personal use)");
            if no_proxy {
                b = b.no_proxy();
            }
            b.build().map_err(|e| format!("HTTP 클라이언트 초기화 실패: {e}"))
        };
        Ok((build(false)?, build(true)?))
    });
    res.as_ref().map_err(Clone::clone)
}

fn check_cancel_deadline(cancel: Option<&AtomicBool>, deadline: Instant) -> Result<(), String> {
    if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
        return Err("cancelled".into());
    }
    if Instant::now() >= deadline {
        return Err("deadline exceeded".into());
    }
    Ok(())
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

#[allow(clippy::too_many_arguments)]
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
    check_cancel_deadline(cancel, deadline)?;
    let parsed = Url::parse(url_str).map_err(|e| format!("invalid url: {e}"))?;
    match parsed.scheme() {
        "https" | "http" => {}
        other => return Err(format!("unsupported scheme: {other}")),
    }
    let method = reqwest::Method::from_bytes(method.as_bytes()).map_err(|e| format!("invalid method: {e}"))?;

    let mut header_map = HeaderMap::new();
    for &(k, v) in headers {
        let name = HeaderName::from_bytes(k.as_bytes()).map_err(|e| format!("invalid header name {k}: {e}"))?;
        let value = HeaderValue::from_str(v).map_err(|e| format!("invalid header value for {k}: {e}"))?;
        // Same semantics as WINHTTP_ADDREQ_FLAG_ADD | REPLACE: last value wins.
        header_map.insert(name, value);
    }

    let (proxy_client, direct_client) = clients()?;
    let client = if no_proxy { direct_client } else { proxy_client };
    let mut req = client
        .request(method, parsed)
        .headers(header_map)
        .timeout(deadline.saturating_duration_since(Instant::now()));
    if let Some(b) = body.filter(|b| !b.is_empty()) {
        req = req.body(b.to_vec());
    }

    let mut resp = req.send().map_err(|e| {
        if e.is_timeout() {
            "deadline exceeded".to_string()
        } else if e.is_connect() {
            format!("HTTP 연결 실패: {e}")
        } else {
            format!("HTTP 요청 실패: {e}")
        }
    })?;
    check_cancel_deadline(cancel, deadline)?;

    let status = resp.status().as_u16();
    let content_type = resp
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_string();
    let cf_mitigated = resp
        .headers()
        .get("cf-mitigated")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|s| !s.trim().is_empty());

    // Bounded streaming read with per-chunk cancel check & absolute deadline
    let mut out = Vec::new();
    let mut exceeded_limit = false;
    let mut chunk = vec![0u8; 65536];
    loop {
        check_cancel_deadline(cancel, deadline)?;
        let remain = max_bytes.saturating_sub(out.len()) + 1;
        let to_read = remain.min(chunk.len());
        let n = resp.read(&mut chunk[..to_read]).map_err(|e| {
            if e.kind() == std::io::ErrorKind::TimedOut {
                "deadline exceeded".to_string()
            } else {
                format!("HTTP 응답 읽기 실패: {e}")
            }
        })?;
        if n == 0 {
            break;
        }
        out.extend_from_slice(&chunk[..n]);
        if out.len() > max_bytes {
            exceeded_limit = true;
            break;
        }
    }
    check_cancel_deadline(cancel, deadline)?;

    Ok(HttpResponse {
        status,
        content_type,
        cf_mitigated,
        body: out,
        exceeded_limit,
    })
}
