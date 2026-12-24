//! Async IMAP IDLE + polling client for a single configured mailbox.

use std::collections::VecDeque;
use std::fmt;
use std::io::ErrorKind;
use std::pin::Pin;
use std::sync::{Arc, OnceLock, RwLock};
use std::task::{Context, Poll};
use std::time::Duration;

use async_imap::extensions::idle::IdleResponse;
use futures::StreamExt;
use mail_parser::{Address, MessageParser};
use rustls::pki_types::ServerName;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadBuf};
use tokio::net::TcpStream;
use tokio::sync::watch;
use tokio_rustls::{client::TlsStream, TlsConnector};

use super::config::{
    now_ms, MailAccountConfig, MailAccountStatus, OtpFilterRules, OtpReceivedEvent,
    TestConnectionResult,
};
use super::extractor::extract_otp;
use super::proxy::connect_target_stream;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const COMMAND_TIMEOUT: Duration = Duration::from_secs(20);
const LOGOUT_TIMEOUT: Duration = Duration::from_secs(5);
const IDLE_RENEW_TIMEOUT: Duration = Duration::from_secs(20 * 60);
const IDLE_GRACE_TIMEOUT: Duration = Duration::from_secs(30);
const POLL_INTERVAL: Duration = Duration::from_secs(15);
const MAX_SEEN_UIDS: usize = 256;
const OTP_TTL_MS: u64 = 10 * 60 * 1000;
const MAX_EMAIL_BODY_BYTES: u32 = 2 * 1024 * 1024;
const MAX_STARTTLS_LINE_BYTES: usize = 8192;
const MAX_STARTTLS_RESPONSE_LINES: usize = 32;

static TLS_CONFIG: OnceLock<Arc<rustls::ClientConfig>> = OnceLock::new();

/// All IMAP sessions run exclusively over TLS (either implicit TLS or explicit STARTTLS).
struct ImapStream(Box<TlsStream<TcpStream>>);

impl fmt::Debug for ImapStream {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ImapStream::Tls")
    }
}

impl AsyncRead for ImapStream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        Pin::new(&mut *self.0).poll_read(cx, buf)
    }
}

impl AsyncWrite for ImapStream {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        Pin::new(&mut *self.0).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut *self.0).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut *self.0).poll_shutdown(cx)
    }
}

fn shared_tls_config() -> Result<Arc<rustls::ClientConfig>, String> {
    if let Some(cfg) = TLS_CONFIG.get() {
        return Ok(Arc::clone(cfg));
    }
    let mut roots = rustls::RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    let config = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .map_err(|err| {
        tracing::error!(
            target: "dashbeam::_events::mail_watcher::tls_config_error",
            error = %err,
            "failed to build IMAP TLS client configuration"
        );
        "IMAP TLS configuration error".to_string()
    })?
    .with_root_certificates(roots)
    .with_no_client_auth();
    let arc = Arc::new(config);
    Ok(Arc::clone(TLS_CONFIG.get_or_init(|| arc)))
}

fn build_tls_connector() -> Result<TlsConnector, String> {
    Ok(TlsConnector::from(shared_tls_config()?))
}

async fn with_imap_timeout<T, E, F>(
    duration: Duration,
    op_label: &'static str,
    fut: F,
) -> Result<Result<T, E>, String>
where
    F: std::future::Future<Output = Result<T, E>>,
{
    tokio::time::timeout(duration, fut).await.map_err(|_| {
        tracing::warn!(
            target: "dashbeam::_events::mail_watcher::timeout",
            operation = op_label,
            timeout_secs = duration.as_secs(),
            "IMAP operation timed out"
        );
        format!("IMAP {op_label} timed out")
    })
}

async fn logout_with_timeout(mut session: async_imap::Session<ImapStream>) {
    let _ = tokio::time::timeout(LOGOUT_TIMEOUT, session.logout()).await;
}

/// Reads a single CRLF/LF-terminated line byte-by-byte without over-reading
/// into a buffer, preserving any subsequent TLS handshake bytes on the stream.
async fn read_starttls_line(tcp: &mut TcpStream) -> Result<Option<String>, String> {
    let mut buf = Vec::with_capacity(128);
    let mut byte = [0u8; 1];
    loop {
        let n = tcp.read(&mut byte).await.map_err(|err| {
            tracing::warn!(
                target: "dashbeam::_events::mail_watcher::starttls_io_error",
                io_kind = ?err.kind(),
                "I/O error while reading IMAP STARTTLS response"
            );
            "IMAP STARTTLS negotiation failed (connection error)".to_string()
        })?;
        if n == 0 {
            if buf.is_empty() {
                return Ok(None);
            }
            break;
        }
        buf.push(byte[0]);
        if byte[0] == b'\n' {
            break;
        }
        if buf.len() >= MAX_STARTTLS_LINE_BYTES {
            return Err(
                "IMAP server sent oversized response during STARTTLS; refusing cleartext authentication"
                    .to_string(),
            );
        }
    }
    Ok(Some(String::from_utf8_lossy(&buf).into_owned()))
}

fn is_valid_imap_greeting(line: &str) -> bool {
    let trimmed = line.trim_start();
    let Some(rest) = trimmed.strip_prefix('*') else {
        return false;
    };
    let status = rest.trim_start();
    let upper = status.to_ascii_uppercase();
    upper == "OK" || upper.starts_with("OK ") || upper == "PREAUTH" || upper.starts_with("PREAUTH ")
}

fn parse_starttls_tagged_ok(line: &str, tag: &str) -> Option<bool> {
    let trimmed = line.trim();
    if trimmed.len() < tag.len() + 1 {
        return None;
    }
    let (prefix, rest) = trimmed.split_at(tag.len());
    if !prefix.eq_ignore_ascii_case(tag) || !rest.starts_with(' ') {
        return None;
    }
    let status = rest.trim_start().to_ascii_uppercase();
    Some(status == "OK" || status.starts_with("OK "))
}

