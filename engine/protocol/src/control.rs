use serde::{Deserialize, Serialize};

pub const CONTROL_ALPN: &[u8] = b"altsendme/control/1";

pub const AUTH_LABEL: &[u8] = b"altsendme-device-auth-v1";

/// Maximum UTF-8 byte length for a single inline quick-chat text message.
pub const CHAT_MAX_TEXT_BYTES: usize = 64 * 1024;

/// Maximum UTF-8 byte length for an inline thumbnail data URL sent with a chat file invite.
pub const CHAT_INVITE_MAX_THUMBNAIL_BYTES: usize = 512 * 1024;

/// Maximum UTF-8 byte length for a display filename inside a chat invite attachment payload.
pub const CHAT_INVITE_MAX_NAME_BYTES: usize = 512;

/// Maximum UTF-8 byte length for a group chat display name.
pub const CHAT_GROUP_MAX_NAME_BYTES: usize = 128;

/// Maximum number of members permitted in a single group chat.
pub const CHAT_GROUP_MAX_MEMBERS: usize = 32;

/// Maximum raw byte size of a synchronized profile avatar (64 KiB).
pub const PROFILE_AVATAR_MAX_BYTES: usize = 64 * 1024;

/// Maximum UTF-8 base64 length for a profile avatar payload over `CONTROL_ALPN`.
pub const PROFILE_AVATAR_MAX_BASE64_BYTES: usize = 92 * 1024;

/// Maximum width or height (in pixels) for a normalized profile avatar.
pub const PROFILE_AVATAR_MAX_DIMENSION: u32 = 256;

fn clamp_utf8(s: &mut String, max_bytes: usize) {
    if s.len() > max_bytes {
        let mut end = max_bytes;
        while end > 0 && !s.is_char_boundary(end) {
            end -= 1;
        }
        s.truncate(end);
    }
}

