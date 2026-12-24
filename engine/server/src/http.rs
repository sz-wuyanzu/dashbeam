use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use serde::Deserialize;
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use crate::state::ServerState;

const MAX_HEADER_BYTES: usize = 16 * 1024;
const MAX_BODY_BYTES: usize = 64 * 1024;
const IO_TIMEOUT: Duration = Duration::from_secs(10);
const INDEX_HTML: &str = include_str!("ui.html");

struct HttpRequest {
    method: String,
    path: String,
    query: HashMap<String, String>,
    headers: HashMap<String, String>,
    body: Vec<u8>,
}

struct HttpResponse {
    status: u16,
    reason: &'static str,
    content_type: &'static str,
    set_cookie: Option<String>,
    location: Option<String>,
    body: Vec<u8>,
}

impl HttpResponse {
    fn json(status: u16, value: &Value) -> Self {
        let body = serde_json::to_vec(value).unwrap_or_else(|_| b"{}".to_vec());
        Self {
            status,
            reason: status_reason(status),
            content_type: "application/json; charset=utf-8",
            set_cookie: None,
            location: None,
            body,
        }
    }

    fn text(status: u16, text: impl Into<Vec<u8>>) -> Self {
        Self {
            status,
            reason: status_reason(status),
            content_type: "text/plain; charset=utf-8",
            set_cookie: None,
            location: None,
            body: text.into(),
        }
    }

    fn html(status: u16, html: &'static str, set_cookie: Option<String>) -> Self {
        Self {
            status,
            reason: status_reason(status),
            content_type: "text/html; charset=utf-8",
            set_cookie,
            location: None,
            body: html.as_bytes().to_vec(),
        }
    }

    fn redirect(location: impl Into<String>, set_cookie: Option<String>) -> Self {
        Self {
            status: 303,
            reason: status_reason(303),
            content_type: "text/plain; charset=utf-8",
            set_cookie,
            location: Some(location.into()),
            body: Vec::new(),
        }
    }
}

fn status_reason(code: u16) -> &'static str {
    match code {
        200 => "OK",
        303 => "See Other",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        413 => "Payload Too Large",
        500 => "Internal Server Error",
        _ => "Error",
    }
}

pub async fn serve(listener: TcpListener, state: Arc<ServerState>) {
    loop {
        let (stream, _peer) = match listener.accept().await {
            Ok(conn) => conn,
            Err(err) => {
                tracing::warn!("HTTP accept error: {err}");
                tokio::time::sleep(Duration::from_millis(50)).await;
                continue;
            }
        };
        let state = Arc::clone(&state);
        tokio::spawn(async move {
            let _ = handle_conn(stream, state).await;
        });
    }
}

async fn handle_conn(mut stream: TcpStream, state: Arc<ServerState>) -> anyhow::Result<()> {
    let req = match tokio::time::timeout(IO_TIMEOUT, read_request(&mut stream)).await {
        Ok(Ok(Some(req))) => req,
        Ok(Ok(None)) => return Ok(()),
        Ok(Err(code)) => {
            let resp = HttpResponse::text(code, status_reason(code));
            write_response(&mut stream, resp).await?;
            return Ok(());
        }
        Err(_) => return Ok(()),
    };

    let resp = route(req, &state).await;
    let _ = tokio::time::timeout(IO_TIMEOUT, write_response(&mut stream, resp)).await;
    Ok(())
}

async fn read_request(stream: &mut TcpStream) -> Result<Option<HttpRequest>, u16> {
    let mut buf = Vec::with_capacity(2048);
    let mut chunk = [0u8; 2048];
    let header_end = loop {
        if let Some(pos) = find_header_end(&buf) {
            break pos;
        }
        if buf.len() >= MAX_HEADER_BYTES {
            return Err(413);
        }
        let n = stream.read(&mut chunk).await.map_err(|_| 400u16)?;
        if n == 0 {
            return Ok(None);
        }
        buf.extend_from_slice(&chunk[..n]);
    };

    let header_text = std::str::from_utf8(&buf[..header_end]).map_err(|_| 400u16)?;
    let mut lines = header_text.split("\r\n");
    let request_line = lines.next().ok_or(400u16)?;
    let mut parts = request_line.split_whitespace();
    let method = parts.next().ok_or(400u16)?.to_string();
    let raw_target = parts.next().ok_or(400u16)?;
    let (path, query) = split_target(raw_target);

    let mut headers = HashMap::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }

    let content_length = headers
        .get("content-length")
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(0);
    if content_length > MAX_BODY_BYTES {
        return Err(413);
    }

    let mut body = buf[(header_end + 4)..].to_vec();
    while body.len() < content_length {
        let remaining = content_length - body.len();
        let to_read = remaining.min(chunk.len());
        let n = stream
            .read(&mut chunk[..to_read])
            .await
            .map_err(|_| 400u16)?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&chunk[..n]);
    }
    body.truncate(content_length);

    Ok(Some(HttpRequest {
        method,
        path,
        query,
        headers,
        body,
    }))
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n")
}

