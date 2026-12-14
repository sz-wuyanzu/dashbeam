//! Lightweight async HTTP CONNECT and SOCKS5 proxy tunneling for IMAP.
//!
//! Both protocols send target hostnames directly to the proxy for remote DNS
//! resolution (avoiding local DNS pollution and Fake-IP issues).

use std::net::IpAddr;
use std::time::Duration;

use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

use super::config::{MailProxyConfig, ProxyType};

const MAX_HTTP_HEADER_BYTES: usize = 8192;

#[derive(Debug, Clone)]
pub struct ProxyConnectError {
    pub message: String,
}

impl std::fmt::Display for ProxyConnectError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

/// Connects to `target_host:target_port`, optionally tunneling through the
/// configured HTTP CONNECT or SOCKS5 proxy.
pub async fn connect_target_stream(
    target_host: &str,
    target_port: u16,
    proxy: &MailProxyConfig,
    proxy_password: Option<&str>,
    timeout: Duration,
) -> Result<(TcpStream, bool), ProxyConnectError> {
    if proxy.proxy_type == ProxyType::None {
        let addr = format!("{target_host}:{target_port}");
        let stream = tokio::time::timeout(timeout, TcpStream::connect(&addr))
            .await
            .map_err(|_| ProxyConnectError {
                message: format!("Timed out connecting to {addr}"),
            })?
            .map_err(|e| ProxyConnectError {
                message: format!("TCP connection to {addr} failed: {e}"),
            })?;
        return Ok((stream, false));
    }

    let proxy_port = proxy.port.unwrap_or(match proxy.proxy_type {
        ProxyType::Http => 7890,
        ProxyType::Socks5 => 1080,
        ProxyType::None => 0,
    });
    let proxy_addr = format!("{}:{}", proxy.host.trim(), proxy_port);

    let mut stream = tokio::time::timeout(timeout, TcpStream::connect(&proxy_addr))
        .await
        .map_err(|_| ProxyConnectError {
            message: format!("Timed out connecting to proxy {proxy_addr}"),
        })?
        .map_err(|e| ProxyConnectError {
            message: format!("Failed to reach proxy {proxy_addr}: {e}"),
        })?;

    match proxy.proxy_type {
        ProxyType::Http => {
            tokio::time::timeout(
                timeout,
                handshake_http_connect(
                    &mut stream,
                    target_host,
                    target_port,
                    proxy.username.trim(),
                    proxy_password,
                ),
            )
            .await
            .map_err(|_| ProxyConnectError {
                message: format!("Timed out during HTTP proxy tunnel via {proxy_addr}"),
            })??;
        }
        ProxyType::Socks5 => {
            tokio::time::timeout(
                timeout,
                handshake_socks5(
                    &mut stream,
                    target_host,
                    target_port,
                    proxy.username.trim(),
                    proxy_password,
                ),
            )
            .await
            .map_err(|_| ProxyConnectError {
                message: format!("Timed out during SOCKS5 proxy tunnel via {proxy_addr}"),
            })??;
        }
        ProxyType::None => unreachable!(),
    }

    Ok((stream, true))
}

