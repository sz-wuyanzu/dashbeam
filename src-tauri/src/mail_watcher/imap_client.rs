//! Async IMAP IDLE + polling client for a single configured mailbox.

use std::collections::VecDeque;
use std::fmt;
use std::pin::Pin;
use std::sync::{Arc, RwLock};
use std::task::{Context, Poll};
use std::time::Duration;

use async_imap::extensions::idle::IdleResponse;
use futures::StreamExt;
use mail_parser::{Address, MessageParser};
use rustls::pki_types::ServerName;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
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
const IDLE_RENEW_TIMEOUT: Duration = Duration::from_secs(20 * 60);
const POLL_INTERVAL: Duration = Duration::from_secs(15);
const MAX_SEEN_UIDS: usize = 256;
const OTP_TTL_MS: u64 = 10 * 60 * 1000;

enum ImapStream {
    Tls(Box<TlsStream<TcpStream>>),
    Plain(TcpStream),
}

impl fmt::Debug for ImapStream {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Tls(_) => f.write_str("ImapStream::Tls"),
            Self::Plain(_) => f.write_str("ImapStream::Plain"),
        }
    }
}

impl AsyncRead for ImapStream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        match &mut *self {
            Self::Tls(stream) => Pin::new(&mut **stream).poll_read(cx, buf),
            Self::Plain(stream) => Pin::new(stream).poll_read(cx, buf),
        }
    }
}

impl AsyncWrite for ImapStream {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        match &mut *self {
            Self::Tls(stream) => Pin::new(&mut **stream).poll_write(cx, buf),
            Self::Plain(stream) => Pin::new(stream).poll_write(cx, buf),
        }
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        match &mut *self {
            Self::Tls(stream) => Pin::new(&mut **stream).poll_flush(cx),
            Self::Plain(stream) => Pin::new(stream).poll_flush(cx),
        }
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        match &mut *self {
            Self::Tls(stream) => Pin::new(&mut **stream).poll_shutdown(cx),
            Self::Plain(stream) => Pin::new(stream).poll_shutdown(cx),
        }
    }
}

fn build_tls_connector() -> Result<TlsConnector, String> {
    let mut roots = rustls::RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    let config = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .map_err(|e| format!("TLS config error: {e}"))?
    .with_root_certificates(roots)
    .with_no_client_auth();
    Ok(TlsConnector::from(Arc::new(config)))
}

struct ConnectFailure {
    message: String,
    proxy_ok: Option<bool>,
    proxy_error: Option<String>,
}

