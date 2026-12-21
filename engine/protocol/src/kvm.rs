use serde::{Deserialize, Serialize};

/// Dedicated ALPN for DashBeam Cross-Screen KVM sessions over Iroh QUIC.
/// Isolated from `CONTROL_ALPN` and `iroh-blobs` so file transfers cannot starve
/// latency-sensitive input frames.
pub const KVM_ALPN: &[u8] = b"/dashbeam/kvm/1";

/// Current wire protocol version.
pub const KVM_PROTOCOL_VERSION: u16 = 1;

/// Maximum UTF-8 byte length for a single plain-text clipboard sync payload (256 KiB).
pub const KVM_MAX_CLIPBOARD_BYTES: usize = 256 * 1024;

/// Maximum raw PNG byte length for a single image clipboard sync payload (4 MiB).
pub const KVM_MAX_IMAGE_CLIPBOARD_BYTES: usize = 4 * 1024 * 1024;

/// Maximum encoded frame size for non-clipboard control/input messages (16 KiB).
pub const KVM_MAX_CONTROL_FRAME_BYTES: usize = 16 * 1024;

/// Hard upper bound for any single KVM wire frame (4 MiB base64 PNG clipboard + JSON envelope).
pub const KVM_MAX_FRAME_BYTES: usize = 6 * 1024 * 1024;

/// Standard 8-byte PNG file signature.
const PNG_MAGIC: &[u8; 8] = b"\x89PNG\r\n\x1a\n";

/// Maximum number of input events permitted in a single `InputBatch` frame.
pub const KVM_MAX_INPUT_BATCH_LEN: usize = 128;

/// Maximum UTF-8 byte length for display/reason strings inside KVM handshake frames.
pub const KVM_MAX_TEXT_FIELD_BYTES: usize = 256;

/// Maximum UTF-8 byte length for a single `TextInput` IME event.
pub const KVM_MAX_TEXT_INPUT_BYTES: usize = 1024;

/// Heartbeat interval emitted while a KVM session is active.
pub const KVM_KEEPALIVE_INTERVAL_MS: u64 = 450;

/// Watchdog timeout after which the controlled peer automatically releases all
/// held keys/buttons and exits active remote control.
pub const KVM_WATCHDOG_TIMEOUT_MS: u64 = 1_500;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum KvmOs {
    Macos,
    Windows,
    Android,
}