async fn handshake_http_connect(
    stream: &mut TcpStream,
    target_host: &str,
    target_port: u16,
    username: &str,
    password: Option<&str>,
) -> Result<(), ProxyConnectError> {
    let authority = format_authority(target_host, target_port);
    let mut req = format!(
        "CONNECT {authority} HTTP/1.1\r\nHost: {authority}\r\nProxy-Connection: Keep-Alive\r\n"
    );

    if !username.is_empty() || password.is_some_and(|p| !p.is_empty()) {
        let creds = format!("{username}:{}", password.unwrap_or(""));
        let encoded = BASE64.encode(creds.as_bytes());
        req.push_str(&format!("Proxy-Authorization: Basic {encoded}\r\n"));
    }
    req.push_str("\r\n");

    stream
        .write_all(req.as_bytes())
        .await
        .map_err(|e| ProxyConnectError {
            message: format!("Failed writing HTTP CONNECT request: {e}"),
        })?;
    stream.flush().await.map_err(|e| ProxyConnectError {
        message: format!("Failed flushing HTTP CONNECT request: {e}"),
    })?;

    // Read byte-by-byte until CRLFCRLF so we never over-read the start of TLS ServerHello.
    let mut header_buf = Vec::with_capacity(256);
    let mut byte = [0u8; 1];
    loop {
        let n = stream
            .read(&mut byte)
            .await
            .map_err(|e| ProxyConnectError {
                message: format!("Failed reading HTTP proxy response: {e}"),
            })?;
        if n == 0 {
            return Err(ProxyConnectError {
                message: "Proxy closed connection during HTTP CONNECT handshake".to_string(),
            });
        }
        header_buf.push(byte[0]);
        if header_buf.ends_with(b"\r\n\r\n") {
            break;
        }
        if header_buf.len() >= MAX_HTTP_HEADER_BYTES {
            return Err(ProxyConnectError {
                message: "HTTP proxy response headers exceeded size limit".to_string(),
            });
        }
    }

    let text = String::from_utf8_lossy(&header_buf);
    let status_line = text.lines().next().unwrap_or("").trim();
    let code = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse::<u16>().ok());

    match code {
        Some(200..=299) => Ok(()),
        Some(407) => Err(ProxyConnectError {
            message: "HTTP proxy authentication failed (407 Proxy Authentication Required)"
                .to_string(),
        }),
        Some(other) => Err(ProxyConnectError {
            message: format!("HTTP proxy rejected CONNECT with status {other}: {status_line}"),
        }),
        None => Err(ProxyConnectError {
            message: format!("Invalid HTTP proxy response: {status_line}"),
        }),
    }
}

