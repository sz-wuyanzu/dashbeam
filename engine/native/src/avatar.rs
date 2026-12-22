use std::path::{Path, PathBuf};
use std::sync::Mutex;

use anyhow::{bail, ensure, Context};
use data_encoding::BASE64;
use protocol::{
    is_valid_avatar_hash, sha256_hex, PROFILE_AVATAR_MAX_BASE64_BYTES, PROFILE_AVATAR_MAX_BYTES,
    PROFILE_AVATAR_MAX_DIMENSION,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AvatarImageFormat {
    Webp,
    Jpeg,
    Png,
}

impl AvatarImageFormat {
    pub const ALL: [Self; 3] = [Self::Webp, Self::Jpeg, Self::Png];

    pub fn mime_type(self) -> &'static str {
        match self {
            Self::Webp => "image/webp",
            Self::Jpeg => "image/jpeg",
            Self::Png => "image/png",
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Self::Webp => "webp",
            Self::Jpeg => "jpg",
            Self::Png => "png",
        }
    }

    pub fn from_mime(mime: &str) -> Option<Self> {
        match mime.trim().to_ascii_lowercase().as_str() {
            "image/webp" => Some(Self::Webp),
            "image/jpeg" | "image/jpg" => Some(Self::Jpeg),
            "image/png" => Some(Self::Png),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct ValidatedAvatar {
    pub format: AvatarImageFormat,
    pub width: u32,
    pub height: u32,
    pub sha256_hex: String,
    pub bytes: Vec<u8>,
}

impl ValidatedAvatar {
    pub fn to_data_url(&self) -> String {
        avatar_bytes_to_data_url(self.format, &self.bytes)
    }
}

pub fn avatar_bytes_to_data_url(format: AvatarImageFormat, bytes: &[u8]) -> String {
    format!("data:{};base64,{}", format.mime_type(), BASE64.encode(bytes))
}

/// Decodes a raw base64 string or `data:image/<fmt>;base64,<b64>` URI into raw bytes.
pub fn decode_avatar_base64(input: &str) -> anyhow::Result<Vec<u8>> {
    let trimmed = input.trim();
    let b64 = if let Some(rest) = trimmed.strip_prefix("data:") {
        let Some((meta, payload)) = rest.split_once(',') else {
            bail!("invalid avatar data URL");
        };
        let meta_lower = meta.to_ascii_lowercase();
        let Some(mime) = meta_lower.strip_suffix(";base64") else {
            bail!("avatar data URL must be base64-encoded");
        };
        ensure!(
            AvatarImageFormat::from_mime(mime).is_some(),
            "unsupported avatar MIME type: {mime}"
        );
        payload.trim()
    } else {
        trimmed
    };

    ensure!(
        !b64.is_empty() && b64.len() <= PROFILE_AVATAR_MAX_BASE64_BYTES,
        "avatar base64 payload exceeds size limit"
    );

    let bytes = BASE64
        .decode(b64.as_bytes())
        .context("invalid base64 avatar payload")?;
    ensure!(
        !bytes.is_empty() && bytes.len() <= PROFILE_AVATAR_MAX_BYTES,
        "avatar exceeds maximum size of {} bytes",
        PROFILE_AVATAR_MAX_BYTES
    );
    Ok(bytes)
}

/// Validates raw avatar bytes strictly: byte budget, allowed raster format magic,
/// and image dimensions (`<= 256x256`) without trusting caller-provided MIME types.
pub fn validate_avatar_bytes(bytes: &[u8]) -> anyhow::Result<ValidatedAvatar> {
    ensure!(!bytes.is_empty(), "avatar payload is empty");
    ensure!(
        bytes.len() <= PROFILE_AVATAR_MAX_BYTES,
        "avatar exceeds maximum size of {} bytes",
        PROFILE_AVATAR_MAX_BYTES
    );

    let (format, width, height) = inspect_raster_header(bytes)?;
    ensure!(
        width > 0
            && height > 0
            && width <= PROFILE_AVATAR_MAX_DIMENSION
            && height <= PROFILE_AVATAR_MAX_DIMENSION,
        "avatar dimensions {}x{} exceed maximum {}x{}",
        width,
        height,
        PROFILE_AVATAR_MAX_DIMENSION,
        PROFILE_AVATAR_MAX_DIMENSION
    );

    Ok(ValidatedAvatar {
        format,
        width,
        height,
        sha256_hex: sha256_hex(bytes),
        bytes: bytes.to_vec(),
    })
}

fn inspect_raster_header(bytes: &[u8]) -> anyhow::Result<(AvatarImageFormat, u32, u32)> {
    if bytes.len() >= 24 && bytes[0..8] == [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A] {
        ensure!(&bytes[12..16] == b"IHDR", "invalid PNG header (missing IHDR)");
        let width = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
        let height = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
        return Ok((AvatarImageFormat::Png, width, height));
    }

    if bytes.len() >= 16 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        let (width, height) = parse_webp_dimensions(bytes)?;
        return Ok((AvatarImageFormat::Webp, width, height));
    }

    if bytes.len() >= 4 && bytes[0] == 0xFF && bytes[1] == 0xD8 && bytes[2] == 0xFF {
        let (width, height) = parse_jpeg_dimensions(bytes)?;
        return Ok((AvatarImageFormat::Jpeg, width, height));
    }

    bail!("unsupported avatar image format (allowed: WebP, JPEG, PNG)")
}

fn parse_webp_dimensions(bytes: &[u8]) -> anyhow::Result<(u32, u32)> {
    let chunk = &bytes[12..16];
    match chunk {
        b"VP8X" => {
            ensure!(bytes.len() >= 30, "truncated VP8X WebP header");
            let w_minus_1 =
                u32::from(bytes[24]) | (u32::from(bytes[25]) << 8) | (u32::from(bytes[26]) << 16);
            let h_minus_1 =
                u32::from(bytes[27]) | (u32::from(bytes[28]) << 8) | (u32::from(bytes[29]) << 16);
            Ok((w_minus_1 + 1, h_minus_1 + 1))
        }
        b"VP8L" => {
            ensure!(
                bytes.len() >= 25 && bytes[20] == 0x2F,
                "invalid VP8L WebP header"
            );
            let bits = u32::from_le_bytes([bytes[21], bytes[22], bytes[23], bytes[24]]);
            let width = (bits & 0x3FFF) + 1;
            let height = ((bits >> 14) & 0x3FFF) + 1;
            Ok((width, height))
        }
        b"VP8 " => {
            ensure!(
                bytes.len() >= 30 && bytes[23] == 0x9D && bytes[24] == 0x01 && bytes[25] == 0x2A,
                "invalid VP8 WebP header"
            );
            let width = u32::from(u16::from_le_bytes([bytes[26], bytes[27]]) & 0x3FFF);
            let height = u32::from(u16::from_le_bytes([bytes[28], bytes[29]]) & 0x3FFF);
            Ok((width, height))
        }
        _ => bail!("unsupported WebP chunk type"),
    }
}

fn parse_jpeg_dimensions(bytes: &[u8]) -> anyhow::Result<(u32, u32)> {
    let mut pos = 2usize;
    while pos < bytes.len() {
        while pos < bytes.len() && bytes[pos] != 0xFF {
            pos += 1;
        }
        while pos < bytes.len() && bytes[pos] == 0xFF {
            pos += 1;
        }
        if pos >= bytes.len() {
            break;
        }
        let marker = bytes[pos];
        pos += 1;

        // EOI / SOS: dimensions must appear before entropy-coded scan data.
        if marker == 0xD9 || marker == 0xDA {
            break;
        }
        // Standalone markers without length field.
        if marker == 0x01 || (0xD0..=0xD8).contains(&marker) {
            continue;
        }

        ensure!(pos + 2 <= bytes.len(), "truncated JPEG marker segment");
        let seg_len = u16::from_be_bytes([bytes[pos], bytes[pos + 1]]) as usize;
        ensure!(
            seg_len >= 2 && pos + seg_len <= bytes.len(),
            "invalid JPEG segment length"
        );

        let is_sof = matches!(
            marker,
            0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF
        );
        if is_sof {
            ensure!(seg_len >= 7, "truncated JPEG SOF segment");
            let height = u32::from(u16::from_be_bytes([bytes[pos + 3], bytes[pos + 4]]));
            let width = u32::from(u16::from_be_bytes([bytes[pos + 5], bytes[pos + 6]]));
            return Ok((width, height));
        }

        pos += seg_len;
    }

    bail!("JPEG image missing SOF dimensions")
}

/// Validates and normalizes an endpoint_id to lowercase 64-char hex to prevent path traversal.
pub fn normalize_avatar_endpoint_id(endpoint_id: &str) -> anyhow::Result<String> {
    let lowered = endpoint_id.trim().to_ascii_lowercase();
    ensure!(
        lowered.len() == 64 && lowered.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')),
        "invalid endpoint_id for avatar storage"
    );
    Ok(lowered)
}

/// Disk-backed avatar cache under `<data_dir>/avatars/`.
///
/// Layout:
/// - `<data_dir>/avatars/self.<ext>`
/// - `<data_dir>/avatars/peers/<endpoint_id_lower>.<ext>`
pub struct AvatarStore {
    root: PathBuf,
    file_lock: Mutex<()>,
}

impl AvatarStore {
    pub fn new(data_dir: &Path) -> Self {
        Self {
            root: data_dir.join("avatars"),
            file_lock: Mutex::new(()),
        }
    }

    fn lock_file(&self) -> std::sync::MutexGuard<'_, ()> {
        self.file_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn peers_dir(&self) -> PathBuf {
        self.root.join("peers")
    }

    fn self_path(&self, format: AvatarImageFormat) -> PathBuf {
        self.root.join(format!("self.{}", format.extension()))
    }

    fn peer_path(&self, normalized_id: &str, format: AvatarImageFormat) -> PathBuf {
        self.peers_dir()
            .join(format!("{normalized_id}.{}", format.extension()))
    }

    fn atomic_write(path: &Path, bytes: &[u8]) -> anyhow::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let tmp = path.with_extension("tmp");
        std::fs::write(&tmp, bytes)?;
        std::fs::rename(&tmp, path)?;
        Ok(())
    }

    pub fn save_self(&self, bytes: &[u8]) -> anyhow::Result<ValidatedAvatar> {
        let validated = validate_avatar_bytes(bytes)?;
        let _guard = self.lock_file();
        let target = self.self_path(validated.format);
        Self::atomic_write(&target, &validated.bytes)?;
        for fmt in AvatarImageFormat::ALL {
            if fmt != validated.format {
                let _ = std::fs::remove_file(self.self_path(fmt));
            }
        }
        Ok(validated)
    }

    pub fn clear_self(&self) -> anyhow::Result<()> {
        let _guard = self.lock_file();
        for fmt in AvatarImageFormat::ALL {
            let path = self.self_path(fmt);
            if path.exists() {
                let _ = std::fs::remove_file(path);
            }
        }
        Ok(())
    }

    pub fn load_self(&self) -> anyhow::Result<Option<(AvatarImageFormat, Vec<u8>)>> {
        let _guard = self.lock_file();
        for fmt in AvatarImageFormat::ALL {
            let path = self.self_path(fmt);
            if path.exists() {
                let bytes = std::fs::read(&path)
                    .with_context(|| format!("read self avatar {}", path.display()))?;
                if let Ok(validated) = validate_avatar_bytes(&bytes) {
                    return Ok(Some((validated.format, validated.bytes)));
                }
            }
        }
        Ok(None)
    }

    pub fn save_peer(
        &self,
        endpoint_id: &str,
        bytes: &[u8],
        expected_hash: Option<&str>,
    ) -> anyhow::Result<ValidatedAvatar> {
        let normalized_id = normalize_avatar_endpoint_id(endpoint_id)?;
        let validated = validate_avatar_bytes(bytes)?;
        if let Some(expected) = expected_hash {
            ensure!(
                is_valid_avatar_hash(expected) && validated.sha256_hex == expected,
                "peer avatar SHA-256 hash mismatch"
            );
        }
        let _guard = self.lock_file();
        let target = self.peer_path(&normalized_id, validated.format);
        Self::atomic_write(&target, &validated.bytes)?;
        for fmt in AvatarImageFormat::ALL {
            if fmt != validated.format {
                let _ = std::fs::remove_file(self.peer_path(&normalized_id, fmt));
            }
        }
        Ok(validated)
    }

    pub fn clear_peer(&self, endpoint_id: &str) -> anyhow::Result<()> {
        let Ok(normalized_id) = normalize_avatar_endpoint_id(endpoint_id) else {
            return Ok(());
        };
        let _guard = self.lock_file();
        for fmt in AvatarImageFormat::ALL {
            let path = self.peer_path(&normalized_id, fmt);
            if path.exists() {
                let _ = std::fs::remove_file(path);
            }
        }
        Ok(())
    }

    pub fn load_peer(
        &self,
        endpoint_id: &str,
    ) -> anyhow::Result<Option<(AvatarImageFormat, Vec<u8>)>> {
        let Ok(normalized_id) = normalize_avatar_endpoint_id(endpoint_id) else {
            return Ok(None);
        };
        let _guard = self.lock_file();
        for fmt in AvatarImageFormat::ALL {
            let path = self.peer_path(&normalized_id, fmt);
            if path.exists() {
                let bytes = std::fs::read(&path)
                    .with_context(|| format!("read peer avatar {}", path.display()))?;
                if let Ok(validated) = validate_avatar_bytes(&bytes) {
                    return Ok(Some((validated.format, validated.bytes)));
                }
            }
        }
        Ok(None)
    }

    pub fn load_data_url_for(
        &self,
        self_endpoint_id: &str,
        target_endpoint_id: &str,
    ) -> anyhow::Result<Option<String>> {
        let found = if target_endpoint_id.eq_ignore_ascii_case(self_endpoint_id) {
            self.load_self()?
        } else {
            self.load_peer(target_endpoint_id)?
        };
        Ok(found.map(|(fmt, bytes)| avatar_bytes_to_data_url(fmt, &bytes)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn minimal_png(width: u32, height: u32) -> Vec<u8> {
        let mut bytes = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
        bytes.extend_from_slice(&13u32.to_be_bytes());
        bytes.extend_from_slice(b"IHDR");
        bytes.extend_from_slice(&width.to_be_bytes());
        bytes.extend_from_slice(&height.to_be_bytes());
        bytes.extend_from_slice(&[8, 6, 0, 0, 0]); // bit depth, color type, comp, filter, interlace
        bytes.extend_from_slice(&[0; 4]); // placeholder CRC
        bytes
    }

    fn minimal_jpeg(width: u16, height: u16) -> Vec<u8> {
        let mut bytes = vec![0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x04, 0x00, 0x00];
        // SOF0 marker with length 11
        bytes.extend_from_slice(&[0xFF, 0xC0, 0x00, 0x0B, 0x08]);
        bytes.extend_from_slice(&height.to_be_bytes());
        bytes.extend_from_slice(&width.to_be_bytes());
        bytes.extend_from_slice(&[0x01, 0x01, 0x11, 0x00, 0xFF, 0xD9]);
        bytes
    }

    fn minimal_webp_vp8x(width: u32, height: u32) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(30);
        bytes.extend_from_slice(b"RIFF");
        bytes.extend_from_slice(&22u32.to_le_bytes());
        bytes.extend_from_slice(b"WEBP");
        bytes.extend_from_slice(b"VP8X");
        bytes.extend_from_slice(&10u32.to_le_bytes());
        bytes.extend_from_slice(&[0u8; 4]);
        let w = width - 1;
        let h = height - 1;
        bytes.extend_from_slice(&[
            (w & 0xFF) as u8,
            ((w >> 8) & 0xFF) as u8,
            ((w >> 16) & 0xFF) as u8,
        ]);
        bytes.extend_from_slice(&[
            (h & 0xFF) as u8,
            ((h >> 8) & 0xFF) as u8,
            ((h >> 16) & 0xFF) as u8,
        ]);
        bytes
    }

    fn minimal_webp_vp8l(width: u32, height: u32) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(25);
        bytes.extend_from_slice(b"RIFF");
        bytes.extend_from_slice(&17u32.to_le_bytes());
        bytes.extend_from_slice(b"WEBP");
        bytes.extend_from_slice(b"VP8L");
        bytes.extend_from_slice(&5u32.to_le_bytes());
        bytes.push(0x2F);
        let bits = ((width - 1) & 0x3FFF) | (((height - 1) & 0x3FFF) << 14);
        bytes.extend_from_slice(&bits.to_le_bytes());
        bytes
    }

    #[test]
    fn validates_png_jpeg_and_webp_headers() {
        let png = validate_avatar_bytes(&minimal_png(256, 256)).unwrap();
        assert_eq!(png.format, AvatarImageFormat::Png);
        assert_eq!((png.width, png.height), (256, 256));
        assert!(is_valid_avatar_hash(&png.sha256_hex));

        let jpg = validate_avatar_bytes(&minimal_jpeg(128, 128)).unwrap();
        assert_eq!(jpg.format, AvatarImageFormat::Jpeg);
        assert_eq!((jpg.width, jpg.height), (128, 128));

        let vp8x = validate_avatar_bytes(&minimal_webp_vp8x(256, 200)).unwrap();
        assert_eq!(vp8x.format, AvatarImageFormat::Webp);
        assert_eq!((vp8x.width, vp8x.height), (256, 200));

        let vp8l = validate_avatar_bytes(&minimal_webp_vp8l(64, 64)).unwrap();
        assert_eq!(vp8l.format, AvatarImageFormat::Webp);
        assert_eq!((vp8l.width, vp8l.height), (64, 64));
    }

    #[test]
    fn rejects_svg_oversized_dimensions_and_oversized_bytes() {
        assert!(validate_avatar_bytes(b"<svg xmlns='http://www.w3.org/2000/svg'></svg>").is_err());
        assert!(validate_avatar_bytes(&minimal_png(257, 256)).is_err());
        assert!(validate_avatar_bytes(&minimal_jpeg(512, 512)).is_err());
        assert!(validate_avatar_bytes(&minimal_webp_vp8x(300, 100)).is_err());

        let mut too_big = minimal_png(64, 64);
        too_big.resize(PROFILE_AVATAR_MAX_BYTES + 1, 0);
        assert!(validate_avatar_bytes(&too_big).is_err());
    }

    #[test]
    fn store_saves_replaces_clears_and_blocks_path_traversal() {
        let dir = tempfile::tempdir().unwrap();
        let store = AvatarStore::new(dir.path());
        let peer_id = "ab".repeat(32);

        // Save self PNG then replace with JPEG -> PNG should be removed
        let png = minimal_png(64, 64);
        let saved_png = store.save_self(&png).unwrap();
        assert!(dir.path().join("avatars/self.png").exists());
        let jpg = minimal_jpeg(64, 64);
        let saved_jpg = store.save_self(&jpg).unwrap();
        assert_ne!(saved_png.sha256_hex, saved_jpg.sha256_hex);
        assert!(!dir.path().join("avatars/self.png").exists());
        assert!(dir.path().join("avatars/self.jpg").exists());

        let loaded = store.load_self().unwrap().unwrap();
        assert_eq!(loaded.0, AvatarImageFormat::Jpeg);
        assert_eq!(loaded.1, jpg);

        store.clear_self().unwrap();
        assert!(store.load_self().unwrap().is_none());

        // Peer hash verification and traversal guard
        let wrong_hash = "0".repeat(64);
        assert!(store.save_peer(&peer_id, &png, Some(&wrong_hash)).is_err());
        assert!(store.save_peer("../../etc/passwd", &png, None).is_err());

        let peer_saved = store
            .save_peer(&peer_id.to_uppercase(), &png, Some(&saved_png.sha256_hex))
            .unwrap();
        assert_eq!(peer_saved.sha256_hex, saved_png.sha256_hex);
        assert!(store.load_peer(&peer_id).unwrap().is_some());

        store.clear_peer(&peer_id).unwrap();
        assert!(store.load_peer(&peer_id).unwrap().is_none());
    }

    #[test]
    fn decode_base64_accepts_data_url_and_rejects_svg_data_url() {
        let png = minimal_png(32, 32);
        let data_url = avatar_bytes_to_data_url(AvatarImageFormat::Png, &png);
        assert_eq!(decode_avatar_base64(&data_url).unwrap(), png);
        assert!(decode_avatar_base64("data:image/svg+xml;base64,PHN2Zz4=").is_err());
    }
}