async fn upgrade_starttls(tcp: &mut TcpStream, timeout: Duration) -> Result<(), String> {
    let fut = async {
        let greeting = read_starttls_line(tcp)
            .await?
            .ok_or_else(|| "IMAP server closed connection before greeting".to_string())?;
        if !is_valid_imap_greeting(&greeting) {
            tracing::warn!(
                target: "dashbeam::_events::mail_watcher::starttls_bad_greeting",
                "unexpected IMAP greeting before STARTTLS"
            );
            return Err(
                "IMAP server rejected connection before STARTTLS; refusing cleartext authentication"
                    .to_string(),
            );
        }

        tcp.write_all(b"a001 STARTTLS\r\n").await.map_err(|err| {
            tracing::warn!(
                target: "dashbeam::_events::mail_watcher::starttls_write_error",
                io_kind = ?err.kind(),
                "failed sending STARTTLS command"
            );
            "Failed to send IMAP STARTTLS command".to_string()
        })?;
        tcp.flush().await.map_err(|err| {
            tracing::warn!(
                target: "dashbeam::_events::mail_watcher::starttls_flush_error",
                io_kind = ?err.kind(),
                "failed flushing STARTTLS command"
            );
            "Failed to send IMAP STARTTLS command".to_string()
        })?;

        for _ in 0..MAX_STARTTLS_RESPONSE_LINES {
            let line = read_starttls_line(tcp).await?.ok_or_else(|| {
                "IMAP server closed connection during STARTTLS; refusing cleartext authentication"
                    .to_string()
            })?;
            let trimmed = line.trim_start();
            if trimmed.starts_with("* ") {
                continue;
            }
            if let Some(accepted) = parse_starttls_tagged_ok(trimmed, "a001") {
                if accepted {
                    return Ok(());
                }
                tracing::warn!(
                    target: "dashbeam::_events::mail_watcher::starttls_rejected",
                    "IMAP server rejected STARTTLS command"
                );
                return Err(
                    "IMAP server rejected STARTTLS; refusing cleartext authentication".to_string(),
                );
            }
            tracing::warn!(
                target: "dashbeam::_events::mail_watcher::starttls_unexpected_response",
                "unexpected untagged/tagged response during STARTTLS"
            );
            return Err(
                "IMAP server failed STARTTLS negotiation; refusing cleartext authentication"
                    .to_string(),
            );
        }

        Err(
            "IMAP server exceeded STARTTLS response limit; refusing cleartext authentication"
                .to_string(),
        )
    };

    match tokio::time::timeout(timeout, fut).await {
        Ok(res) => res,
        Err(_) => {
            tracing::warn!(
                target: "dashbeam::_events::mail_watcher::starttls_timeout",
                timeout_secs = timeout.as_secs(),
                "IMAP STARTTLS negotiation timed out"
            );
            Err(
                "IMAP STARTTLS negotiation timed out; refusing cleartext authentication"
                    .to_string(),
            )
        }
    }
}

struct ConnectFailure {
    message: String,
    proxy_ok: Option<bool>,
    proxy_error: Option<String>,
}

async fn connect_and_login_with_connector(
    account: &MailAccountConfig,
    password: &str,
    proxy_password: Option<&str>,
    connector: &TlsConnector,
) -> Result<async_imap::Session<ImapStream>, ConnectFailure> {
    let has_proxy = account.proxy.is_enabled();
    let (mut tcp, used_proxy) = connect_target_stream(
        account.imap_host.trim(),
        account.imap_port,
        &account.proxy,
        proxy_password,
        CONNECT_TIMEOUT,
    )
    .await
    .map_err(|err| {
        if has_proxy {
            ConnectFailure {
                message: err.message.clone(),
                proxy_ok: Some(false),
                proxy_error: Some(err.message),
            }
        } else {
            let lower = err.message.to_ascii_lowercase();
            let safe_msg = if lower.contains("timed out") {
                "IMAP server connection timed out".to_string()
            } else {
                "Failed to connect to IMAP server".to_string()
            };
            tracing::warn!(
                target: "dashbeam::_events::mail_watcher::tcp_connect_failed",
                timed_out = lower.contains("timed out"),
                "direct IMAP TCP connection failed"
            );
            ConnectFailure {
                message: safe_msg,
                proxy_ok: None,
                proxy_error: None,
            }
        }
    })?;

    let proxy_ok = used_proxy.then_some(true);

    let server_name =
        ServerName::try_from(account.imap_host.trim().to_string()).map_err(|_| ConnectFailure {
            message: "Invalid IMAP server hostname for TLS".to_string(),
            proxy_ok,
            proxy_error: None,
        })?;

    let needs_post_tls_greeting = account.use_tls;
    if !account.use_tls {
        upgrade_starttls(&mut tcp, CONNECT_TIMEOUT)
            .await
            .map_err(|message| ConnectFailure {
                message,
                proxy_ok,
                proxy_error: None,
            })?;
    }

    let tls = tokio::time::timeout(CONNECT_TIMEOUT, connector.connect(server_name, tcp))
        .await
        .map_err(|_| ConnectFailure {
            message: if account.use_tls {
                "IMAP TLS handshake timed out".to_string()
            } else {
                "IMAP STARTTLS handshake timed out".to_string()
            },
            proxy_ok,
            proxy_error: None,
        })?
        .map_err(|err| {
            tracing::warn!(
                target: "dashbeam::_events::mail_watcher::tls_handshake_failed",
                use_tls = account.use_tls,
                io_kind = ?err.kind(),
                "IMAP TLS handshake failed"
            );
            ConnectFailure {
                message: if account.use_tls {
                    "IMAP TLS handshake failed (check server hostname and certificate)".to_string()
                } else {
                    "IMAP STARTTLS handshake failed; refusing cleartext authentication".to_string()
                },
                proxy_ok,
                proxy_error: None,
            }
        })?;

    let mut client = async_imap::Client::new(ImapStream(Box::new(tls)));
    // For implicit TLS (port 993), RFC 3501 / async-imap requires consuming the
    // server greeting (* OK / * PREAUTH) before issuing LOGIN. For explicit
    // STARTTLS, the greeting was already consumed before `a001 STARTTLS`.
    if needs_post_tls_greeting {
        let greeting = tokio::time::timeout(CONNECT_TIMEOUT, client.read_response())
            .await
            .map_err(|_| ConnectFailure {
                message: "IMAP greeting timed out".to_string(),
                proxy_ok,
                proxy_error: None,
            })?;
        match greeting {
            Some(Ok(_)) => {}
            Some(Err(err)) => {
                return Err(ConnectFailure {
                    message: sanitize_imap_error(&async_imap::error::Error::Io(err)),
                    proxy_ok,
                    proxy_error: None,
                });
            }
            None => {
                return Err(ConnectFailure {
                    message: "IMAP server closed connection before greeting".to_string(),
                    proxy_ok,
                    proxy_error: None,
                });
            }
        }
    }

    let session = tokio::time::timeout(
        COMMAND_TIMEOUT,
        client.login(account.username.trim(), password),
    )
    .await
    .map_err(|_| ConnectFailure {
        message: "IMAP login timed out".to_string(),
        proxy_ok,
        proxy_error: None,
    })?
    .map_err(|(err, _)| ConnectFailure {
        message: sanitize_imap_error(&err),
        proxy_ok,
        proxy_error: None,
    })?;

    Ok(session)
}

fn classify_imap_error_text(raw: &str) -> Option<&'static str> {
    let lower = raw.to_ascii_lowercase();
    if lower.contains("authentication")
        || lower.contains("invalid credentials")
        || lower.contains("bad credentials")
        || lower.contains("login failed")
        || lower.contains("invalid login")
        || lower.contains("app password")
        || lower.contains("application-specific password")
        || lower.contains("unauthorized")
    {
        return Some("IMAP authentication failed (check username or app password)");
    }
    if lower.contains("too many")
        || lower.contains("rate limit")
        || lower.contains("throttl")
        || lower.contains("overquota")
        || lower.contains("simultaneous connections")
        || lower.contains("try again later")
    {
        return Some("IMAP server temporarily rate-limited the connection");
    }
    if lower.contains("nonexistent")
        || lower.contains("no such mailbox")
        || lower.contains("trycreate")
        || lower.contains("mailbox")
    {
        return Some("IMAP mailbox could not be opened");
    }
    if lower.contains("tls")
        || lower.contains("ssl")
        || lower.contains("certificate")
        || lower.contains("handshake")
    {
        return Some("IMAP TLS connection failed");
    }
    if lower.contains("timed out") || lower.contains("timeout") {
        return Some("IMAP operation timed out");
    }
    None
}