fn split_target(raw: &str) -> (String, HashMap<String, String>) {
    let (path, qs) = match raw.split_once('?') {
        Some((p, q)) => (p, Some(q)),
        None => (raw, None),
    };
    let mut query = HashMap::new();
    if let Some(qs) = qs {
        for pair in qs.split('&') {
            if let Some((k, v)) = pair.split_once('=') {
                query.insert(k.to_string(), percent_decode(v));
            }
        }
    }
    (path.to_string(), query)
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        }
        out.push(if bytes[i] == b'+' { b' ' } else { bytes[i] });
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn constant_time_eq(a: &str, b: &str) -> bool {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    if ab.len() != bb.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in ab.iter().zip(bb.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn percent_encode_cookie(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for b in input.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push('%');
            out.push(HEX_UPPER[(b >> 4) as usize] as char);
            out.push(HEX_UPPER[(b & 0x0f) as usize] as char);
        }
    }
    out
}

const HEX_UPPER: &[u8; 16] = b"0123456789ABCDEF";

fn make_auth_cookie(secret: &str) -> String {
    let encoded = percent_encode_cookie(secret);
    format!("dashbeam_token={encoded}; Path=/; HttpOnly; SameSite=Strict; Max-Age=2592000")
}

fn parse_form_field(body: &[u8], field: &str) -> Option<String> {
    let text = std::str::from_utf8(body).ok()?;
    for pair in text.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            if k == field {
                return Some(percent_decode(v));
            }
        }
    }
    None
}

fn is_same_origin(req: &HttpRequest) -> bool {
    if let Some(site) = req.headers.get("sec-fetch-site") {
        let s = site.trim().to_ascii_lowercase();
        if s != "same-origin" && s != "none" {
            return false;
        }
    }
    if let Some(origin) = req.headers.get("origin") {
        let o = origin.trim();
        if o.eq_ignore_ascii_case("null") {
            return false;
        }
        let origin_host = o
            .strip_prefix("http://")
            .or_else(|| o.strip_prefix("https://"))
            .unwrap_or(o);
        let origin_host = origin_host.split('/').next().unwrap_or(origin_host);
        let Some(host) = req.headers.get("host") else {
            return false;
        };
        if !origin_host.eq_ignore_ascii_case(host.trim()) {
            return false;
        }
    }
    true
}

fn check_auth(req: &HttpRequest, expected: Option<&str>) -> (bool, Option<String>) {
    let Some(secret) = expected else {
        return (true, None);
    };
    if let Some(auth) = req.headers.get("authorization") {
        if let Some(tok) = auth
            .strip_prefix("Bearer ")
            .or_else(|| auth.strip_prefix("bearer "))
        {
            if constant_time_eq(tok.trim(), secret) {
                return (true, None);
            }
        }
    }
    if let Some(tok) = req.headers.get("x-dashbeam-token") {
        if constant_time_eq(tok.trim(), secret) {
            return (true, None);
        }
    }
    if let Some(cookie_hdr) = req.headers.get("cookie") {
        for part in cookie_hdr.split(';') {
            if let Some((k, v)) = part.trim().split_once('=') {
                if k == "dashbeam_token" {
                    let decoded = percent_decode(v.trim());
                    if constant_time_eq(&decoded, secret) {
                        return (true, None);
                    }
                }
            }
        }
    }
    if let Some(tok) = req.query.get("token") {
        if constant_time_eq(tok, secret) {
            return (true, Some(make_auth_cookie(secret)));
        }
    }
    (false, None)
}