async fn handshake_socks5(
    stream: &mut TcpStream,
    target_host: &str,
    target_port: u16,
    username: &str,
    password: Option<&str>,
) -> Result<(), ProxyConnectError> {
    let has_auth = !username.is_empty() || password.is_some_and(|p| !p.is_empty());
    let greeting: Vec<u8> = if has_auth {
        vec![0x05, 0x02, 0x00, 0x02]
    } else {
        vec![0x05, 0x01, 0x00]
    };

    stream
        .write_all(&greeting)
        .await
        .map_err(|e| ProxyConnectError {
            message: format!("Failed writing SOCKS5 greeting: {e}"),
        })?;

    let mut method_resp = [0u8; 2];
    stream
        .read_exact(&mut method_resp)
        .await
        .map_err(|e| ProxyConnectError {
            message: format!("Failed reading SOCKS5 method response: {e}"),
        })?;

    if method_resp[0] != 0x05 {
        return Err(ProxyConnectError {
            message: format!("Unexpected SOCKS version in reply: {}", method_resp[0]),
        });
    }

    match method_resp[1] {
        0x00 => {}
        0x02 => {
            if !has_auth {
                return Err(ProxyConnectError {
                    message: "SOCKS5 proxy requires username and password".to_string(),
                });
            }
            let pass_bytes = password.unwrap_or("").as_bytes();
            let user_bytes = username.as_bytes();
            if user_bytes.len() > 255 || pass_bytes.len() > 255 {
                return Err(ProxyConnectError {
                    message: "SOCKS5 proxy username or password exceeds 255 bytes".to_string(),
                });
            }

            let mut auth_req = Vec::with_capacity(3 + user_bytes.len() + pass_bytes.len());
            auth_req.push(0x01);
            auth_req.push(user_bytes.len() as u8);
            auth_req.extend_from_slice(user_bytes);
            auth_req.push(pass_bytes.len() as u8);
            auth_req.extend_from_slice(pass_bytes);

            stream
                .write_all(&auth_req)
                .await
                .map_err(|e| ProxyConnectError {
                    message: format!("Failed writing SOCKS5 auth request: {e}"),
                })?;

            let mut auth_resp = [0u8; 2];
            stream
                .read_exact(&mut auth_resp)
                .await
                .map_err(|e| ProxyConnectError {
                    message: format!("Failed reading SOCKS5 auth response: {e}"),
                })?;

            if auth_resp[1] != 0x00 {
                return Err(ProxyConnectError {
                    message: "SOCKS5 proxy authentication failed".to_string(),
                });
            }
        }
        0xFF => {
            return Err(ProxyConnectError {
                message: "SOCKS5 proxy rejected all offered authentication methods".to_string(),
            });
        }
        other => {
            return Err(ProxyConnectError {
                message: format!("SOCKS5 proxy selected unsupported auth method 0x{other:02x}"),
            });
        }
    }

    let mut req = Vec::with_capacity(7 + target_host.len());
    req.push(0x05); // VER
    req.push(0x01); // CMD = CONNECT
    req.push(0x00); // RSV

    if let Ok(ip) = target_host.parse::<IpAddr>() {
        match ip {
            IpAddr::V4(v4) => {
                req.push(0x01);
                req.extend_from_slice(&v4.octets());
            }
            IpAddr::V6(v6) => {
                req.push(0x04);
                req.extend_from_slice(&v6.octets());
            }
        }
    } else {
        let domain = target_host.as_bytes();
        if domain.is_empty() || domain.len() > 255 {
            return Err(ProxyConnectError {
                message: "IMAP host length is invalid for SOCKS5 request".to_string(),
            });
        }
        req.push(0x03);
        req.push(domain.len() as u8);
        req.extend_from_slice(domain);
    }
    req.extend_from_slice(&target_port.to_be_bytes());

    stream
        .write_all(&req)
        .await
        .map_err(|e| ProxyConnectError {
            message: format!("Failed writing SOCKS5 CONNECT request: {e}"),
        })?;
    stream.flush().await.map_err(|e| ProxyConnectError {
        message: format!("Failed flushing SOCKS5 CONNECT request: {e}"),
    })?;

    let mut head = [0u8; 4];
    stream
        .read_exact(&mut head)
        .await
        .map_err(|e| ProxyConnectError {
            message: format!("Failed reading SOCKS5 CONNECT reply: {e}"),
        })?;

    if head[0] != 0x05 {
        return Err(ProxyConnectError {
            message: format!("Invalid SOCKS5 reply version: {}", head[0]),
        });
    }
    if head[1] != 0x00 {
        return Err(ProxyConnectError {
            message: format!("SOCKS5 proxy error: {}", socks5_reply_reason(head[1])),
        });
    }

    // Consume BND.ADDR + BND.PORT cleanly so the stream starts exactly at byte 0 of TLS/IMAP.
    match head[3] {
        0x01 => {
            let mut rest = [0u8; 6];
            stream.read_exact(&mut rest).await
        }
        0x04 => {
            let mut rest = [0u8; 18];
            stream.read_exact(&mut rest).await
        }
        0x03 => {
            let mut len_buf = [0u8; 1];
            stream
                .read_exact(&mut len_buf)
                .await
                .map_err(|e| ProxyConnectError {
                    message: format!("Failed reading SOCKS5 bound domain length: {e}"),
                })?;
            let mut rest = vec![0u8; len_buf[0] as usize + 2];
            stream.read_exact(&mut rest).await
        }
        other => {
            return Err(ProxyConnectError {
                message: format!("Unknown SOCKS5 address type 0x{other:02x}"),
            });
        }
    }
    .map_err(|e| ProxyConnectError {
        message: format!("Failed reading SOCKS5 bound address: {e}"),
    })?;

    Ok(())
}

fn format_authority(host: &str, port: u16) -> String {
    if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    }
}