fn sanitize_imap_error(err: &async_imap::error::Error) -> String {
    let raw = err.to_string();
    let (category, safe_message) = match err {
        async_imap::error::Error::Io(io_err) => {
            let kind = io_err.kind();
            let msg = match kind {
                ErrorKind::TimedOut => "IMAP operation timed out",
                ErrorKind::ConnectionRefused
                | ErrorKind::ConnectionReset
                | ErrorKind::ConnectionAborted
                | ErrorKind::UnexpectedEof
                | ErrorKind::BrokenPipe
                | ErrorKind::NotConnected => "IMAP connection was closed or refused by the server",
                _ => classify_imap_error_text(&raw).unwrap_or("IMAP network I/O error"),
            };
            tracing::warn!(
                target: "dashbeam::_events::mail_watcher::imap_error",
                category = "io",
                io_kind = ?kind,
                "sanitized IMAP I/O error"
            );
            return msg.to_string();
        }
        async_imap::error::Error::ConnectionLost => (
            "connection_lost",
            "IMAP connection was closed by the server",
        ),
        async_imap::error::Error::No(_) => (
            "no",
            classify_imap_error_text(&raw).unwrap_or("IMAP server rejected the request"),
        ),
        async_imap::error::Error::Bad(_) => (
            "bad",
            classify_imap_error_text(&raw).unwrap_or("IMAP protocol error"),
        ),
        async_imap::error::Error::Parse(_) => {
            ("parse", "IMAP server sent an unexpected protocol response")
        }
        _ => (
            "other",
            classify_imap_error_text(&raw).unwrap_or("IMAP operation failed"),
        ),
    };

    tracing::warn!(
        target: "dashbeam::_events::mail_watcher::imap_error",
        category,
        "sanitized IMAP error"
    );
    safe_message.to_string()
}

pub async fn test_connection(
    account: &MailAccountConfig,
    password: &str,
    proxy_password: Option<&str>,
) -> Result<TestConnectionResult, String> {
    let connector = match build_tls_connector() {
        Ok(c) => c,
        Err(message) => {
            return Ok(TestConnectionResult {
                ok: false,
                supports_idle: false,
                uid_next: None,
                message,
                proxy_ok: None,
                proxy_error: None,
            });
        }
    };
    test_connection_with_connector(account, password, proxy_password, &connector).await
}

async fn test_connection_with_connector(
    account: &MailAccountConfig,
    password: &str,
    proxy_password: Option<&str>,
    connector: &TlsConnector,
) -> Result<TestConnectionResult, String> {
    let proxy_ok = account.proxy.is_enabled().then_some(true);
    let mut session = match connect_and_login_with_connector(
        account,
        password,
        proxy_password,
        connector,
    )
    .await
    {
        Ok(session) => session,
        Err(fail) => {
            return Ok(TestConnectionResult {
                ok: false,
                supports_idle: false,
                uid_next: None,
                message: fail.message,
                proxy_ok: fail.proxy_ok,
                proxy_error: fail.proxy_error,
            });
        }
    };
    let caps =
        match with_imap_timeout(COMMAND_TIMEOUT, "capabilities", session.capabilities()).await {
            Ok(Ok(caps)) => caps,
            Ok(Err(err)) => {
                logout_with_timeout(session).await;
                return Ok(TestConnectionResult {
                    ok: false,
                    supports_idle: false,
                    uid_next: None,
                    message: sanitize_imap_error(&err),
                    proxy_ok,
                    proxy_error: None,
                });
            }
            Err(timeout_msg) => {
                logout_with_timeout(session).await;
                return Ok(TestConnectionResult {
                    ok: false,
                    supports_idle: false,
                    uid_next: None,
                    message: timeout_msg,
                    proxy_ok,
                    proxy_error: None,
                });
            }
        };
    let supports_idle = caps.has_str("IDLE");
    let mailbox = match with_imap_timeout(COMMAND_TIMEOUT, "select", session.examine("INBOX")).await
    {
        Ok(Ok(mb)) => mb,
        Ok(Err(err)) => {
            logout_with_timeout(session).await;
            return Ok(TestConnectionResult {
                ok: false,
                supports_idle,
                uid_next: None,
                message: sanitize_imap_error(&err),
                proxy_ok,
                proxy_error: None,
            });
        }
        Err(timeout_msg) => {
            logout_with_timeout(session).await;
            return Ok(TestConnectionResult {
                ok: false,
                supports_idle,
                uid_next: None,
                message: timeout_msg,
                proxy_ok,
                proxy_error: None,
            });
        }
    };
    let uid_next = mailbox.uid_next;
    logout_with_timeout(session).await;

    Ok(TestConnectionResult {
        ok: true,
        supports_idle,
        uid_next,
        message: if supports_idle {
            "Connected (IMAP IDLE supported)".to_string()
        } else {
            "Connected (polling mode)".to_string()
        },
        proxy_ok,
        proxy_error: None,
    })
}

fn format_sender(addr: Option<&Address<'_>>) -> String {
    let Some(address) = addr else {
        return String::new();
    };
    let mut parts = Vec::new();
    match address {
        Address::List(list) => {
            for item in list {
                match (item.name(), item.address()) {
                    (Some(name), Some(email)) => parts.push(format!("{name} <{email}>")),
                    (None, Some(email)) => parts.push(email.to_string()),
                    (Some(name), None) => parts.push(name.to_string()),
                    (None, None) => {}
                }
            }
        }
        Address::Group(groups) => {
            for group in groups {
                for item in &group.addresses {
                    if let Some(email) = item.address() {
                        parts.push(email.to_string());
                    }
                }
            }
        }
    }
    parts.join(", ")
}

fn extract_sender_email(addr: Option<&Address<'_>>, fallback_sender: &str) -> String {
    if let Some(address) = addr {
        match address {
            Address::List(list) => {
                for item in list {
                    if let Some(email) = item.address() {
                        let trimmed = email.trim();
                        if !trimmed.is_empty() {
                            return trimmed.to_string();
                        }
                    }
                }
            }
            Address::Group(groups) => {
                for group in groups {
                    for item in &group.addresses {
                        if let Some(email) = item.address() {
                            let trimmed = email.trim();
                            if !trimmed.is_empty() {
                                return trimmed.to_string();
                            }
                        }
                    }
                }
            }
        }
    }
    fallback_sender.trim().to_string()
}