async fn route(req: HttpRequest, state: &Arc<ServerState>) -> HttpResponse {
    if req.path == "/healthz" && req.method == "GET" {
        return HttpResponse::text(200, "ok\n");
    }

    if req.method == "POST" && req.path == "/login" {
        if !is_same_origin(&req) {
            return HttpResponse::text(403, "forbidden");
        }
        let Some(secret) = state.config.web_token.as_deref() else {
            return HttpResponse::redirect("/", None);
        };
        let Some(tok) = parse_form_field(&req.body, "token") else {
            return HttpResponse::html(401, LOGIN_HTML, None);
        };
        if constant_time_eq(&tok, secret) {
            return HttpResponse::redirect("/", Some(make_auth_cookie(secret)));
        }
        return HttpResponse::html(401, LOGIN_HTML, None);
    }

    let (authed, set_cookie) = check_auth(&req, state.config.web_token.as_deref());
    if !authed {
        if req.path.starts_with("/api/") {
            return HttpResponse::json(401, &json!({ "error": "unauthorized" }));
        }
        return HttpResponse::html(401, LOGIN_HTML, None);
    }

    if req.method == "GET" && (req.path == "/" || req.path == "/index.html") {
        if req.query.contains_key("token") && set_cookie.is_some() {
            return HttpResponse::redirect("/", set_cookie);
        }
        return HttpResponse::html(200, INDEX_HTML, set_cookie);
    }

    let is_mutating = matches!(req.method.as_str(), "POST" | "PUT" | "PATCH" | "DELETE");
    if is_mutating && req.path.starts_with("/api/") && !is_same_origin(&req) {
        return HttpResponse::json(403, &json!({ "error": "cross-origin request blocked" }));
    }

    match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/api/status") => match state.status().await {
            Ok(snap) => HttpResponse::json(200, &json!(snap)),
            Err(err) => HttpResponse::json(500, &json!({ "error": err.to_string() })),
        },
        ("GET", "/api/paired") => match state.list_paired() {
            Ok(list) => HttpResponse::json(200, &json!({ "devices": list })),
            Err(err) => HttpResponse::json(500, &json!({ "error": err.to_string() })),
        },
        ("GET", "/api/history") => match state.list_history(50) {
            Ok(list) => HttpResponse::json(200, &json!({ "records": list })),
            Err(err) => HttpResponse::json(500, &json!({ "error": err.to_string() })),
        },
        ("GET", "/api/files") => {
            let state = Arc::clone(state);
            match tokio::task::spawn_blocking(move || state.list_recent_files()).await {
                Ok(files) => HttpResponse::json(200, &json!({ "files": files })),
                Err(err) => HttpResponse::json(500, &json!({ "error": err.to_string() })),
            }
        }
        ("POST", "/api/pairing/open") => {
            #[derive(Deserialize, Default)]
            struct Body {
                ttl_secs: Option<u64>,
            }
            let body: Body = if req.body.is_empty() {
                Body::default()
            } else {
                match serde_json::from_slice::<Body>(&req.body) {
                    Ok(parsed) => parsed,
                    Err(_) => {
                        return HttpResponse::json(400, &json!({ "error": "invalid body" }));
                    }
                }
            };
            match state.open_pairing(body.ttl_secs).await {
                Ok(p) => HttpResponse::json(200, &json!(p)),
                Err(err) => HttpResponse::json(500, &json!({ "error": err.to_string() })),
            }
        }
        ("POST", "/api/pairing/close") => {
            state.close_pairing().await;
            HttpResponse::json(200, &json!({ "open": false }))
        }
        ("POST", "/api/device/name") => {
            #[derive(Deserialize)]
            struct Body {
                display_name: String,
            }
            let Ok(body) = serde_json::from_slice::<Body>(&req.body) else {
                return HttpResponse::json(400, &json!({ "error": "invalid body" }));
            };
            match state.node.set_device_display_name(&body.display_name) {
                Ok(info) => HttpResponse::json(200, &json!(info)),
                Err(err) => HttpResponse::json(400, &json!({ "error": err.to_string() })),
            }
        }
        (method, path) => route_dynamic(method, path, &req.body, state).await,
    }
}

