use std::sync::Arc;

use iroh::endpoint::Connection;
use iroh::protocol::{AcceptError, ProtocolHandler};
use protocol::KvmTransportPath;
use tokio::sync::{mpsc, RwLock};

use crate::device_identity::PairedDeviceStore;
use crate::node::AccessState;

/// Snapshot of the active QUIC transport path and measured RTT for a KVM connection.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct KvmLinkQuality {
    pub path: KvmTransportPath,
    pub rtt_ms: Option<f64>,
}

/// Formats the first 8 hex characters of an endpoint ID into a human-verifiable
/// short fingerprint (`ABCD · EF12`).
pub fn short_fingerprint_from_endpoint_id(endpoint_id: &str) -> String {
    let hex: String = endpoint_id
        .chars()
        .filter(|c| c.is_ascii_hexdigit())
        .take(8)
        .collect::<String>()
        .to_ascii_uppercase();
    if hex.len() >= 8 {
        format!("{} · {}", &hex[..4], &hex[4..8])
    } else if hex.is_empty() {
        "UNKNOWN".to_string()
    } else {
        hex
    }
}

/// Inspects an active Iroh QUIC connection to determine whether traffic is
/// currently flowing over a direct IP path or a relay, together with RTT (ms).
pub fn inspect_connection_link(conn: &Connection) -> KvmLinkQuality {
    let paths = conn.paths();
    let selected = paths.iter().find(|p| p.is_selected());
    let chosen = selected
        .or_else(|| paths.iter().find(|p| p.is_ip()))
        .or_else(|| paths.iter().find(|p| p.is_relay()));

    match chosen {
        Some(path) => {
            let transport = if path.is_ip() {
                KvmTransportPath::Direct
            } else if path.is_relay() {
                KvmTransportPath::Relay
            } else {
                KvmTransportPath::Offline
            };
            let rtt_ms = ((path.rtt().as_secs_f64() * 1000.0) * 10.0).round() / 10.0;
            KvmLinkQuality {
                path: transport,
                rtt_ms: rtt_ms.is_finite().then_some(rtt_ms),
            }
        }
        None => KvmLinkQuality {
            path: KvmTransportPath::Offline,
            rtt_ms: None,
        },
    }
}

/// An authenticated, paired peer that opened a `KVM_ALPN` connection to us.
#[derive(Debug)]
pub struct KvmIncomingConnection {
    pub peer_endpoint_id: String,
    pub peer_display_name: String,
    pub peer_os: String,
    pub fingerprint: String,
    pub connection: Connection,
}

#[derive(Clone)]
pub(crate) struct KvmProtocol {
    pub(crate) paired_store: Arc<PairedDeviceStore>,
    pub(crate) access: Arc<RwLock<AccessState>>,
    pub(crate) inbound_tx: Arc<RwLock<Option<mpsc::UnboundedSender<KvmIncomingConnection>>>>,
}

impl std::fmt::Debug for KvmProtocol {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("KvmProtocol").finish_non_exhaustive()
    }
}

impl ProtocolHandler for KvmProtocol {
    async fn accept(&self, connection: Connection) -> Result<(), AcceptError> {
        let remote = connection.remote_id();
        let allowed = self.access.read().await.allowed.contains(&remote);
        if !allowed {
            connection.close(403u32.into(), b"unauthorized kvm peer");
            return Ok(());
        }

        let endpoint_id = remote.to_string();
        let paired = self
            .paired_store
            .get(&endpoint_id)
            .ok()
            .flatten()
            .filter(|d| d.pairing_status.is_active());
        let Some(device) = paired else {
            connection.close(403u32.into(), b"unpaired kvm peer");
            return Ok(());
        };

        let sender = self.inbound_tx.read().await.clone();
        let Some(tx) = sender else {
            connection.close(451u32.into(), b"kvm disabled");
            return Ok(());
        };

        let incoming = KvmIncomingConnection {
            fingerprint: short_fingerprint_from_endpoint_id(&endpoint_id),
            peer_endpoint_id: endpoint_id,
            peer_display_name: device.display_name,
            peer_os: device.os,
            connection,
        };
        if let Err(err) = tx.send(incoming) {
            err.0.connection.close(451u32.into(), b"kvm unavailable");
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_short_fingerprint_consistently() {
        assert_eq!(
            short_fingerprint_from_endpoint_id("4f9a8c2100112233"),
            "4F9A · 8C21"
        );
        assert_eq!(short_fingerprint_from_endpoint_id("abc"), "ABC");
        assert_eq!(short_fingerprint_from_endpoint_id(""), "UNKNOWN");
    }
}