fn decode_html_entity(entity: &str) -> Option<char> {
    match entity {
        "nbsp" => Some(' '),
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" | "#39" => Some('\''),
        _ if entity.starts_with("#x") || entity.starts_with("#X") => {
            u32::from_str_radix(&entity[2..], 16)
                .ok()
                .and_then(char::from_u32)
        }
        _ if entity.starts_with('#') => entity[1..].parse::<u32>().ok().and_then(char::from_u32),
        _ => None,
    }
}

fn strip_html_tags(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    let mut skip_until_end_tag: Option<&'static str> = None;

    while let Some(lt_idx) = rest.find('<') {
        let before = &rest[..lt_idx];
        if skip_until_end_tag.is_none() {
            push_decoded_html_text(&mut out, before);
        }

        let after_lt = &rest[lt_idx + 1..];
        let Some(gt_rel) = after_lt.find('>') else {
            break;
        };
        let tag_inner = after_lt[..gt_rel].trim();
        let tag_lower = tag_inner
            .split(|c: char| c.is_ascii_whitespace() || c == '/')
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        let is_closing = tag_inner.starts_with('/');
        let closing_name = tag_inner
            .trim_start_matches('/')
            .split(|c: char| c.is_ascii_whitespace())
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();

        if let Some(target) = skip_until_end_tag {
            if is_closing && closing_name == target {
                skip_until_end_tag = None;
                out.push(' ');
            }
        } else if !is_closing && !tag_inner.ends_with('/') {
            match tag_lower.as_str() {
                "script" => skip_until_end_tag = Some("script"),
                "style" => skip_until_end_tag = Some("style"),
                "head" => skip_until_end_tag = Some("head"),
                _ => out.push(' '),
            }
        } else {
            out.push(' ');
        }

        rest = &after_lt[gt_rel + 1..];
    }

    if skip_until_end_tag.is_none() {
        push_decoded_html_text(&mut out, rest);
    }
    out
}

fn push_decoded_html_text(out: &mut String, text: &str) {
    let mut rest = text;
    while let Some(amp_idx) = rest.find('&') {
        out.push_str(&rest[..amp_idx]);
        let after_amp = &rest[amp_idx + 1..];
        if let Some(semi_idx) = after_amp.find(';') {
            if semi_idx > 0 && semi_idx <= 12 {
                let entity = &after_amp[..semi_idx];
                if let Some(ch) = decode_html_entity(entity) {
                    out.push(ch);
                    rest = &after_amp[semi_idx + 1..];
                    continue;
                }
            }
        }
        out.push('&');
        rest = after_amp;
    }
    out.push_str(rest);
}

struct StatusReporter<'a, F>
where
    F: Fn(&MailAccountStatus),
{
    account_id: &'a str,
    status_map: &'a Arc<RwLock<std::collections::HashMap<String, MailAccountStatus>>>,
    on_status: &'a F,
    proxy_state: Option<String>,
    proxy_error: Option<String>,
}

impl<'a, F> StatusReporter<'a, F>
where
    F: Fn(&MailAccountStatus),
{
    fn new(
        account_id: &'a str,
        has_proxy: bool,
        status_map: &'a Arc<RwLock<std::collections::HashMap<String, MailAccountStatus>>>,
        on_status: &'a F,
    ) -> Self {
        Self {
            account_id,
            status_map,
            on_status,
            proxy_state: has_proxy.then(|| "unknown".to_string()),
            proxy_error: None,
        }
    }

    fn set_proxy_ok(&mut self, ok: bool, err: Option<String>) {
        self.proxy_state = Some(if ok { "ok" } else { "error" }.to_string());
        self.proxy_error = if ok { None } else { err };
    }

    fn emit(&self, state: &str, mode: Option<&str>, last_error: Option<String>) {
        let status = MailAccountStatus {
            account_id: self.account_id.to_string(),
            state: state.to_string(),
            mode: mode.map(str::to_string),
            last_error,
            proxy_state: self.proxy_state.clone(),
            proxy_error: self.proxy_error.clone(),
            updated_at: now_ms(),
        };
        if let Ok(mut guard) = self.status_map.write() {
            guard.insert(self.account_id.to_string(), status.clone());
        }
        (self.on_status)(&status);
    }
}