async fn route_dynamic(
    method: &str,
    path: &str,
    body: &[u8],
    state: &Arc<ServerState>,
) -> HttpResponse {
    if let Some(rest) = path.strip_prefix("/api/paired/") {
        if let Some(id) = rest.strip_suffix("/trust") {
            if method != "POST" {
                return HttpResponse::json(405, &json!({ "error": "method not allowed" }));
            }
            #[derive(Deserialize)]
            struct Body {
                trusted: bool,
            }
            let Ok(parsed) = serde_json::from_slice::<Body>(body) else {
                return HttpResponse::json(400, &json!({ "error": "invalid body" }));
            };
            return match state.node.trust_paired(id, parsed.trusted) {
                Ok(info) => HttpResponse::json(200, &json!(info)),
                Err(err) => HttpResponse::json(400, &json!({ "error": err.to_string() })),
            };
        }
        if let Some(id) = rest.strip_suffix("/rename") {
            if method != "POST" {
                return HttpResponse::json(405, &json!({ "error": "method not allowed" }));
            }
            #[derive(Deserialize)]
            struct Body {
                alias: String,
            }
            let Ok(parsed) = serde_json::from_slice::<Body>(body) else {
                return HttpResponse::json(400, &json!({ "error": "invalid body" }));
            };
            let res = if parsed.alias.trim().is_empty() {
                state
                    .node
                    .clear_paired_alias(id)
                    .map(|_| json!({ "ok": true }))
            } else {
                state
                    .node
                    .rename_paired(id, &parsed.alias)
                    .map(|d| json!(d))
            };
            return match res {
                Ok(v) => HttpResponse::json(200, &v),
                Err(err) => HttpResponse::json(400, &json!({ "error": err.to_string() })),
            };
        }
        if !rest.contains('/') && method == "DELETE" {
            return match state.node.forget_paired(rest).await {
                Ok(()) => HttpResponse::json(200, &json!({ "ok": true })),
                Err(err) => HttpResponse::json(400, &json!({ "error": err.to_string() })),
            };
        }
    }

    if let Some(rest) = path.strip_prefix("/api/pending/") {
        if let Some(id) = rest.strip_suffix("/respond") {
            if method != "POST" {
                return HttpResponse::json(405, &json!({ "error": "method not allowed" }));
            }
            #[derive(Deserialize)]
            struct Body {
                accepted: bool,
            }
            let Ok(parsed) = serde_json::from_slice::<Body>(body) else {
                return HttpResponse::json(400, &json!({ "error": "invalid body" }));
            };
            return match state.respond_pending(id, parsed.accepted).await {
                Ok(true) => HttpResponse::json(200, &json!({ "ok": true })),
                Ok(false) => {
                    HttpResponse::json(404, &json!({ "error": "pending invite not found" }))
                }
                Err(err) => HttpResponse::json(400, &json!({ "error": err.to_string() })),
            };
        }
    }

    HttpResponse::json(404, &json!({ "error": "not found" }))
}

async fn write_response(stream: &mut TcpStream, resp: HttpResponse) -> anyhow::Result<()> {
    let cookie_line = resp
        .set_cookie
        .as_deref()
        .map(|c| format!("Set-Cookie: {c}\r\n"))
        .unwrap_or_default();
    let location_line = resp
        .location
        .as_deref()
        .map(|l| format!("Location: {l}\r\n"))
        .unwrap_or_default();
    let head = format!(
        "HTTP/1.1 {} {}\r\n\
Content-Type: {}\r\n\
Content-Length: {}\r\n\
Cache-Control: no-store\r\n\
X-Content-Type-Options: nosniff\r\n\
X-Frame-Options: DENY\r\n\
Referrer-Policy: no-referrer\r\n\
Content-Security-Policy: default-src 'self'; img-src 'self' data:; style-src 'unsafe-inline'; script-src 'unsafe-inline'\r\n\
{location_line}\
{cookie_line}\
Connection: close\r\n\r\n",
        resp.status,
        resp.reason,
        resp.content_type,
        resp.body.len(),
    );
    stream.write_all(head.as_bytes()).await?;
    stream.write_all(&resp.body).await?;
    stream.flush().await?;
    Ok(())
}