async fn connect_and_login(
    account: &MailAccountConfig,
    password: &str,
    proxy_password: Option<&str>,
) -> Result<async_imap::Session<ImapStream>, ConnectFailure> {
    let has_proxy = account.proxy.is_enabled();
    let (tcp, used_proxy) = connect_target_stream(
        account.imap_host.trim(),
        account.imap_port,
        &account.proxy,
        proxy_password,
        CONNECT_TIMEOUT,
    )
    .await
    .map_err(|err| ConnectFailure {
        message: err.message.clone(),
        proxy_ok: has_proxy.then_some(false),
        proxy_error: has_proxy.then_some(err.message),
    })?;

    let proxy_ok = used_proxy.then_some(true);

    let stream = if account.use_tls {
        let connector = build_tls_connector().map_err(|message| ConnectFailure {
            message,
            proxy_ok,
            proxy_error: None,
        })?;
        let server_name =
            ServerName::try_from(account.imap_host.trim().to_string()).map_err(|_| {
                ConnectFailure {
                    message: "Invalid IMAP server hostname for TLS".to_string(),
                    proxy_ok,
                    proxy_error: None,
                }
            })?;
        let tls = tokio::time::timeout(CONNECT_TIMEOUT, connector.connect(server_name, tcp))
            .await
            .map_err(|_| ConnectFailure {
                message: "IMAP TLS handshake timed out".to_string(),
                proxy_ok,
                proxy_error: None,
            })?
            .map_err(|e| ConnectFailure {
                message: format!("IMAP TLS handshake failed: {e}"),
                proxy_ok,
                proxy_error: None,
            })?;
        ImapStream::Tls(Box::new(tls))
    } else {
        ImapStream::Plain(tcp)
    };

    let mut client = async_imap::Client::new(stream);
    // RFC 3501 / async-imap requires consuming the server greeting (* OK / * PREAUTH)
    // before issuing LOGIN so we never pipeline credentials before the banner arrives.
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
                message: format!("IMAP greeting error: {err}"),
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

    let session = tokio::time::timeout(
        CONNECT_TIMEOUT,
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

fn sanitize_imap_error(err: &async_imap::error::Error) -> String {
    let raw = err.to_string();
    if raw.to_ascii_lowercase().contains("authentication")
        || raw.to_ascii_lowercase().contains("invalid credentials")
        || raw.to_ascii_lowercase().contains("login failed")
    {
        return "IMAP authentication failed (check username or app password)".to_string();
    }
    format!("IMAP error: {raw}")
}

pub async fn test_connection(
    account: &MailAccountConfig,
    password: &str,
    proxy_password: Option<&str>,
) -> Result<TestConnectionResult, String> {
    let proxy_ok = account.proxy.is_enabled().then_some(true);
    let mut session = match connect_and_login(account, password, proxy_password).await {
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
    let caps = match session.capabilities().await {
        Ok(caps) => caps,
        Err(err) => {
            return Ok(TestConnectionResult {
                ok: false,
                supports_idle: false,
                uid_next: None,
                message: sanitize_imap_error(&err),
                proxy_ok,
                proxy_error: None,
            });
        }
    };
    let supports_idle = caps.has_str("IDLE");
    let mailbox = match session.examine("INBOX").await {
        Ok(mb) => mb,
        Err(err) => {
            return Ok(TestConnectionResult {
                ok: false,
                supports_idle,
                uid_next: None,
                message: sanitize_imap_error(&err),
                proxy_ok,
                proxy_error: None,
            });
        }
    };
    let uid_next = mailbox.uid_next;
    let _ = session.logout().await;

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
    let mut fetches = session
        .uid_fetch(&range, "(UID BODY.PEEK[])")
        .await
        .map_err(|e| sanitize_imap_error(&e))?;

    let rules = rules_rx.borrow().clone();
    let mut highest_uid = min_uid.saturating_sub(1);

    while let Some(item) = fetches.next().await {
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
    mut shutdown_rx: watch::Receiver<bool>,
    status_map: Arc<RwLock<std::collections::HashMap<String, MailAccountStatus>>>,
    on_status: FStatus,
    on_otp: FOtp,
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

    loop {
        if *shutdown_rx.borrow() {
            break;
        }

        reporter.emit("connecting", None, None);

        let mut session =
            match connect_and_login(&account, &password, proxy_password.as_deref()).await {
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
                    let is_auth_err = fail.message.to_ascii_lowercase().contains("authentication");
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

        let supports_idle = session
            .capabilities()
            .await
            .map(|c| c.has_str("IDLE"))
            .unwrap_or(false);

        let mailbox = match session.examine("INBOX").await {
            Ok(mb) => mb,
            Err(err) => {
                let msg = sanitize_imap_error(&err);
                reporter.emit("error", None, Some(msg));
                let _ = session.logout().await;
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
            let _ = session.logout().await;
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
                let _ = session.logout().await;
                reporter.emit("stopped", None, None);
                return;
            }

            if supports_idle {
                let mut idle = session.idle();
                if let Err(err) = idle.init().await {
                    let msg = sanitize_imap_error(&err);
                    reporter.emit("error", None, Some(msg));
                    break;
                }

                let wait_outcome = {
                    let (wait_fut, stop_source) = idle.wait_with_timeout(IDLE_RENEW_TIMEOUT);
                    tokio::select! {
                        res = wait_fut => Some(res),
                        _ = shutdown_rx.changed() => {
                            drop(stop_source);
                            None
                        }
                    }
                };

                session = match idle.done().await {
                    Ok(s) => s,
                    Err(err) => {
                        let msg = sanitize_imap_error(&err);
                        reporter.emit("error", None, Some(msg));
                        break;
                    }
                };

                match wait_outcome {
                    None => {
                        let _ = session.logout().await;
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
                            let _ = session.logout().await;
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
                        let _ = session.logout().await;
                        break;
                    }
                }
            } else {
                tokio::select! {
                    _ = tokio::time::sleep(POLL_INTERVAL) => {}
                    _ = shutdown_rx.changed() => {
                        let _ = session.logout().await;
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
                    let _ = session.logout().await;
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

    #[tokio::test]
    async fn test_connection_stage2_imap_auth_failure_keeps_proxy_green() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();

        let server = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let req = read_http_connect_head(&mut sock).await;
            assert!(req.starts_with("CONNECT imap.example.com:143 HTTP/1.1\r\n"));
            sock.write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
                .await
                .unwrap();

            sock.write_all(b"* OK [CAPABILITY IMAP4rev1 IDLE] Mock IMAP ready\r\n")
                .await
                .unwrap();
            let mut reader = BufReader::new(sock);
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
        let res = test_connection(&account, "wrong-pw", None).await.unwrap();
        assert!(!res.ok);
        assert_eq!(res.proxy_ok, Some(true));
        assert_eq!(res.proxy_error, None);
        assert!(res.message.to_ascii_lowercase().contains("authentication"));
        server.await.unwrap();
    }

    #[tokio::test]
    async fn test_connection_over_proxy_reports_idle_and_uidnext() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();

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
                "client pipelined LOGIN before receiving IMAP greeting"
            );
            sock.write_all(b"* OK Mock IMAP ready\r\n").await.unwrap();

            let mut reader = BufReader::new(sock);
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
        let res = test_connection(&account, "good-pw", None).await.unwrap();
        assert!(res.ok);
        assert_eq!(res.proxy_ok, Some(true));
        assert_eq!(res.proxy_error, None);
        assert!(res.supports_idle);
        assert_eq!(res.uid_next, Some(42));
        server.await.unwrap();
    }

    #[tokio::test]
    async fn run_account_loop_emits_green_proxy_when_imap_auth_fails() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();

        tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let _ = read_http_connect_head(&mut sock).await;
            sock.write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
                .await
                .unwrap();
            sock.write_all(b"* OK Ready\r\n").await.unwrap();
            let mut reader = BufReader::new(sock);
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

        run_account_loop(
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
        )
        .await;

        let events = recorded.lock().unwrap();
        let err_event = events
            .iter()
            .find(|s| s.state == "error")
            .expect("error status should be emitted");
        assert_eq!(err_event.proxy_state.as_deref(), Some("ok"));
        assert_eq!(err_event.proxy_error, None);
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