fn socks5_reply_reason(rep: u8) -> &'static str {
    match rep {
        0x01 => "general SOCKS server failure",
        0x02 => "connection not allowed by ruleset",
        0x03 => "network unreachable",
        0x04 => "host unreachable",
        0x05 => "connection refused",
        0x06 => "TTL expired",
        0x07 => "command not supported",
        0x08 => "address type not supported",
        _ => "unknown SOCKS5 failure",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::TcpListener;

    #[tokio::test]
    async fn http_connect_with_basic_auth_tunnels_payload() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut buf = vec![0u8; 1024];
            let n = sock.read(&mut buf).await.unwrap();
            let req = String::from_utf8_lossy(&buf[..n]);
            assert!(req.starts_with("CONNECT imap.gmail.com:993 HTTP/1.1\r\n"));
            assert!(req.contains("Proxy-Authorization: Basic YWxpY2U6c2VjcmV0\r\n"));
            sock.write_all(b"HTTP/1.1 200 Connection Established\r\n\r\nHELLO")
                .await
                .unwrap();
        });

        let proxy = MailProxyConfig {
            proxy_type: ProxyType::Http,
            host: addr.ip().to_string(),
            port: Some(addr.port()),
            username: "alice".to_string(),
        };
        let (mut stream, used_proxy) = connect_target_stream(
            "imap.gmail.com",
            993,
            &proxy,
            Some("secret"),
            Duration::from_secs(3),
        )
        .await
        .unwrap();
        assert!(used_proxy);

        let mut payload = [0u8; 5];
        stream.read_exact(&mut payload).await.unwrap();
        assert_eq!(&payload, b"HELLO");
        server.await.unwrap();
    }

    #[tokio::test]
    async fn http_connect_reports_407_auth_failure() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut buf = vec![0u8; 1024];
            let _ = sock.read(&mut buf).await.unwrap();
            sock.write_all(b"HTTP/1.1 407 Proxy Authentication Required\r\n\r\n")
                .await
                .unwrap();
        });

        let proxy = MailProxyConfig {
            proxy_type: ProxyType::Http,
            host: addr.ip().to_string(),
            port: Some(addr.port()),
            username: "bad".to_string(),
        };
        let err = connect_target_stream(
            "imap.gmail.com",
            993,
            &proxy,
            Some("wrong"),
            Duration::from_secs(3),
        )
        .await
        .unwrap_err();
        assert!(err.message.contains("407"));
    }

    #[tokio::test]
    async fn socks5_with_user_pass_forwards_domain_and_payload() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut greet = [0u8; 4];
            sock.read_exact(&mut greet).await.unwrap();
            assert_eq!(greet, [0x05, 0x02, 0x00, 0x02]);
            sock.write_all(&[0x05, 0x02]).await.unwrap();

            let mut auth_head = [0u8; 2];
            sock.read_exact(&mut auth_head).await.unwrap();
            assert_eq!(auth_head[0], 0x01);
            let mut user = vec![0u8; auth_head[1] as usize];
            sock.read_exact(&mut user).await.unwrap();
            let mut plen = [0u8; 1];
            sock.read_exact(&mut plen).await.unwrap();
            let mut pass = vec![0u8; plen[0] as usize];
            sock.read_exact(&mut pass).await.unwrap();
            assert_eq!(user, b"bob");
            assert_eq!(pass, b"pw123");
            sock.write_all(&[0x01, 0x00]).await.unwrap();

            let mut req_head = [0u8; 5];
            sock.read_exact(&mut req_head).await.unwrap();
            assert_eq!(req_head[0..4], [0x05, 0x01, 0x00, 0x03]);
            let dlen = req_head[4] as usize;
            let mut domain_and_port = vec![0u8; dlen + 2];
            sock.read_exact(&mut domain_and_port).await.unwrap();
            assert_eq!(&domain_and_port[..dlen], b"imap.gmail.com");
            assert_eq!(&domain_and_port[dlen..], &993u16.to_be_bytes());

            sock.write_all(&[0x05, 0x00, 0x00, 0x01, 127, 0, 0, 1, 0x1F, 0x90])
                .await
                .unwrap();
            sock.write_all(b"OK!").await.unwrap();
        });

        let proxy = MailProxyConfig {
            proxy_type: ProxyType::Socks5,
            host: addr.ip().to_string(),
            port: Some(addr.port()),
            username: "bob".to_string(),
        };
        let (mut stream, used_proxy) = connect_target_stream(
            "imap.gmail.com",
            993,
            &proxy,
            Some("pw123"),
            Duration::from_secs(3),
        )
        .await
        .unwrap();
        assert!(used_proxy);

        let mut payload = [0u8; 3];
        stream.read_exact(&mut payload).await.unwrap();
        assert_eq!(&payload, b"OK!");
        server.await.unwrap();
    }
}