fn sanitize_optional_text(value: Option<String>, max_bytes: usize) -> Option<String> {
    let mut trimmed = value?.trim().to_string();
    if trimmed.is_empty() {
        return None;
    }
    clamp_utf8(&mut trimmed, max_bytes);
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ChatAttachmentKind {
    Image,
    File,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatInviteAttachment {
    pub message_id: String,
    pub kind: ChatAttachmentKind,
    pub name: String,
    #[serde(default)]
    pub item_count: u32,
    #[serde(default)]
    pub total_bytes: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thumbnail_data_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group_name: Option<String>,
}

impl ChatInviteAttachment {
    /// Returns true when a thumbnail URL is an inline `data:image/` URI within
    /// the control-frame size budget (rejecting remote URLs or non-image data).
    pub fn is_safe_thumbnail_url(url: &str) -> bool {
        url.len() <= CHAT_INVITE_MAX_THUMBNAIL_BYTES
            && url
                .get(..11)
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case("data:image/"))
    }

    /// Clamps display name, optional group metadata, and strips unsafe/oversized
    /// thumbnail data URLs before sending over the wire or surfacing to the UI.
    pub fn sanitized(mut self) -> Self {
        clamp_utf8(&mut self.name, CHAT_INVITE_MAX_NAME_BYTES);
        if self
            .thumbnail_data_url
            .as_deref()
            .is_some_and(|s| !Self::is_safe_thumbnail_url(s))
        {
            self.thumbnail_data_url = None;
        }
        self.group_id = sanitize_optional_text(self.group_id, 128);
        self.group_name = sanitize_optional_text(self.group_name, CHAT_GROUP_MAX_NAME_BYTES);
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatGroupMemberWire {
    pub endpoint_id: String,
    #[serde(default)]
    pub display_name: String,
    #[serde(default)]
    pub device_type: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatGroupWire {
    pub id: String,
    pub name: String,
    pub created_by: String,
    pub created_at: u64,
    pub updated_at: u64,
    pub version: u64,
    #[serde(default)]
    pub members: Vec<ChatGroupMemberWire>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GroupSyncAction {
    Upsert,
    Leave,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum ControlMessage {
    PairingInfo {
        endpoint_id: String,
        display_name: String,
        device_type: String,
        /// OS family exchanged at pair time (`macos`, `linux`, …). Optional for
        /// backward compatibility with older peers.
        #[serde(default)]
        os: String,
        signature: String,
    },
    RememberVote {
        session_id: String,
        vote: RememberVote,
    },
    Invite {
        blob_ticket: String,
        file_count: u32,
        total_size: u64,
        sender_name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        chat_attachment: Option<ChatInviteAttachment>,
    },
    InviteResponse {
        session_id: String,
        response: InviteResponse,
    },
    Recognition {
        signature: String,
    },
    Forget {
        signature: String,
    },
    /// Asks an unpaired LAN peer to identify itself — mDNS carries only node
    /// ids and addresses, so this is the only source of a readable name.
    WhoAreYou,
    /// Reply to `WhoAreYou`. Unsigned and self-reported — the trust anchor is
    /// the connection's public-key binding, shown as `short_fingerprint`.
    Identity {
        endpoint_id: String,
        display_name: String,
        device_type: String,
        /// Optional for parity with `PairingInfo`.
        #[serde(default)]
        os: String,
    },
    /// Asks an unpaired LAN peer to become a paired contact (no file share).
    /// Accept replies with `InviteResponse` and both sides commit records, as a
    /// nearby file-invite accept does.
    PairRequest {
        sender_name: String,
        device_type: String,
        #[serde(default)]
        os: String,
    },
    /// Paired quick-chat plain text message delivered directly over `CONTROL_ALPN`.
    TextMessage {
        message_id: String,
        text: String,
        sent_at: u64,
        #[serde(default)]
        sender_name: String,
    },
    /// Receiver acknowledgement confirming `TextMessage` was persisted locally.
    TextAck {
        message_id: String,
        received_at: u64,
    },
    /// Synchronizes group chat metadata (create, rename, add members, or leave).
    GroupSync {
        action: GroupSyncAction,
        group: ChatGroupWire,
        #[serde(default)]
        sender_name: String,
    },
    /// Receiver acknowledgement confirming `GroupSync` was processed locally.
    GroupSyncAck {
        group_id: String,
        version: u64,
        received_at: u64,
    },
    /// Paired quick-chat group plain text message delivered over `CONTROL_ALPN`.
    GroupTextMessage {
        group_id: String,
        message_id: String,
        text: String,
        sent_at: u64,
        #[serde(default)]
        sender_name: String,
        #[serde(default)]
        group_name: String,
    },
    /// Receiver acknowledgement confirming `GroupTextMessage` was persisted locally.
    GroupTextAck {
        group_id: String,
        message_id: String,
        received_at: u64,
    },
    /// Paired device profile metadata digest (display name + optional avatar hash).
    ProfileDigest {
        display_name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        avatar_hash: Option<String>,
        #[serde(default)]
        profile_updated_at: u64,
    },
    /// Requests the peer's current avatar image bytes when `avatar_hash` differs from cache.
    ProfileAvatarRequest {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_hash: Option<String>,
    },
    /// Response to `ProfileAvatarRequest` carrying normalized raster image bytes (base64).
    ProfileAvatarData {
        avatar_hash: String,
        mime_type: String,
        bytes_base64: String,
    },
}

impl ControlMessage {
    /// Stable label for diagnostics, matching the serde tag. The variant name
    /// and nothing else — payloads carry names, tickets and signatures.
    pub fn kind(&self) -> &'static str {
        match self {
            Self::PairingInfo { .. } => "pairing-info",
            Self::RememberVote { .. } => "remember-vote",
            Self::Invite { .. } => "invite",
            Self::InviteResponse { .. } => "invite-response",
            Self::Recognition { .. } => "recognition",
            Self::Forget { .. } => "forget",
            Self::WhoAreYou => "who-are-you",
            Self::Identity { .. } => "identity",
            Self::PairRequest { .. } => "pair-request",
            Self::TextMessage { .. } => "text-message",
            Self::TextAck { .. } => "text-ack",
            Self::GroupSync { .. } => "group-sync",
            Self::GroupSyncAck { .. } => "group-sync-ack",
            Self::GroupTextMessage { .. } => "group-text-message",
            Self::GroupTextAck { .. } => "group-text-ack",
            Self::ProfileDigest { .. } => "profile-digest",
            Self::ProfileAvatarRequest { .. } => "profile-avatar-request",
            Self::ProfileAvatarData { .. } => "profile-avatar-data",
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum RememberVote {
    Remember,
    No,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum InviteResponse {
    Accepted,
    Declined,
}

/// Pairing join payload encoded in QR / paste code.
///
/// Encoded as a bare 64-char endpoint id when no relay hint is needed; JSON
/// with `relay_url` when the host uses a custom relay.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PairingTicket {
    #[serde(default = "default_v", skip_serializing_if = "is_v1")]
    pub v: u32,
    pub kind: String,
    pub endpoint_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay_url: Option<String>,
}

const fn default_v() -> u32 {
    1
}

const fn is_v1(v: &u32) -> bool {
    *v == 1
}

fn is_endpoint_id_hex(s: &str) -> bool {
    s.len() == 64 && s.chars().all(|c| c.is_ascii_hexdigit())
}

/// Relay URL to embed in a pairing ticket. Public/default relays are omitted
/// because joiners discover them via Pkarr/DNS.
pub fn pairing_ticket_relay_hint(relay_url: Option<String>) -> Option<String> {
    relay_url.filter(|url| !crate::relay::is_public_relay_url(url))
}

impl PairingTicket {
    pub const KIND: &'static str = "pair";

    pub fn encode(&self) -> anyhow::Result<String> {
        let relay_hint = pairing_ticket_relay_hint(self.relay_url.clone());
        if relay_hint.is_none() {
            anyhow::ensure!(
                is_endpoint_id_hex(&self.endpoint_id),
                "invalid endpoint id"
            );
            return Ok(self.endpoint_id.clone());
        }
        let ticket = Self {
            v: self.v,
            kind: self.kind.clone(),
            endpoint_id: self.endpoint_id.clone(),
            relay_url: relay_hint,
        };
        Ok(serde_json::to_string(&ticket)?)
    }

    pub fn decode(s: &str) -> anyhow::Result<Self> {
        let trimmed = s.trim();
        if let Ok(ticket) = serde_json::from_str::<Self>(trimmed) {
            anyhow::ensure!(ticket.kind == Self::KIND, "not a pairing ticket");
            // Parse with iroh so validation matches what join accepts.
            anyhow::ensure!(
                ticket.endpoint_id.parse::<iroh::EndpointId>().is_ok(),
                "invalid endpoint id in pairing ticket"
            );
            return Ok(ticket);
        }
        // Allow bare endpoint id hex for manual entry.
        if is_endpoint_id_hex(trimmed) {
            anyhow::ensure!(
                trimmed.parse::<iroh::EndpointId>().is_ok(),
                "invalid endpoint id in pairing ticket"
            );
            return Ok(Self {
                v: 1,
                kind: Self::KIND.to_string(),
                endpoint_id: trimmed.to_string(),
                relay_url: None,
            });
        }
        anyhow::bail!("invalid pairing ticket")
    }
}

pub async fn write_message(
    send: &mut (impl tokio::io::AsyncWrite + Unpin),
    message: &ControlMessage,
) -> anyhow::Result<()> {
    use tokio::io::AsyncWriteExt;
    let body = serde_json::to_vec(message)?;
    const MAX: usize = 1024 * 1024;
    anyhow::ensure!(body.len() <= MAX, "control message too large");
    tracing::debug!(
        target: "dashbeam::_events::control::msg_out",
        kind = message.kind(),
        bytes = body.len(),
    );
    let len = (body.len() as u32).to_be_bytes();
    send.write_all(&len).await?;
    send.write_all(&body).await?;
    send.flush().await?;
    Ok(())
}

pub async fn read_message(
    recv: &mut (impl tokio::io::AsyncRead + Unpin),
) -> anyhow::Result<ControlMessage> {
    use tokio::io::AsyncReadExt;
    let mut len_buf = [0u8; 4];
    recv.read_exact(&mut len_buf).await?;
    let len = u32::from_be_bytes(len_buf) as usize;
    anyhow::ensure!(len > 0 && len <= 1024 * 1024, "invalid control message length");
    let mut body = vec![0u8; len];
    recv.read_exact(&mut body).await?;
    let message: ControlMessage = serde_json::from_slice(&body)?;
    tracing::debug!(
        target: "dashbeam::_events::control::msg_in",
        kind = message.kind(),
        bytes = len,
    );
    Ok(message)
}

#[cfg(test)]
mod nearby_message_tests {
    use super::{read_message, write_message, ControlMessage};

    #[tokio::test]
    async fn who_are_you_round_trips() {
        let (mut client, mut server) = tokio::io::duplex(1024);
        write_message(&mut client, &ControlMessage::WhoAreYou)
            .await
            .unwrap();
        let got = read_message(&mut server).await.unwrap();
        assert!(matches!(got, ControlMessage::WhoAreYou));
    }

    #[tokio::test]
    async fn identity_round_trips_with_all_fields() {
        let (mut client, mut server) = tokio::io::duplex(4096);
        let sent = ControlMessage::Identity {
            endpoint_id: "aa".repeat(32),
            display_name: "Tony's MacBook".to_string(),
            device_type: "laptop".to_string(),
            os: "macos".to_string(),
        };
        write_message(&mut client, &sent).await.unwrap();
        match read_message(&mut server).await.unwrap() {
            ControlMessage::Identity {
                endpoint_id,
                display_name,
                device_type,
                os,
            } => {
                assert_eq!(endpoint_id, "aa".repeat(32));
                assert_eq!(display_name, "Tony's MacBook");
                assert_eq!(device_type, "laptop");
                assert_eq!(os, "macos");
            }
            other => panic!("expected Identity, got {other:?}"),
        }
    }

    #[test]
    fn tags_are_kebab_case() {
        let who = serde_json::to_value(ControlMessage::WhoAreYou).unwrap();
        assert_eq!(who["type"], "who-are-you");

        let identity = serde_json::to_value(ControlMessage::Identity {
            endpoint_id: "bb".repeat(32),
            display_name: "n".to_string(),
            device_type: "desktop".to_string(),
            os: "linux".to_string(),
        })
        .unwrap();
        assert_eq!(identity["type"], "identity");
    }

    /// `kind()` feeds the diagnostic logs, so it must not drift from the wire
    /// tag — a renamed variant would otherwise silently relabel every log line.
    #[test]
    fn kind_matches_the_serde_tag() {
        let samples = [
            ControlMessage::PairingInfo {
                endpoint_id: String::new(),
                display_name: String::new(),
                device_type: String::new(),
                os: String::new(),
                signature: String::new(),
            },
            ControlMessage::RememberVote {
                session_id: String::new(),
                vote: super::RememberVote::Remember,
            },
            ControlMessage::Invite {
                blob_ticket: String::new(),
                file_count: 0,
                total_size: 0,
                sender_name: String::new(),
                chat_attachment: None,
            },
            ControlMessage::InviteResponse {
                session_id: String::new(),
                response: super::InviteResponse::Accepted,
            },
            ControlMessage::Recognition {
                signature: String::new(),
            },
            ControlMessage::Forget {
                signature: String::new(),
            },
            ControlMessage::WhoAreYou,
            ControlMessage::Identity {
                endpoint_id: String::new(),
                display_name: String::new(),
                device_type: String::new(),
                os: String::new(),
            },
            ControlMessage::PairRequest {
                sender_name: String::new(),
                device_type: String::new(),
                os: String::new(),
            },
            ControlMessage::TextMessage {
                message_id: String::new(),
                text: String::new(),
                sent_at: 0,
                sender_name: String::new(),
            },
            ControlMessage::TextAck {
                message_id: String::new(),
                received_at: 0,
            },
            ControlMessage::GroupSync {
                action: super::GroupSyncAction::Upsert,
                group: super::ChatGroupWire {
                    id: String::new(),
                    name: String::new(),
                    created_by: String::new(),
                    created_at: 0,
                    updated_at: 0,
                    version: 1,
                    members: Vec::new(),
                },
                sender_name: String::new(),
            },
            ControlMessage::GroupSyncAck {
                group_id: String::new(),
                version: 1,
                received_at: 0,
            },
            ControlMessage::GroupTextMessage {
                group_id: String::new(),
                message_id: String::new(),
                text: String::new(),
                sent_at: 0,
                sender_name: String::new(),
                group_name: String::new(),
            },
            ControlMessage::GroupTextAck {
                group_id: String::new(),
                message_id: String::new(),
                received_at: 0,
            },
        ];

        for message in samples {
            let kind = message.kind();
            let tag = serde_json::to_value(&message).unwrap()["type"]
                .as_str()
                .unwrap()
                .to_string();
            assert_eq!(kind, tag, "kind() drifted from the serde tag");
        }
    }

    #[test]
    fn identity_os_defaults_when_absent() {
        let json = serde_json::json!({
            "type": "identity",
            "endpoint_id": "cc".repeat(32),
            "display_name": "n",
            "device_type": "phone",
        });
        match serde_json::from_value::<ControlMessage>(json).unwrap() {
            ControlMessage::Identity { os, .. } => assert_eq!(os, ""),
            other => panic!("expected Identity, got {other:?}"),
        }
    }

    #[test]
    fn invite_chat_attachment_is_backward_compatible() {
        let legacy = serde_json::json!({
            "type": "invite",
            "blob_ticket": "ticket-1",
            "file_count": 1,
            "total_size": 1024,
            "sender_name": "Mac",
        });
        match serde_json::from_value::<ControlMessage>(legacy).unwrap() {
            ControlMessage::Invite { chat_attachment, .. } => assert!(chat_attachment.is_none()),
            other => panic!("expected Invite, got {other:?}"),
        }

        let plain = ControlMessage::Invite {
            blob_ticket: "ticket-1".to_string(),
            file_count: 1,
            total_size: 1024,
            sender_name: "Mac".to_string(),
            chat_attachment: None,
        };
        let plain_json = serde_json::to_value(&plain).unwrap();
        assert!(plain_json.get("chat_attachment").is_none());

        let with_chat = ControlMessage::Invite {
            blob_ticket: "ticket-2".to_string(),
            file_count: 1,
            total_size: 2048,
            sender_name: "Mac".to_string(),
            chat_attachment: Some(super::ChatInviteAttachment {
                message_id: "msg-1".to_string(),
                kind: super::ChatAttachmentKind::Image,
                name: "clip.png".to_string(),
                item_count: 1,
                total_bytes: 2048,
                thumbnail_data_url: Some("data:image/jpeg;base64,abc".to_string()),
                group_id: Some("grp-1".to_string()),
                group_name: Some("Design Team".to_string()),
            }),
        };
        let encoded = serde_json::to_value(&with_chat).unwrap();
        match serde_json::from_value::<ControlMessage>(encoded).unwrap() {
            ControlMessage::Invite {
                chat_attachment: Some(att),
                ..
            } => {
                assert_eq!(att.message_id, "msg-1");
                assert_eq!(att.kind, super::ChatAttachmentKind::Image);
                assert_eq!(att.name, "clip.png");
                assert_eq!(att.group_id.as_deref(), Some("grp-1"));
                assert_eq!(att.group_name.as_deref(), Some("Design Team"));
            }
            other => panic!("expected Invite with attachment, got {other:?}"),
        }

        let unsafe_thumb = super::ChatInviteAttachment {
            message_id: "msg-2".to_string(),
            kind: super::ChatAttachmentKind::Image,
            name: "图".repeat(300),
            item_count: 1,
            total_bytes: 100,
            thumbnail_data_url: Some("https://evil.example/track.png".to_string()),
            group_id: Some("   ".to_string()),
            group_name: Some("群".repeat(100)),
        }
        .sanitized();
        assert!(unsafe_thumb.name.len() <= super::CHAT_INVITE_MAX_NAME_BYTES);
        assert!(unsafe_thumb.thumbnail_data_url.is_none());
        assert!(unsafe_thumb.group_id.is_none());
        assert!(
            unsafe_thumb
                .group_name
                .as_deref()
                .is_some_and(|name| name.len() <= super::CHAT_GROUP_MAX_NAME_BYTES)
        );

        let valid_thumb = super::ChatInviteAttachment {
            message_id: "msg-3".to_string(),
            kind: super::ChatAttachmentKind::Image,
            name: "ok.png".to_string(),
            item_count: 1,
            total_bytes: 100,
            thumbnail_data_url: Some("DATA:IMAGE/PNG;base64,AA==".to_string()),
            group_id: None,
            group_name: None,
        }
        .sanitized();
        assert!(valid_thumb.thumbnail_data_url.is_some());
    }

    #[tokio::test]
    async fn text_message_and_ack_round_trip() {
        let (mut client, mut server) = tokio::io::duplex(4096);
        let msg = ControlMessage::TextMessage {
            message_id: "msg-1".to_string(),
            text: "hello 世界\nline2".to_string(),
            sent_at: 1_700_000_000_000,
            sender_name: "MacBook".to_string(),
        };
        write_message(&mut client, &msg).await.unwrap();
        match read_message(&mut server).await.unwrap() {
            ControlMessage::TextMessage {
                message_id,
                text,
                sent_at,
                sender_name,
            } => {
                assert_eq!(message_id, "msg-1");
                assert_eq!(text, "hello 世界\nline2");
                assert_eq!(sent_at, 1_700_000_000_000);
                assert_eq!(sender_name, "MacBook");
            }
            other => panic!("expected TextMessage, got {other:?}"),
        }

        let ack = ControlMessage::TextAck {
            message_id: "msg-1".to_string(),
            received_at: 1_700_000_000_123,
        };
        write_message(&mut server, &ack).await.unwrap();
        match read_message(&mut client).await.unwrap() {
            ControlMessage::TextAck {
                message_id,
                received_at,
            } => {
                assert_eq!(message_id, "msg-1");
                assert_eq!(received_at, 1_700_000_000_123);
            }
            other => panic!("expected TextAck, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn group_sync_and_text_round_trip() {
        let (mut client, mut server) = tokio::io::duplex(8192);
        let sync = ControlMessage::GroupSync {
            action: super::GroupSyncAction::Upsert,
            group: super::ChatGroupWire {
                id: "grp-1".to_string(),
                name: "Dev Mesh".to_string(),
                created_by: "aa".repeat(32),
                created_at: 1_700_000_000_000,
                updated_at: 1_700_000_000_100,
                version: 2,
                members: vec![
                    super::ChatGroupMemberWire {
                        endpoint_id: "aa".repeat(32),
                        display_name: "Mac".to_string(),
                        device_type: "laptop".to_string(),
                    },
                    super::ChatGroupMemberWire {
                        endpoint_id: "bb".repeat(32),
                        display_name: "Phone".to_string(),
                        device_type: "phone".to_string(),
                    },
                ],
            },
            sender_name: "Mac".to_string(),
        };
        write_message(&mut client, &sync).await.unwrap();
        match read_message(&mut server).await.unwrap() {
            ControlMessage::GroupSync {
                action,
                group,
                sender_name,
            } => {
                assert_eq!(action, super::GroupSyncAction::Upsert);
                assert_eq!(group.id, "grp-1");
                assert_eq!(group.version, 2);
                assert_eq!(group.members.len(), 2);
                assert_eq!(sender_name, "Mac");
            }
            other => panic!("expected GroupSync, got {other:?}"),
        }

        let sync_ack = ControlMessage::GroupSyncAck {
            group_id: "grp-1".to_string(),
            version: 2,
            received_at: 1_700_000_000_200,
        };
        write_message(&mut server, &sync_ack).await.unwrap();
        match read_message(&mut client).await.unwrap() {
            ControlMessage::GroupSyncAck {
                group_id,
                version,
                received_at,
            } => {
                assert_eq!(group_id, "grp-1");
                assert_eq!(version, 2);
                assert_eq!(received_at, 1_700_000_000_200);
            }
            other => panic!("expected GroupSyncAck, got {other:?}"),
        }

        let gmsg = ControlMessage::GroupTextMessage {
            group_id: "grp-1".to_string(),
            message_id: "gmsg-1".to_string(),
            text: "hi team".to_string(),
            sent_at: 1_700_000_000_300,
            sender_name: "Mac".to_string(),
            group_name: "Dev Mesh".to_string(),
        };
        write_message(&mut client, &gmsg).await.unwrap();
        match read_message(&mut server).await.unwrap() {
            ControlMessage::GroupTextMessage {
                group_id,
                message_id,
                text,
                sent_at,
                sender_name,
                group_name,
            } => {
                assert_eq!(group_id, "grp-1");
                assert_eq!(message_id, "gmsg-1");
                assert_eq!(text, "hi team");
                assert_eq!(sent_at, 1_700_000_000_300);
                assert_eq!(sender_name, "Mac");
                assert_eq!(group_name, "Dev Mesh");
            }
            other => panic!("expected GroupTextMessage, got {other:?}"),
        }

        let gack = ControlMessage::GroupTextAck {
            group_id: "grp-1".to_string(),
            message_id: "gmsg-1".to_string(),
            received_at: 1_700_000_000_400,
        };
        write_message(&mut server, &gack).await.unwrap();
        match read_message(&mut client).await.unwrap() {
            ControlMessage::GroupTextAck {
                group_id,
                message_id,
                received_at,
            } => {
                assert_eq!(group_id, "grp-1");
                assert_eq!(message_id, "gmsg-1");
                assert_eq!(received_at, 1_700_000_000_400);
            }
            other => panic!("expected GroupTextAck, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn profile_sync_messages_round_trip() {
        let (mut client, mut server) = tokio::io::duplex(8192);
        let hash = "a".repeat(64);

        let digest = ControlMessage::ProfileDigest {
            display_name: "Alex's Mac".to_string(),
            avatar_hash: Some(hash.clone()),
            profile_updated_at: 1_700_000_001_000,
        };
        write_message(&mut client, &digest).await.unwrap();
        match read_message(&mut server).await.unwrap() {
            ControlMessage::ProfileDigest {
                display_name,
                avatar_hash,
                profile_updated_at,
            } => {
                assert_eq!(display_name, "Alex's Mac");
                assert_eq!(avatar_hash.as_deref(), Some(hash.as_str()));
                assert_eq!(profile_updated_at, 1_700_000_001_000);
            }
            other => panic!("expected ProfileDigest, got {other:?}"),
        }

        let req = ControlMessage::ProfileAvatarRequest {
            expected_hash: Some(hash.clone()),
        };
        write_message(&mut server, &req).await.unwrap();
        match read_message(&mut client).await.unwrap() {
            ControlMessage::ProfileAvatarRequest { expected_hash } => {
                assert_eq!(expected_hash.as_deref(), Some(hash.as_str()));
            }
            other => panic!("expected ProfileAvatarRequest, got {other:?}"),
        }

        let data = ControlMessage::ProfileAvatarData {
            avatar_hash: hash.clone(),
            mime_type: "image/webp".to_string(),
            bytes_base64: "UklGRg==".to_string(),
        };
        write_message(&mut client, &data).await.unwrap();
        match read_message(&mut server).await.unwrap() {
            ControlMessage::ProfileAvatarData {
                avatar_hash,
                mime_type,
                bytes_base64,
            } => {
                assert_eq!(avatar_hash, hash);
                assert_eq!(mime_type, "image/webp");
                assert_eq!(bytes_base64, "UklGRg==");
            }
            other => panic!("expected ProfileAvatarData, got {other:?}"),
        }
    }
}