impl KvmOs {
    pub fn from_os_str(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "macos" | "darwin" | "osx" => Some(Self::Macos),
            "windows" | "win32" | "win" => Some(Self::Windows),
            "android" => Some(Self::Android),
            _ => None,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Macos => "macos",
            Self::Windows => "windows",
            Self::Android => "android",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum KvmEdge {
    Left,
    Right,
    Top,
    Bottom,
}

impl KvmEdge {
    pub const fn opposite(self) -> Self {
        match self {
            Self::Left => Self::Right,
            Self::Right => Self::Left,
            Self::Top => Self::Bottom,
            Self::Bottom => Self::Top,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum KvmTransportPath {
    Direct,
    Relay,
    Offline,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KvmScreenMetrics {
    pub width_px: u32,
    pub height_px: u32,
    pub scale_factor: f64,
}

impl Default for KvmScreenMetrics {
    fn default() -> Self {
        Self {
            width_px: 1920,
            height_px: 1080,
            scale_factor: 1.0,
        }
    }
}

impl KvmScreenMetrics {
    /// Sanitizes screen dimensions and scale factor against hostile/corrupt values.
    /// Allows up to 32,768 px to span multi-monitor extended desktops (e.g. dual/triple Retina).
    pub fn sanitized(self) -> Self {
        let width_px = self.width_px.clamp(320, 32_768);
        let height_px = self.height_px.clamp(240, 32_768);
        let scale_factor = if self.scale_factor.is_finite() {
            self.scale_factor.clamp(0.5, 4.0)
        } else {
            1.0
        };
        Self {
            width_px,
            height_px,
            scale_factor,
        }
    }

    pub fn logical_width(self) -> f64 {
        let s = self.sanitized();
        (s.width_px as f64) / s.scale_factor
    }

    pub fn logical_height(self) -> f64 {
        let s = self.sanitized();
        (s.height_px as f64) / s.scale_factor
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum KvmMouseButton {
    Left,
    Right,
    Middle,
    Back,
    Forward,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KvmClipboardPayload {
    /// Lowercase hex SHA-256 of `text` UTF-8 bytes (or decoded PNG bytes when
    /// `image_png_base64` is `Some`) for loop-free deduplication.
    pub sha256: String,
    #[serde(default)]
    pub text: String,
    /// Optional base64-encoded PNG image payload for cross-screen image sync.
    /// Omitted on plain-text syncs to keep wire frames backwards-compatible.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_png_base64: Option<String>,
}

impl KvmClipboardPayload {
    /// Constructs a validated plain-text clipboard payload enforcing the 256 KiB cap.
    pub fn from_text(text: String) -> anyhow::Result<Self> {
        anyhow::ensure!(
            text.len() <= KVM_MAX_CLIPBOARD_BYTES,
            "clipboard text exceeds {} bytes limit",
            KVM_MAX_CLIPBOARD_BYTES
        );
        let sha256 = sha256_hex(text.as_bytes());
        Ok(Self {
            sha256,
            text,
            image_png_base64: None,
        })
    }

    /// Constructs a validated PNG image clipboard payload enforcing the 4 MiB raw cap.
    pub fn from_png_bytes(png_bytes: &[u8]) -> anyhow::Result<Self> {
        anyhow::ensure!(
            !png_bytes.is_empty() && png_bytes.len() <= KVM_MAX_IMAGE_CLIPBOARD_BYTES,
            "clipboard image empty or exceeds {} bytes limit",
            KVM_MAX_IMAGE_CLIPBOARD_BYTES
        );
        anyhow::ensure!(
            png_bytes.starts_with(PNG_MAGIC),
            "clipboard image payload is not valid PNG"
        );
        let sha256 = sha256_hex(png_bytes);
        let encoded = data_encoding::BASE64.encode(png_bytes);
        Ok(Self {
            sha256,
            text: String::new(),
            image_png_base64: Some(encoded),
        })
    }

    pub fn is_image(&self) -> bool {
        self.image_png_base64.is_some()
    }

    /// Decodes and validates the embedded PNG image bytes if present.
    pub fn decode_png_bytes(&self) -> anyhow::Result<Option<Vec<u8>>> {
        let Some(b64) = self.image_png_base64.as_deref() else {
            return Ok(None);
        };
        let max_b64_len = (KVM_MAX_IMAGE_CLIPBOARD_BYTES / 3 + 2) * 4;
        anyhow::ensure!(
            !b64.is_empty() && b64.len() <= max_b64_len,
            "clipboard base64 image exceeds encoded limit"
        );
        let bytes = data_encoding::BASE64
            .decode(b64.as_bytes())
            .map_err(|e| anyhow::anyhow!("invalid base64 image payload: {e}"))?;
        anyhow::ensure!(
            !bytes.is_empty() && bytes.len() <= KVM_MAX_IMAGE_CLIPBOARD_BYTES,
            "clipboard image exceeds {} bytes limit",
            KVM_MAX_IMAGE_CLIPBOARD_BYTES
        );
        anyhow::ensure!(
            bytes.starts_with(PNG_MAGIC),
            "clipboard image payload is not valid PNG"
        );
        Ok(Some(bytes))
    }

    /// Validates byte cap and SHA-256 digest integrity.
    pub fn validate(&self) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.text.len() <= KVM_MAX_CLIPBOARD_BYTES,
            "clipboard payload exceeds {} bytes limit",
            KVM_MAX_CLIPBOARD_BYTES
        );
        if let Some(png_bytes) = self.decode_png_bytes()? {
            let expected = sha256_hex(&png_bytes);
            anyhow::ensure!(
                self.sha256.eq_ignore_ascii_case(&expected),
                "clipboard image payload sha256 mismatch"
            );
            return Ok(());
        }
        let expected = sha256_hex(self.text.as_bytes());
        anyhow::ensure!(
            self.sha256.eq_ignore_ascii_case(&expected),
            "clipboard payload sha256 mismatch"
        );
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum KvmInputEvent {
    /// Relative mouse movement in logical points.
    PointerDelta { dx: f64, dy: f64 },
    /// Normalized absolute screen position in `[0.0, 1.0]`.
    PointerMoveAbs { norm_x: f64, norm_y: f64 },
    /// Mouse button press/release.
    MouseButton {
        button: KvmMouseButton,
        pressed: bool,
    },
    /// Scroll wheel / trackpad scroll delta.
    /// `precise = true` carries pixel/point-like smooth scroll deltas (e.g. macOS trackpad).
    /// `precise = false` carries discrete wheel notch units.
    Wheel {
        dx: f64,
        dy: f64,
        #[serde(default)]
        precise: bool,
    },
    /// Canonical USB HID Usage Page 0x07 (Keyboard/Keypad) key event.
    Key {
        hid_usage: u16,
        pressed: bool,
        #[serde(default)]
        repeat: bool,
    },
    /// UTF-8 text input committed directly by an IME (e.g. Android Chinese keyboard).
    TextInput {
        text: String,
    },
    /// Safety flush releasing all held keys and buttons on the controlled screen.
    ReleaseAll,
}

impl KvmInputEvent {
    pub fn validate(&self) -> anyhow::Result<()> {
        match self {
            Self::PointerDelta { dx, dy } => {
                anyhow::ensure!(
                    dx.is_finite() && dy.is_finite() && dx.abs() <= 16_384.0 && dy.abs() <= 16_384.0,
                    "invalid pointer delta"
                );
            }
            Self::PointerMoveAbs { norm_x, norm_y } => {
                anyhow::ensure!(
                    norm_x.is_finite()
                        && norm_y.is_finite()
                        && (0.0..=1.0).contains(norm_x)
                        && (0.0..=1.0).contains(norm_y),
                    "normalized pointer coordinates out of bounds"
                );
            }
            Self::Wheel { dx, dy, .. } => {
                anyhow::ensure!(
                    dx.is_finite() && dy.is_finite() && dx.abs() <= 16_384.0 && dy.abs() <= 16_384.0,
                    "invalid wheel delta"
                );
            }
            Self::Key { hid_usage, .. } => {
                anyhow::ensure!(*hid_usage != 0 && *hid_usage <= 0x00FF, "invalid HID usage");
            }
            Self::TextInput { text } => {
                anyhow::ensure!(
                    !text.is_empty() && text.len() <= KVM_MAX_TEXT_INPUT_BYTES,
                    "text input empty or exceeds {} bytes limit",
                    KVM_MAX_TEXT_INPUT_BYTES
                );
            }
            Self::MouseButton { .. } | Self::ReleaseAll => {}
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum KvmControlMessage {
    Hello {
        version: u16,
        device_name: String,
        os: KvmOs,
        screen: KvmScreenMetrics,
        #[serde(default)]
        allow_relay: bool,
    },
    HelloAck {
        version: u16,
        accepted: bool,
        device_name: String,
        os: KvmOs,
        screen: KvmScreenMetrics,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
    },
    EnterScreen {
        /// Edge of the controlled screen where the cursor enters.
        entry_edge: KvmEdge,
        entry_norm_x: f64,
        entry_norm_y: f64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clipboard: Option<KvmClipboardPayload>,
    },
    LeaveScreen {
        park_cursor: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clipboard: Option<KvmClipboardPayload>,
    },
    ClipboardSync {
        clipboard: KvmClipboardPayload,
    },
    /// Requests the peer's current plain-text clipboard (`ClipboardSync` reply).
    RequestClipboard,
    ScreenMetricsUpdate {
        screen: KvmScreenMetrics,
    },
    InputBatch {
        seq: u64,
        events: Vec<KvmInputEvent>,
    },
    Ping {
        seq: u64,
        sent_at_ms: u64,
    },
    Pong {
        seq: u64,
        echo_sent_at_ms: u64,
    },
    ReleaseAllKeys,
    Disconnect {
        reason: String,
    },
}

impl KvmControlMessage {
    pub const fn kind(&self) -> &'static str {
        match self {
            Self::Hello { .. } => "hello",
            Self::HelloAck { .. } => "hello-ack",
            Self::EnterScreen { .. } => "enter-screen",
            Self::LeaveScreen { .. } => "leave-screen",
            Self::ClipboardSync { .. } => "clipboard-sync",
            Self::RequestClipboard => "request-clipboard",
            Self::ScreenMetricsUpdate { .. } => "screen-metrics-update",
            Self::InputBatch { .. } => "input-batch",
            Self::Ping { .. } => "ping",
            Self::Pong { .. } => "pong",
            Self::ReleaseAllKeys => "release-all-keys",
            Self::Disconnect { .. } => "disconnect",
        }
    }

    pub const fn may_carry_clipboard(&self) -> bool {
        matches!(
            self,
            Self::EnterScreen { .. } | Self::LeaveScreen { .. } | Self::ClipboardSync { .. }
        )
    }

    pub fn validate(&self) -> anyhow::Result<()> {
        match self {
            Self::Hello {
                version,
                device_name,
                ..
            } => {
                anyhow::ensure!(*version == KVM_PROTOCOL_VERSION, "unsupported KVM version");
                anyhow::ensure!(
                    device_name.len() <= KVM_MAX_TEXT_FIELD_BYTES,
                    "device_name too long"
                );
            }
            Self::HelloAck {
                version,
                device_name,
                reason,
                ..
            } => {
                anyhow::ensure!(*version == KVM_PROTOCOL_VERSION, "unsupported KVM version");
                anyhow::ensure!(
                    device_name.len() <= KVM_MAX_TEXT_FIELD_BYTES,
                    "device_name too long"
                );
                if let Some(r) = reason {
                    anyhow::ensure!(r.len() <= KVM_MAX_TEXT_FIELD_BYTES, "reason too long");
                }
            }
            Self::EnterScreen {
                entry_norm_x,
                entry_norm_y,
                clipboard,
                ..
            } => {
                anyhow::ensure!(
                    entry_norm_x.is_finite()
                        && entry_norm_y.is_finite()
                        && (0.0..=1.0).contains(entry_norm_x)
                        && (0.0..=1.0).contains(entry_norm_y),
                    "entry coordinates out of bounds"
                );
                if let Some(clip) = clipboard {
                    clip.validate()?;
                }
            }
            Self::LeaveScreen { clipboard, .. } => {
                if let Some(clip) = clipboard {
                    clip.validate()?;
                }
            }
            Self::ClipboardSync { clipboard } => {
                clipboard.validate()?;
            }
            Self::InputBatch { events, .. } => {
                anyhow::ensure!(
                    events.len() <= KVM_MAX_INPUT_BATCH_LEN,
                    "input batch exceeds max length"
                );
                for event in events {
                    event.validate()?;
                }
            }
            Self::Disconnect { reason } => {
                anyhow::ensure!(reason.len() <= KVM_MAX_TEXT_FIELD_BYTES, "reason too long");
            }
            Self::ScreenMetricsUpdate { .. }
            | Self::RequestClipboard
            | Self::Ping { .. }
            | Self::Pong { .. }
            | Self::ReleaseAllKeys => {}
        }
        Ok(())
    }
}

pub async fn write_kvm_message(
    send: &mut (impl tokio::io::AsyncWrite + Unpin),
    message: &KvmControlMessage,
) -> anyhow::Result<()> {
    use tokio::io::AsyncWriteExt;

    message.validate()?;
    let body = serde_json::to_vec(message)?;
    let max_len = if message.may_carry_clipboard() {
        KVM_MAX_FRAME_BYTES
    } else {
        KVM_MAX_CONTROL_FRAME_BYTES
    };
    anyhow::ensure!(
        !body.is_empty() && body.len() <= max_len,
        "KVM frame size {} exceeds limit {}",
        body.len(),
        max_len
    );
    let len = (body.len() as u32).to_be_bytes();
    send.write_all(&len).await?;
    send.write_all(&body).await?;
    send.flush().await?;
    Ok(())
}

pub async fn read_kvm_message(
    recv: &mut (impl tokio::io::AsyncRead + Unpin),
) -> anyhow::Result<KvmControlMessage> {
    use tokio::io::AsyncReadExt;

    let mut len_buf = [0u8; 4];
    recv.read_exact(&mut len_buf).await?;
    let len = u32::from_be_bytes(len_buf) as usize;
    anyhow::ensure!(
        len > 0 && len <= KVM_MAX_FRAME_BYTES,
        "invalid KVM frame length {}",
        len
    );
    let mut body = vec![0u8; len];
    recv.read_exact(&mut body).await?;
    let message: KvmControlMessage = serde_json::from_slice(&body)?;
    if !message.may_carry_clipboard() {
        anyhow::ensure!(
            len <= KVM_MAX_CONTROL_FRAME_BYTES,
            "non-clipboard KVM frame {} exceeds control limit {}",
            message.kind(),
            KVM_MAX_CONTROL_FRAME_BYTES
        );
    }
    message.validate()?;
    Ok(message)
}

/// Pure-Rust FIPS 180-4 SHA-256 returning a lowercase 64-char hex digest.
/// Zero external dependencies so `sendme-protocol` compiles identically on
/// native and `wasm32` without extra crates.
pub fn sha256_hex(data: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];

    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];

    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut padded = Vec::with_capacity((data.len() + 9 + 63) & !63);
    padded.extend_from_slice(data);
    padded.push(0x80);
    while (padded.len() % 64) != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in padded.chunks_exact(64) {
        let mut w = [0u32; 64];
        for (i, word) in chunk.chunks_exact(4).enumerate() {
            w[i] = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }

        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }

        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }

    let mut digest = [0u8; 32];
    for (i, word) in h.iter().enumerate() {
        digest[i * 4..(i + 1) * 4].copy_from_slice(&word.to_be_bytes());
    }
    data_encoding::HEXLOWER.encode(&digest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_matches_nist_vectors() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            sha256_hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
    }

    #[test]
    fn clipboard_payload_enforces_256kb_cap_and_hash() {
        let ok = KvmClipboardPayload::from_text("hello dashbeam".to_string()).unwrap();
        assert!(ok.validate().is_ok());

        let exact = KvmClipboardPayload::from_text("a".repeat(KVM_MAX_CLIPBOARD_BYTES)).unwrap();
        assert!(exact.validate().is_ok());

        let too_big = KvmClipboardPayload::from_text("a".repeat(KVM_MAX_CLIPBOARD_BYTES + 1));
        assert!(too_big.is_err());

        let tampered = KvmClipboardPayload {
            sha256: ok.sha256.clone(),
            text: "tampered".to_string(),
            image_png_base64: None,
        };
        assert!(tampered.validate().is_err());

        // PNG image clipboard payload round-trip + validation
        let mut fake_png = PNG_MAGIC.to_vec();
        fake_png.extend_from_slice(&[0u8; 32]);
        let img = KvmClipboardPayload::from_png_bytes(&fake_png).unwrap();
        assert!(img.is_image());
        assert!(img.validate().is_ok());
        assert_eq!(img.decode_png_bytes().unwrap().as_deref(), Some(fake_png.as_slice()));

        // Reject non-PNG bytes and oversized PNGs
        assert!(KvmClipboardPayload::from_png_bytes(b"not-a-png").is_err());
        let mut huge_png = PNG_MAGIC.to_vec();
        huge_png.resize(KVM_MAX_IMAGE_CLIPBOARD_BYTES + 1, 0);
        assert!(KvmClipboardPayload::from_png_bytes(&huge_png).is_err());

        // Backwards compatibility: legacy JSON without imagePngBase64 field still parses cleanly
        let legacy_json = format!(r#"{{"sha256":"{}","text":"hello dashbeam"}}"#, ok.sha256);
        let parsed: KvmClipboardPayload = serde_json::from_str(&legacy_json).unwrap();
        assert_eq!(parsed, ok);
        assert!(parsed.validate().is_ok());
    }

    #[tokio::test]
    async fn kvm_frames_round_trip_and_reject_invalid_payloads() {
        let (mut tx, mut rx) = tokio::io::duplex(64 * 1024);
        let msg = KvmControlMessage::EnterScreen {
            entry_edge: KvmEdge::Left,
            entry_norm_x: 0.0,
            entry_norm_y: 0.42,
            clipboard: Some(KvmClipboardPayload::from_text("sync text".into()).unwrap()),
        };
        write_kvm_message(&mut tx, &msg).await.unwrap();
        let decoded = read_kvm_message(&mut rx).await.unwrap();
        assert_eq!(decoded, msg);

        let batch = KvmControlMessage::InputBatch {
            seq: 7,
            events: vec![
                KvmInputEvent::PointerDelta { dx: 12.5, dy: -3.0 },
                KvmInputEvent::Key {
                    hid_usage: 0x06,
                    pressed: true,
                    repeat: false,
                },
                KvmInputEvent::Wheel {
                    dx: 0.0,
                    dy: -18.0,
                    precise: true,
                },
            ],
        };
        write_kvm_message(&mut tx, &batch).await.unwrap();
        let decoded_batch = read_kvm_message(&mut rx).await.unwrap();
        assert_eq!(decoded_batch, batch);

        let bad_batch = KvmControlMessage::InputBatch {
            seq: 8,
            events: vec![KvmInputEvent::ReleaseAll; KVM_MAX_INPUT_BATCH_LEN + 1],
        };
        assert!(write_kvm_message(&mut tx, &bad_batch).await.is_err());
    }

    #[tokio::test]
    async fn oversized_frame_length_is_rejected_before_allocation() {
        use tokio::io::AsyncWriteExt;

        let (mut tx, mut rx) = tokio::io::duplex(64);
        let huge = ((KVM_MAX_FRAME_BYTES + 1) as u32).to_be_bytes();
        tx.write_all(&huge).await.unwrap();
        tx.flush().await.unwrap();
        assert!(read_kvm_message(&mut rx).await.is_err());
    }

    #[tokio::test]
    async fn android_text_input_and_request_clipboard_round_trip() {
        assert_eq!(KvmOs::from_os_str("android"), Some(KvmOs::Android));
        assert_eq!(KvmOs::Android.as_str(), "android");

        let (mut tx, mut rx) = tokio::io::duplex(64 * 1024);
        let text_batch = KvmControlMessage::InputBatch {
            seq: 12,
            events: vec![KvmInputEvent::TextInput {
                text: "你好 DashBeam!".to_string(),
            }],
        };
        write_kvm_message(&mut tx, &text_batch).await.unwrap();
        assert_eq!(read_kvm_message(&mut rx).await.unwrap(), text_batch);

        write_kvm_message(&mut tx, &KvmControlMessage::RequestClipboard)
            .await
            .unwrap();
        assert_eq!(
            read_kvm_message(&mut rx).await.unwrap(),
            KvmControlMessage::RequestClipboard
        );

        let empty_text = KvmControlMessage::InputBatch {
            seq: 13,
            events: vec![KvmInputEvent::TextInput {
                text: String::new(),
            }],
        };
        assert!(write_kvm_message(&mut tx, &empty_text).await.is_err());

        let too_long_text = KvmControlMessage::InputBatch {
            seq: 14,
            events: vec![KvmInputEvent::TextInput {
                text: "x".repeat(KVM_MAX_TEXT_INPUT_BYTES + 1),
            }],
        };
        assert!(write_kvm_message(&mut tx, &too_long_text).await.is_err());
    }
}