const LOGIN_HTML: &str = r#"<!doctype html>
<html lang="zh-CN">
<head>
<meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<title>DashBeam NAS</title>
<style>
  :root{color-scheme:light dark;font-family:-apple-system,BlinkMacSystemFont,"Segoe UI",sans-serif}
  body{margin:0;min-height:100vh;display:grid;place-items:center;background:#0f172a;color:#e2e8f0}
  form{background:rgba(30,41,59,.85);border:1px solid rgba(148,163,184,.2);padding:28px;border-radius:20px;width:min(340px,90vw);display:grid;gap:12px}
  h1{margin:0;font-size:20px}
  p{margin:0;color:#94a3b8;font-size:13px}
  input,button{border-radius:12px;border:1px solid rgba(148,163,184,.3);padding:10px 12px;font-size:14px}
  input{background:rgba(15,23,42,.6);color:inherit}
  button{background:#3b82f6;color:#fff;border:none;font-weight:600;cursor:pointer}
</style>
</head>
<body>
<form method="POST" action="/login">
  <h1>DashBeam NAS</h1>
  <p>请输入访问令牌（DASHBEAM_WEB_TOKEN）</p>
  <input type="password" name="token" placeholder="Token" autofocus required>
  <button type="submit">进入控制台</button>
</form>
</body>
</html>"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_auth_accepts_bearer_and_query_cookie() {
        let mut headers = HashMap::new();
        headers.insert("authorization".into(), "Bearer secret-123".into());
        let req = HttpRequest {
            method: "GET".into(),
            path: "/api/status".into(),
            query: HashMap::new(),
            headers,
            body: Vec::new(),
        };
        assert!(check_auth(&req, Some("secret-123")).0);
        assert!(!check_auth(&req, Some("wrong")).0);

        let mut query = HashMap::new();
        query.insert("token".into(), "secret-123".into());
        let req2 = HttpRequest {
            method: "GET".into(),
            path: "/".into(),
            query,
            headers: HashMap::new(),
            body: Vec::new(),
        };
        let (ok, cookie) = check_auth(&req2, Some("secret-123"));
        assert!(ok);
        let cookie = cookie.unwrap();
        assert!(cookie.contains("HttpOnly"));
        assert!(cookie.contains("SameSite=Strict"));
    }

    #[test]
    fn auth_cookie_roundtrips_special_characters() {
        let secret = "abc;def=ghi jkl%mno!";
        let cookie = make_auth_cookie(secret);
        let pair = cookie.split(';').next().unwrap();
        let mut headers = HashMap::new();
        headers.insert("cookie".into(), pair.to_string());
        let req = HttpRequest {
            method: "GET".into(),
            path: "/api/status".into(),
            query: HashMap::new(),
            headers,
            body: Vec::new(),
        };
        assert!(check_auth(&req, Some(secret)).0);
    }

    #[test]
    fn parse_form_field_decodes_login_token() {
        assert_eq!(
            parse_form_field(b"token=my%2Bsecret%3D123", "token").as_deref(),
            Some("my+secret=123")
        );
        assert!(parse_form_field(b"other=1", "token").is_none());
    }

    #[test]
    fn same_origin_blocks_cross_origin_requests() {
        let mut req = HttpRequest {
            method: "POST".into(),
            path: "/api/pairing/open".into(),
            query: HashMap::new(),
            headers: HashMap::new(),
            body: Vec::new(),
        };
        assert!(is_same_origin(&req));

        req.headers.insert("host".into(), "nas.local:8080".into());
        req.headers
            .insert("origin".into(), "http://nas.local:8080".into());
        req.headers
            .insert("sec-fetch-site".into(), "same-origin".into());
        assert!(is_same_origin(&req));

        req.headers
            .insert("origin".into(), "http://evil.example".into());
        assert!(!is_same_origin(&req));

        req.headers.remove("origin");
        req.headers
            .insert("sec-fetch-site".into(), "cross-site".into());
        assert!(!is_same_origin(&req));
    }

    #[test]
    fn split_target_decodes_query() {
        let (path, q) = split_target("/?token=a%20b&foo=1");
        assert_eq!(path, "/");
        assert_eq!(q.get("token").map(String::as_str), Some("a b"));
        assert_eq!(q.get("foo").map(String::as_str), Some("1"));
    }
}