fn remember_uid(seen: &mut VecDeque<u32>, uid: u32) -> bool {
    if seen.contains(&uid) {
        return false;
    }
    if seen.len() >= MAX_SEEN_UIDS {
        seen.pop_front();
    }
    seen.push_back(uid);
    true
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EmailSizeDecision {
    Allowed,
    Oversized { size: u32 },
    MissingSize,
}

fn evaluate_email_size(size: Option<u32>) -> EmailSizeDecision {
    match size {
        Some(bytes) if bytes <= MAX_EMAIL_BODY_BYTES => EmailSizeDecision::Allowed,
        Some(bytes) => EmailSizeDecision::Oversized { size: bytes },
        None => EmailSizeDecision::MissingSize,
    }
}

async fn process_new_messages<FOtp>(
    session: &mut async_imap::Session<ImapStream>,
    account: &MailAccountConfig,
    rules_rx: &watch::Receiver<OtpFilterRules>,
    min_uid: &mut u32,
    seen_uids: &mut VecDeque<u32>,
    on_otp: &FOtp,
) -> Result<(), String>
where
    FOtp: Fn(OtpReceivedEvent),
{
    let range = format!("{min_uid}:*");
    let mut highest_uid = min_uid.saturating_sub(1);
    let mut eligible_uids: Vec<u32> = Vec::new();

    // Phase 1: inspect UID + RFC822.SIZE before pulling full bodies so oversized
    // messages (e.g. large attachments) are skipped before allocating BODY.PEEK[].
    {
        let mut size_fetches = with_imap_timeout(
            COMMAND_TIMEOUT,
            "uid_fetch",
            session.uid_fetch(&range, "(UID RFC822.SIZE)"),
        )
        .await?
        .map_err(|e| sanitize_imap_error(&e))?;

        let collect_sizes = async {
            while let Some(item) = size_fetches.next().await {
                let fetch = item.map_err(|e| sanitize_imap_error(&e))?;
                let Some(uid) = fetch.uid else {
                    continue;
                };
                if uid < *min_uid {
                    continue;
                }
                if seen_uids.contains(&uid) {
                    continue;
                }
                match evaluate_email_size(fetch.size) {
                    EmailSizeDecision::Allowed => {
                        if !eligible_uids.contains(&uid) {
                            eligible_uids.push(uid);
                        }
                    }
                    EmailSizeDecision::Oversized { size } => {
                        highest_uid = highest_uid.max(uid);
                        remember_uid(seen_uids, uid);
                        tracing::warn!(
                            target: "dashbeam::_events::mail_watcher::oversized_email_skipped",
                            account_id = %account.id,
                            uid,
                            size_bytes = size,
                            max_bytes = MAX_EMAIL_BODY_BYTES,
                            "skipping oversized email exceeding RFC822.SIZE cap"
                        );
                    }
                    EmailSizeDecision::MissingSize => {
                        highest_uid = highest_uid.max(uid);
                        remember_uid(seen_uids, uid);
                        tracing::warn!(
                            target: "dashbeam::_events::mail_watcher::missing_email_size",
                            account_id = %account.id,
                            uid,
                            "skipping email with missing RFC822.SIZE"
                        );
                    }
                }
            }
            Ok::<(), String>(())
        };
        with_imap_timeout(COMMAND_TIMEOUT, "uid_fetch", collect_sizes).await??;
    }

    if !eligible_uids.is_empty() {
        let uid_set = eligible_uids
            .iter()
            .map(u32::to_string)
            .collect::<Vec<_>>()
            .join(",");

        let mut body_fetches = with_imap_timeout(
            COMMAND_TIMEOUT,
            "uid_fetch",
            session.uid_fetch(&uid_set, "(UID BODY.PEEK[])"),
        )
        .await?
        .map_err(|e| sanitize_imap_error(&e))?;

        let rules = rules_rx.borrow().clone();
        let collect_bodies = async {
            while let Some(item) = body_fetches.next().await {
                let fetch = item.map_err(|e| sanitize_imap_error(&e))?;
                let Some(uid) = fetch.uid else {
                    continue;
                };
                if uid < *min_uid {
                    continue;
                }
                highest_uid = highest_uid.max(uid);
                if !remember_uid(seen_uids, uid) {
                    continue;
                }
                let Some(raw) = fetch.body() else {
                    continue;
                };
                if raw.len() > MAX_EMAIL_BODY_BYTES as usize {
                    tracing::warn!(
                        target: "dashbeam::_events::mail_watcher::oversized_body_dropped",
                        account_id = %account.id,
                        uid,
                        body_bytes = raw.len(),
                        max_bytes = MAX_EMAIL_BODY_BYTES,
                        "dropping email body exceeding size limit"
                    );
                    continue;
                }
                let Some(parsed) = MessageParser::default().parse(raw) else {
                    continue;
                };

                let sender = format_sender(parsed.from());
                let sender_email = extract_sender_email(parsed.from(), &sender);
                let subject = parsed.subject().unwrap_or("");
                let body = parsed
                    .body_text(0)
                    .map(|cow| cow.into_owned())
                    .or_else(|| parsed.body_html(0).map(|cow| strip_html_tags(&cow)))
                    .unwrap_or_default();

                if let Some(outcome) = extract_otp(&sender, subject, &body, &rules) {
                    let now = now_ms();
                    on_otp(OtpReceivedEvent {
                        id: uuid::Uuid::new_v4().simple().to_string(),
                        account_id: account.id.clone(),
                        account_label: account.label.clone(),
                        sender_email,
                        service: outcome.service,
                        code: outcome.code,
                        received_at: now,
                        expires_at: now + OTP_TTL_MS,
                    });
                }
            }
            Ok::<(), String>(())
        };
        with_imap_timeout(COMMAND_TIMEOUT, "uid_fetch", collect_bodies).await??;
        for uid in eligible_uids {
            highest_uid = highest_uid.max(uid);
            remember_uid(seen_uids, uid);
        }
    }

    if highest_uid >= *min_uid {
        *min_uid = highest_uid.saturating_add(1);
    }

    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub async fn run_account_loop<FStatus, FOtp>(
    account: MailAccountConfig,
    password: String,
    proxy_password: Option<String>,
    rules_rx: watch::Receiver<OtpFilterRules>,
    shutdown_rx: watch::Receiver<bool>,
    status_map: Arc<RwLock<std::collections::HashMap<String, MailAccountStatus>>>,
    on_status: FStatus,
    on_otp: FOtp,
) where
    FStatus: Fn(&MailAccountStatus) + Send + Sync,
    FOtp: Fn(OtpReceivedEvent) + Send + Sync,
{
    run_account_loop_with_connector(
        account,
        password,
        proxy_password,
        rules_rx,
        shutdown_rx,
        status_map,
        on_status,
        on_otp,
        None,
    )
    .await;
}

#[allow(clippy::too_many_arguments)]
async fn run_account_loop_with_connector<FStatus, FOtp>(
    account: MailAccountConfig,
    password: String,
    proxy_password: Option<String>,
    rules_rx: watch::Receiver<OtpFilterRules>,
    mut shutdown_rx: watch::Receiver<bool>,
    status_map: Arc<RwLock<std::collections::HashMap<String, MailAccountStatus>>>,
    on_status: FStatus,
    on_otp: FOtp,
    connector_override: Option<TlsConnector>,
) where
    FStatus: Fn(&MailAccountStatus) + Send + Sync,
    FOtp: Fn(OtpReceivedEvent) + Send + Sync,
{
    const BACKOFF_SECS: [u64; 5] = [2, 5, 15, 30, 60];
    let mut backoff_idx = 0usize;
    let mut baseline_uid: Option<u32> = None;
    let mut seen_uids = VecDeque::with_capacity(MAX_SEEN_UIDS);
    let mut reporter = StatusReporter::new(
        &account.id,
        account.proxy.is_enabled(),
        &status_map,
        &on_status,
    );

    let connector = match connector_override {
        Some(c) => c,
        None => match build_tls_connector() {
            Ok(c) => c,
            Err(msg) => {
                reporter.emit("error", None, Some(msg));
                return;
            }
        },
    };

    loop {
        if *shutdown_rx.borrow() {
            break;
        }

        reporter.emit("connecting", None, None);

        let mut session = match connect_and_login_with_connector(
            &account,
            &password,
            proxy_password.as_deref(),
            &connector,
        )
        .await
        {
            Ok(session) => {
                if account.proxy.is_enabled() {
                    reporter.set_proxy_ok(true, None);
                }
                session
            }
            Err(fail) => {
                if let Some(ok) = fail.proxy_ok {
                    reporter.set_proxy_ok(ok, fail.proxy_error);
                }
                let is_auth_err = fail.message.starts_with("IMAP authentication failed");
                tracing::warn!(
                    target: "dashbeam::_events::mail_watcher::connect_failed",
                    account_id = %account.id,
                    auth_error = is_auth_err,
                    "IMAP connection failed"
                );
                reporter.emit("error", None, Some(fail.message));
                if is_auth_err {
                    // Wait for explicit user restart or config edit instead of hammering credentials.
                    let _ = shutdown_rx.changed().await;
                    break;
                }
                let delay =
                    Duration::from_secs(BACKOFF_SECS[backoff_idx.min(BACKOFF_SECS.len() - 1)]);
                backoff_idx = (backoff_idx + 1).min(BACKOFF_SECS.len() - 1);
                tokio::select! {
                    _ = tokio::time::sleep(delay) => continue,
                    _ = shutdown_rx.changed() => break,
                }
            }
        };

        let supports_idle = match with_imap_timeout(
            COMMAND_TIMEOUT,
            "capabilities",
            session.capabilities(),
        )
        .await
        {
            Ok(Ok(c)) => c.has_str("IDLE"),
            Ok(Err(_)) | Err(_) => false,
        };

        let mailbox =
            match with_imap_timeout(COMMAND_TIMEOUT, "select", session.examine("INBOX")).await {
                Ok(Ok(mb)) => mb,
                Ok(Err(err)) => {
                    let msg = sanitize_imap_error(&err);
                    reporter.emit("error", None, Some(msg));
                    logout_with_timeout(session).await;
                    let delay =
                        Duration::from_secs(BACKOFF_SECS[backoff_idx.min(BACKOFF_SECS.len() - 1)]);
                    backoff_idx = (backoff_idx + 1).min(BACKOFF_SECS.len() - 1);
                    tokio::select! {
                        _ = tokio::time::sleep(delay) => continue,
                        _ = shutdown_rx.changed() => break,
                    }
                }
                Err(timeout_msg) => {
                    reporter.emit("error", None, Some(timeout_msg));
                    logout_with_timeout(session).await;
                    let delay =
                        Duration::from_secs(BACKOFF_SECS[backoff_idx.min(BACKOFF_SECS.len() - 1)]);
                    backoff_idx = (backoff_idx + 1).min(BACKOFF_SECS.len() - 1);
                    tokio::select! {
                        _ = tokio::time::sleep(delay) => continue,
                        _ = shutdown_rx.changed() => break,
                    }
                }
            };

        // Baseline UID: never scan historical unread emails on startup.
        let min_uid = baseline_uid.get_or_insert_with(|| mailbox.uid_next.unwrap_or(1));

        let mode_label = if supports_idle { "IDLE" } else { "POLL" };
        let state_label = if supports_idle {
            "listening"
        } else {
            "polling"
        };
        reporter.emit(state_label, Some(mode_label), None);

        // Drain anything that arrived between reconnects (above initial baseline).
        if let Err(err) = process_new_messages(
            &mut session,
            &account,
            &rules_rx,
            min_uid,
            &mut seen_uids,
            &on_otp,
        )
        .await
        {
            reporter.emit("error", None, Some(err));
            logout_with_timeout(session).await;
            let delay = Duration::from_secs(BACKOFF_SECS[backoff_idx.min(BACKOFF_SECS.len() - 1)]);
            backoff_idx = (backoff_idx + 1).min(BACKOFF_SECS.len() - 1);
            tokio::select! {
                _ = tokio::time::sleep(delay) => continue,
                _ = shutdown_rx.changed() => break,
            }
        }
        backoff_idx = 0;

        loop {
            if *shutdown_rx.borrow() {
                logout_with_timeout(session).await;
                reporter.emit("stopped", None, None);
                return;
            }

            if supports_idle {
                let mut idle = session.idle();
                match with_imap_timeout(COMMAND_TIMEOUT, "idle init", idle.init()).await {
                    Ok(Ok(())) => {}
                    Ok(Err(err)) => {
                        let msg = sanitize_imap_error(&err);
                        reporter.emit("error", None, Some(msg));
                        break;
                    }
                    Err(timeout_msg) => {
                        reporter.emit("error", None, Some(timeout_msg));
                        break;
                    }
                }

                let wait_outcome = {
                    let (wait_fut, stop_source) = idle.wait_with_timeout(IDLE_RENEW_TIMEOUT);
                    let guarded_wait =
                        tokio::time::timeout(IDLE_RENEW_TIMEOUT + IDLE_GRACE_TIMEOUT, wait_fut);
                    tokio::select! {
                        res = guarded_wait => match res {
                            Ok(inner) => Some(inner),
                            Err(_) => Some(Ok(IdleResponse::Timeout)),
                        },
                        _ = shutdown_rx.changed() => {
                            drop(stop_source);
                            None
                        }
                    }
                };

                session = match with_imap_timeout(COMMAND_TIMEOUT, "idle done", idle.done()).await {
                    Ok(Ok(s)) => s,
                    Ok(Err(err)) => {
                        let msg = sanitize_imap_error(&err);
                        reporter.emit("error", None, Some(msg));
                        break;
                    }
                    Err(timeout_msg) => {
                        reporter.emit("error", None, Some(timeout_msg));
                        break;
                    }
                };

                match wait_outcome {
                    None => {
                        logout_with_timeout(session).await;
                        reporter.emit("stopped", None, None);
                        return;
                    }
                    Some(Ok(IdleResponse::NewData(_))) | Some(Ok(IdleResponse::Timeout)) => {
                        if let Err(err) = process_new_messages(
                            &mut session,
                            &account,
                            &rules_rx,
                            min_uid,
                            &mut seen_uids,
                            &on_otp,
                        )
                        .await
                        {
                            reporter.emit("error", None, Some(err));
                            logout_with_timeout(session).await;
                            break;
                        }
                        backoff_idx = 0;
                    }
                    Some(Ok(IdleResponse::ManualInterrupt)) => {
                        backoff_idx = 0;
                    }
                    Some(Err(err)) => {
                        let msg = sanitize_imap_error(&err);
                        reporter.emit("error", None, Some(msg));
                        logout_with_timeout(session).await;
                        break;
                    }
                }
            } else {
                tokio::select! {
                    _ = tokio::time::sleep(POLL_INTERVAL) => {}
                    _ = shutdown_rx.changed() => {
                        logout_with_timeout(session).await;
                        reporter.emit("stopped", None, None);
                        return;
                    }
                }
                if let Err(err) = process_new_messages(
                    &mut session,
                    &account,
                    &rules_rx,
                    min_uid,
                    &mut seen_uids,
                    &on_otp,
                )
                .await
                {
                    reporter.emit("error", None, Some(err));
                    logout_with_timeout(session).await;
                    break;
                }
                backoff_idx = 0;
            }
        }

        let delay = Duration::from_secs(BACKOFF_SECS[backoff_idx.min(BACKOFF_SECS.len() - 1)]);
        backoff_idx = (backoff_idx + 1).min(BACKOFF_SECS.len() - 1);
        tokio::select! {
            _ = tokio::time::sleep(delay) => continue,
            _ = shutdown_rx.changed() => break,
        }
    }

    reporter.emit("stopped", None, None);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mail_watcher::config::{MailProxyConfig, ProxyType};
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
    use tokio::net::TcpListener;

    async fn read_http_connect_head(sock: &mut TcpStream) -> String {
        let mut buf = Vec::new();
        let mut b = [0u8; 1];
        loop {
            let n = sock.read(&mut b).await.unwrap();
            assert!(n > 0, "unexpected EOF before CONNECT headers finished");
            buf.push(b[0]);
            if buf.ends_with(b"\r\n\r\n") {
                break;
            }
        }
        String::from_utf8_lossy(&buf).into_owned()
    }

    fn proxied_plain_account(proxy_port: u16) -> MailAccountConfig {
        MailAccountConfig {
            id: "acc-test".to_string(),
            label: "TestMail".to_string(),
            imap_host: "imap.example.com".to_string(),
            imap_port: 143,
            username: "alice@example.com".to_string(),
            use_tls: false,
            enabled: true,
            proxy: MailProxyConfig {
                proxy_type: ProxyType::Http,
                host: "127.0.0.1".to_string(),
                port: Some(proxy_port),
                username: String::new(),
            },
        }
    }

    #[tokio::test]
    async fn test_connection_stage1_proxy_failure_reports_proxy_error() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();

        tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let _ = read_http_connect_head(&mut sock).await;
            sock.write_all(b"HTTP/1.1 407 Proxy Authentication Required\r\n\r\n")
                .await
                .unwrap();
        });

        let account = proxied_plain_account(port);
        let res = test_connection(&account, "secret", None).await.unwrap();
        assert!(!res.ok);
        assert_eq!(res.proxy_ok, Some(false));
        assert!(res.proxy_error.as_deref().unwrap_or("").contains("407"));
    }

    fn build_test_tls_pair(hostname: &str) -> (tokio_rustls::TlsAcceptor, TlsConnector) {
        use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};

        let certified = rcgen::generate_simple_self_signed(vec![hostname.to_string()]).unwrap();
        let cert_der = CertificateDer::from(certified.cert.der().to_vec());
        let key_der = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(
            certified.signing_key.serialize_der(),
        ));

        let server_cfg = rustls::ServerConfig::builder_with_provider(Arc::new(
            rustls::crypto::ring::default_provider(),
        ))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![cert_der.clone()], key_der)
        .unwrap();
        let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(server_cfg));

        let mut roots = rustls::RootCertStore::empty();
        roots.add(cert_der).unwrap();
        let client_cfg = rustls::ClientConfig::builder_with_provider(Arc::new(
            rustls::crypto::ring::default_provider(),
        ))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
        let connector = TlsConnector::from(Arc::new(client_cfg));

        (acceptor, connector)
    }

    async fn read_line_cr_lf(sock: &mut TcpStream) -> String {
        let mut buf = Vec::new();
        let mut b = [0u8; 1];
        loop {
            let n = sock.read(&mut b).await.unwrap();
            assert!(n > 0, "unexpected EOF while reading IMAP line");
            buf.push(b[0]);
            if b[0] == b'\n' {
                break;
            }
        }
        String::from_utf8_lossy(&buf).into_owned()
    }

    async fn accept_starttls(
        mut sock: TcpStream,
        acceptor: tokio_rustls::TlsAcceptor,
    ) -> tokio_rustls::server::TlsStream<TcpStream> {
        sock.write_all(b"* OK [CAPABILITY IMAP4rev1 STARTTLS] Mock IMAP ready\r\n")
            .await
            .unwrap();
        let line = read_line_cr_lf(&mut sock).await;
        let mut parts = line.split_whitespace();
        let tag = parts.next().unwrap();
        let cmd = parts.next().unwrap().to_ascii_uppercase();
        assert_eq!(cmd, "STARTTLS", "client must issue STARTTLS before LOGIN");
        let reply = format!("{tag} OK Begin TLS negotiation now\r\n");
        sock.write_all(reply.as_bytes()).await.unwrap();
        acceptor.accept(sock).await.unwrap()
    }

    #[tokio::test]
    async fn test_connection_stage2_imap_auth_failure_keeps_proxy_green() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let (acceptor, connector) = build_test_tls_pair("imap.example.com");

        let server = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let req = read_http_connect_head(&mut sock).await;
            assert!(req.starts_with("CONNECT imap.example.com:143 HTTP/1.1\r\n"));
            sock.write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
                .await
                .unwrap();

            let tls = accept_starttls(sock, acceptor).await;
            let mut reader = BufReader::new(tls);
            let mut line = String::new();
            let n = reader.read_line(&mut line).await.unwrap();
            assert!(n > 0);
            let tag = line.split_whitespace().next().unwrap();
            let reply = format!("{tag} NO [AUTHENTICATIONFAILED] Invalid credentials\r\n");
            reader
                .into_inner()
                .write_all(reply.as_bytes())
                .await
                .unwrap();
        });

        let account = proxied_plain_account(port);
        let res = test_connection_with_connector(&account, "wrong-pw", None, &connector)
            .await
            .unwrap();
        assert!(!res.ok);
        assert_eq!(res.proxy_ok, Some(true));
        assert_eq!(res.proxy_error, None);
        assert!(res.message.starts_with("IMAP authentication failed"));
        assert!(!res.message.contains("wrong-pw"));
        server.await.unwrap();
    }

    #[tokio::test]
    async fn test_connection_over_proxy_reports_idle_and_uidnext() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let (acceptor, connector) = build_test_tls_pair("imap.example.com");

        let server = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let _ = read_http_connect_head(&mut sock).await;
            sock.write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
                .await
                .unwrap();
            // Delay the server greeting slightly and verify the client sends nothing
            // before receiving `* OK`.
            tokio::time::sleep(Duration::from_millis(25)).await;
            let mut probe = [0u8; 8];
            assert!(
                matches!(sock.try_read(&mut probe), Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock),
                "client pipelined before receiving IMAP greeting"
            );
            let tls = accept_starttls(sock, acceptor).await;

            let mut reader = BufReader::new(tls);
            loop {
                let mut line = String::new();
                let n = reader.read_line(&mut line).await.unwrap();
                if n == 0 {
                    break;
                }
                let mut parts = line.split_whitespace();
                let tag = parts.next().unwrap_or("A0");
                let cmd = parts.next().unwrap_or("").to_ascii_uppercase();
                let resp = match cmd.as_str() {
                    "LOGIN" => format!("{tag} OK LOGIN completed\r\n"),
                    "CAPABILITY" => format!("* CAPABILITY IMAP4rev1 IDLE\r\n{tag} OK CAPABILITY completed\r\n"),
                    "EXAMINE" => format!(
                        "* 0 EXISTS\r\n* OK [UIDNEXT 42] Predicted next UID\r\n{tag} OK [READ-ONLY] EXAMINE completed\r\n"
                    ),
                    "LOGOUT" => {
                        let out = format!("* BYE Logging out\r\n{tag} OK LOGOUT completed\r\n");
                        reader.get_mut().write_all(out.as_bytes()).await.unwrap();
                        break;
                    }
                    _ => format!("{tag} OK\r\n"),
                };
                reader.get_mut().write_all(resp.as_bytes()).await.unwrap();
            }
        });

        let account = proxied_plain_account(port);
        let res = test_connection_with_connector(&account, "good-pw", None, &connector)
            .await
            .unwrap();
        assert!(res.ok, "unexpected failure: {}", res.message);
        assert_eq!(res.proxy_ok, Some(true));
        assert_eq!(res.proxy_error, None);
        assert!(res.supports_idle);
        assert_eq!(res.uid_next, Some(42));
        server.await.unwrap();
    }

    #[tokio::test]
    async fn test_connection_refuses_cleartext_when_starttls_rejected() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let (_acceptor, connector) = build_test_tls_pair("imap.example.com");

        let server = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let _ = read_http_connect_head(&mut sock).await;
            sock.write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
                .await
                .unwrap();
            sock.write_all(b"* OK Ready\r\n").await.unwrap();
            let line = read_line_cr_lf(&mut sock).await;
            assert!(line.to_ascii_uppercase().contains("STARTTLS"));
            let tag = line.split_whitespace().next().unwrap();
            sock.write_all(format!("{tag} NO STARTTLS unavailable\r\n").as_bytes())
                .await
                .unwrap();
            // Client must immediately disconnect without sending LOGIN or credentials.
            let mut rest = Vec::new();
            let _ =
                tokio::time::timeout(Duration::from_millis(200), sock.read_to_end(&mut rest)).await;
            let leaked = String::from_utf8_lossy(&rest);
            assert!(
                !leaked.to_ascii_uppercase().contains("LOGIN") && !leaked.contains("super-secret"),
                "client sent credentials after STARTTLS rejection: {leaked}"
            );
        });

        let account = proxied_plain_account(port);
        let res = test_connection_with_connector(&account, "super-secret", None, &connector)
            .await
            .unwrap();
        assert!(!res.ok);
        assert!(res.message.contains("refusing cleartext"));
        assert!(!res.message.starts_with("IMAP authentication failed"));
        server.await.unwrap();
    }

    #[tokio::test]
    async fn test_connection_implicit_tls_and_config_reuse() {
        let cfg1 = shared_tls_config().unwrap();
        let cfg2 = shared_tls_config().unwrap();
        assert!(
            Arc::ptr_eq(&cfg1, &cfg2),
            "TLS ClientConfig must be cached via OnceLock"
        );

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let (acceptor, connector) = build_test_tls_pair("imap.example.com");

        let server = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let _ = read_http_connect_head(&mut sock).await;
            sock.write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
                .await
                .unwrap();
            let mut tls = acceptor.accept(sock).await.unwrap();
            tls.write_all(b"* OK [CAPABILITY IMAP4rev1 IDLE] Implicit TLS ready\r\n")
                .await
                .unwrap();
            let mut reader = BufReader::new(tls);
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).await.unwrap() == 0 {
                    break;
                }
                let mut parts = line.split_whitespace();
                let tag = parts.next().unwrap_or("A0");
                let cmd = parts.next().unwrap_or("").to_ascii_uppercase();
                let resp = match cmd.as_str() {
                    "LOGIN" => format!("{tag} OK LOGIN completed\r\n"),
                    "CAPABILITY" => format!("* CAPABILITY IMAP4rev1 IDLE\r\n{tag} OK\r\n"),
                    "EXAMINE" => format!("* 0 EXISTS\r\n* OK [UIDNEXT 7] Next\r\n{tag} OK\r\n"),
                    "LOGOUT" => {
                        let out = format!("* BYE\r\n{tag} OK\r\n");
                        reader.get_mut().write_all(out.as_bytes()).await.unwrap();
                        break;
                    }
                    _ => format!("{tag} OK\r\n"),
                };
                reader.get_mut().write_all(resp.as_bytes()).await.unwrap();
            }
        });

        let mut account = proxied_plain_account(port);
        account.imap_port = 993;
        account.use_tls = true;
        let res = test_connection_with_connector(&account, "good-pw", None, &connector)
            .await
            .unwrap();
        assert!(res.ok, "unexpected failure: {}", res.message);
        assert!(res.supports_idle);
        assert_eq!(res.uid_next, Some(7));
        server.await.unwrap();
    }

    #[test]
    fn sanitize_imap_error_hides_raw_server_banner_and_secrets() {
        let err = async_imap::error::Error::No("secret-token-123 internal host 10.0.0.4".into());
        let sanitized = sanitize_imap_error(&err);
        assert!(!sanitized.contains("secret-token-123"));
        assert!(!sanitized.contains("10.0.0.4"));
        assert_eq!(sanitized, "IMAP server rejected the request");
    }

    #[tokio::test]
    async fn run_account_loop_emits_green_proxy_when_imap_auth_fails() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let (acceptor, connector) = build_test_tls_pair("imap.example.com");

        tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let _ = read_http_connect_head(&mut sock).await;
            sock.write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
                .await
                .unwrap();
            let tls = accept_starttls(sock, acceptor).await;
            let mut reader = BufReader::new(tls);
            let mut line = String::new();
            let _ = reader.read_line(&mut line).await.unwrap();
            let tag = line.split_whitespace().next().unwrap_or("A0");
            let reply = format!("{tag} NO [AUTHENTICATIONFAILED] Invalid credentials\r\n");
            let _ = reader.into_inner().write_all(reply.as_bytes()).await;
        });

        let account = proxied_plain_account(port);
        let (_rules_tx, rules_rx) = watch::channel(OtpFilterRules::default());
        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let status_map = Arc::new(RwLock::new(std::collections::HashMap::new()));
        let recorded = Arc::new(std::sync::Mutex::new(Vec::<MailAccountStatus>::new()));
        let recorded_cb = Arc::clone(&recorded);
        let shutdown_trigger = shutdown_tx.clone();

        run_account_loop_with_connector(
            account,
            "bad-pw".to_string(),
            None,
            rules_rx,
            shutdown_rx,
            status_map,
            move |st| {
                recorded_cb.lock().unwrap().push(st.clone());
                if st.state == "error" {
                    let _ = shutdown_trigger.send(true);
                }
            },
            |_otp| {},
            Some(connector),
        )
        .await;

        let events = recorded.lock().unwrap();
        let err_event = events
            .iter()
            .find(|s| s.state == "error")
            .expect("error status should be emitted");
        assert_eq!(err_event.proxy_state.as_deref(), Some("ok"));
        assert_eq!(err_event.proxy_error, None);
        assert!(err_event
            .last_error
            .as_deref()
            .unwrap_or("")
            .starts_with("IMAP authentication failed"));
    }

    #[test]
    fn extract_sender_email_parses_pure_address_or_falls_back() {
        let raw = b"From: \"=?UTF-8?B?6ZmI5piO?=\" <932392374@qq.com>\r\nSubject: Test\r\n\r\nhi";
        let parsed = MessageParser::default().parse(raw).unwrap();
        let formatted = format_sender(parsed.from());
        assert_eq!(
            extract_sender_email(parsed.from(), &formatted),
            "932392374@qq.com"
        );
        assert_eq!(
            extract_sender_email(None, "security@github.com"),
            "security@github.com"
        );
    }

    #[test]
    fn strip_html_tags_drops_style_script_and_decodes_entities() {
        let html = "<html><head><style>.code{color:#123456;font-size:14px;}</style><script>const x=999999;</script></head><body><script src=\"x.js\"/><p>Your&nbsp;code&amp;key:&nbsp;<b>482910</b>&#33;</p></body></html>";
        let text = strip_html_tags(html);
        assert!(!text.contains("123456"));
        assert!(!text.contains("999999"));
        assert!(text.contains("Your code&key:  482910 !"));
    }
}
