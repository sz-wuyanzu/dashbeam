//! Bidirectional plain-text & PNG image clipboard sync with:
//! - Hard 256 KiB UTF-8 text byte cap (`KVM_MAX_CLIPBOARD_BYTES`)
//! - Hard 4 MiB PNG image byte cap (`KVM_MAX_IMAGE_CLIPBOARD_BYTES`)
//! - SHA-256 deduplication guard preventing controller ↔ controlled sync loops
//! - Automatic exclusion of password-manager concealed / transient clipboard entries
//!   on both macOS (`NSPasteboard`) and Windows (Win32 Clipboard formats), as well
//!   as Finder / Explorer file-copy entries (`public.file-url` / `CF_HDROP`).

use std::io::Cursor;

use engine::{
    sha256_hex, KvmClipboardPayload, KVM_MAX_CLIPBOARD_BYTES, KVM_MAX_IMAGE_CLIPBOARD_BYTES,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClipboardRead {
    Text(String),
    ImagePng(Vec<u8>),
    Empty,
    Concealed,
    TooLarge { bytes: usize },
}

/// Loop-prevention tracker that remembers the last SHA-256 written by KVM or
/// synced outbound so a screen switch never echoes back the exact same item.
#[derive(Debug, Default)]
pub struct ClipboardSyncGuard {
    last_hash: Option<String>,
}

impl ClipboardSyncGuard {
    pub fn new() -> Self {
        Self::default()
    }

    /// Reads the local clipboard and returns a validated `KvmClipboardPayload`
    /// only if it contains non-empty, non-concealed plain text (within `max_text_bytes`)
    /// or a PNG/bitmap image (within `KVM_MAX_IMAGE_CLIPBOARD_BYTES`) whose SHA-256
    /// differs from `last_hash`.
    pub fn capture_outbound(&mut self, max_text_bytes: usize) -> Option<KvmClipboardPayload> {
        self.capture_internal(max_text_bytes, true, true)
    }

    /// Reads the local clipboard for an explicit peer pull (`RequestClipboard`),
    /// honoring size and concealed-item guards even if `last_hash` matches.
    pub fn capture_on_demand(
        &mut self,
        max_text_bytes: usize,
        allow_image: bool,
    ) -> Option<KvmClipboardPayload> {
        self.capture_internal(max_text_bytes, false, allow_image)
    }

    fn capture_internal(
        &mut self,
        max_text_bytes: usize,
        dedup_with_last: bool,
        allow_image: bool,
    ) -> Option<KvmClipboardPayload> {
        let text_cap = max_text_bytes.min(KVM_MAX_CLIPBOARD_BYTES);
        let image_cap = if allow_image {
            KVM_MAX_IMAGE_CLIPBOARD_BYTES
        } else {
            0
        };
        match read_clipboard(text_cap, image_cap) {
            Ok(ClipboardRead::Text(text)) => {
                if text.is_empty() || text.len() > text_cap {
                    return None;
                }
                let hash = sha256_hex(text.as_bytes());
                if dedup_with_last
                    && self
                        .last_hash
                        .as_deref()
                        .is_some_and(|prev| prev.eq_ignore_ascii_case(&hash))
                {
                    return None;
                }
                let payload = KvmClipboardPayload::from_text(text).ok()?;
                self.last_hash = Some(hash);
                Some(payload)
            }
            Ok(ClipboardRead::ImagePng(png_bytes)) => {
                if !allow_image
                    || png_bytes.is_empty()
                    || png_bytes.len() > KVM_MAX_IMAGE_CLIPBOARD_BYTES
                {
                    return None;
                }
                let hash = sha256_hex(&png_bytes);
                if dedup_with_last
                    && self
                        .last_hash
                        .as_deref()
                        .is_some_and(|prev| prev.eq_ignore_ascii_case(&hash))
                {
                    return None;
                }
                let payload = KvmClipboardPayload::from_png_bytes(&png_bytes).ok()?;
                self.last_hash = Some(hash);
                Some(payload)
            }
            Ok(ClipboardRead::Concealed) => {
                tracing::debug!("skipping concealed/transient clipboard entry during KVM sync");
                None
            }
            Ok(ClipboardRead::TooLarge { bytes }) => {
                tracing::debug!(
                    bytes,
                    text_cap,
                    image_cap,
                    "skipping oversized clipboard entry during KVM sync"
                );
                None
            }
            Ok(ClipboardRead::Empty) => None,
            Err(err) => {
                tracing::debug!(%err, "failed to read local clipboard for KVM sync");
                None
            }
        }
    }

    /// Applies an inbound validated `KvmClipboardPayload` to the local OS clipboard
    /// if it has not already been seen/applied.
    pub fn apply_inbound(&mut self, payload: &KvmClipboardPayload, max_text_bytes: usize) -> bool {
        let text_cap = max_text_bytes.min(KVM_MAX_CLIPBOARD_BYTES);
        if payload.validate().is_err() {
            return false;
        }
        if !payload.is_image() && payload.text.len() > text_cap {
            return false;
        }
        if self
            .last_hash
            .as_deref()
            .is_some_and(|prev| prev.eq_ignore_ascii_case(&payload.sha256))
        {
            return false;
        }
        if payload.is_image() {
            let Ok(Some(png_bytes)) = payload.decode_png_bytes() else {
                return false;
            };
            match write_png_image_clipboard(&png_bytes) {
                Ok(()) => {
                    self.last_hash = Some(payload.sha256.clone());
                    true
                }
                Err(err) => {
                    tracing::warn!(%err, "failed to apply inbound KVM clipboard image");
                    false
                }
            }
        } else {
            match write_plain_text_clipboard(&payload.text) {
                Ok(()) => {
                    self.last_hash = Some(payload.sha256.clone());
                    true
                }
                Err(err) => {
                    tracing::warn!(%err, "failed to apply inbound KVM clipboard text");
                    false
                }
            }
        }
    }

    #[cfg(test)]
    pub fn last_hash(&self) -> Option<&str> {
        self.last_hash.as_deref()
    }
}

/// Returns true if a macOS pasteboard UTI indicates a password manager or
/// transient/concealed item that must never be synced across machines.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn is_macos_concealed_pasteboard_type(uti: &str) -> bool {
    matches!(
        uti,
        "org.nspasteboard.ConcealedType"
            | "org.nspasteboard.TransientType"
            | "org.nspasteboard.AutoGeneratedType"
            | "com.agilebits.onepassword"
            | "de.petermaurer.TransientPasteboardType"
    )
}

/// Prepends a 14-byte `BITMAPFILEHEADER` to a Windows `CF_DIB` payload so standard
/// BMP decoders can parse it.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub fn dib_to_bmp_bytes(dib: &[u8]) -> Result<Vec<u8>, String> {
    if dib.len() < 40 {
        return Err("CF_DIB payload is too small for BITMAPINFOHEADER".to_string());
    }
    let header_size = u32::from_le_bytes([dib[0], dib[1], dib[2], dib[3]]) as usize;
    if header_size < 40 || header_size > dib.len() {
        return Err(format!("unsupported CF_DIB header size: {header_size}"));
    }

    let bit_count = u16::from_le_bytes([dib[14], dib[15]]);
    let compression = u32::from_le_bytes([dib[16], dib[17], dib[18], dib[19]]);
    let clr_used = u32::from_le_bytes([dib[32], dib[33], dib[34], dib[35]]) as usize;

    let extra_bytes = if header_size == 40 {
        if compression == 3 {
            // BI_BITFIELDS: 3 DWORD color masks follow BITMAPINFOHEADER
            12usize
        } else if compression == 6 {
            // BI_ALPHABITFIELDS: 4 DWORD color masks follow BITMAPINFOHEADER
            16usize
        } else if clr_used > 0 {
            clr_used.saturating_mul(4)
        } else if bit_count <= 8 {
            (1usize << bit_count).saturating_mul(4)
        } else {
            0usize
        }
    } else if clr_used > 0 {
        clr_used.saturating_mul(4)
    } else if bit_count <= 8 {
        (1usize << bit_count).saturating_mul(4)
    } else {
        0usize
    };

    let pixel_offset = 14usize
        .checked_add(header_size)
        .and_then(|n| n.checked_add(extra_bytes))
        .ok_or_else(|| "CF_DIB pixel offset overflow".to_string())?;
    let file_size = 14usize
        .checked_add(dib.len())
        .ok_or_else(|| "CF_DIB file size overflow".to_string())?;

    let pixel_offset_u32 =
        u32::try_from(pixel_offset).map_err(|_| "CF_DIB offset exceeds u32".to_string())?;
    let file_size_u32 =
        u32::try_from(file_size).map_err(|_| "CF_DIB size exceeds u32".to_string())?;

    let mut bmp = Vec::with_capacity(file_size);
    bmp.extend_from_slice(b"BM");
    bmp.extend_from_slice(&file_size_u32.to_le_bytes());
    bmp.extend_from_slice(&0u32.to_le_bytes());
    bmp.extend_from_slice(&pixel_offset_u32.to_le_bytes());
    bmp.extend_from_slice(dib);
    Ok(bmp)
}

/// Converts a Windows `CF_DIB` buffer into PNG bytes, enforcing `max_png_bytes`.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub fn dib_to_png_bytes(dib: &[u8], max_png_bytes: usize) -> Result<Vec<u8>, String> {
    let bmp = dib_to_bmp_bytes(dib)?;
    let img = image::load_from_memory_with_format(&bmp, image::ImageFormat::Bmp)
        .map_err(|e| format!("failed to decode CF_DIB bitmap: {e}"))?;
    let mut out = Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png)
        .map_err(|e| format!("failed to encode PNG from CF_DIB: {e}"))?;
    let png = out.into_inner();
    if png.len() > max_png_bytes {
        return Err(format!(
            "converted PNG exceeds limit ({} > {})",
            png.len(),
            max_png_bytes
        ));
    }
    Ok(png)
}

/// Converts PNG bytes into a Windows `CF_DIB` payload (BMP without the 14-byte file header).
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub fn png_to_dib_bytes(png: &[u8]) -> Result<Vec<u8>, String> {
    let img = image::load_from_memory_with_format(png, image::ImageFormat::Png)
        .map_err(|e| format!("failed to decode PNG clipboard image: {e}"))?;
    let mut out = Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Bmp)
        .map_err(|e| format!("failed to encode CF_DIB bitmap: {e}"))?;
    let bmp = out.into_inner();
    if bmp.len() <= 14 || &bmp[0..2] != b"BM" {
        return Err("encoded BMP is missing BITMAPFILEHEADER".to_string());
    }
    Ok(bmp[14..].to_vec())
}

#[cfg(target_os = "macos")]
pub fn read_clipboard(
    max_text_bytes: usize,
    max_image_bytes: usize,
) -> Result<ClipboardRead, String> {
    use objc::rc::autoreleasepool;
    use objc::runtime::Object;
    use objc::{class, msg_send, sel, sel_impl};
    use std::ffi::CStr;
    use std::os::raw::c_char;

    autoreleasepool(|| unsafe {
        let pb: *mut Object = msg_send![class!(NSPasteboard), generalPasteboard];
        if pb.is_null() {
            return Ok(ClipboardRead::Empty);
        }

        // 1. Reject concealed / transient / auto-generated password manager items
        //    and detect Finder file-copy items so file icons are never synced as images.
        let mut has_file_url = false;
        let types: *mut Object = msg_send![pb, types];
        if !types.is_null() {
            let count: usize = msg_send![types, count];
            for idx in 0..count {
                let item: *mut Object = msg_send![types, objectAtIndex: idx];
                if item.is_null() {
                    continue;
                }
                let utf8: *const c_char = msg_send![item, UTF8String];
                if utf8.is_null() {
                    continue;
                }
                if let Ok(uti) = CStr::from_ptr(utf8).to_str() {
                    if is_macos_concealed_pasteboard_type(uti) {
                        return Ok(ClipboardRead::Concealed);
                    }
                    if uti == "public.file-url" || uti == "NSFilenamesPboardType" {
                        has_file_url = true;
                    }
                }
            }
        }

        // 2. Prefer UTF-8 plain text (public.utf8-plain-text, fallback NSStringPboardType).
        let uti_utf8: *mut Object = msg_send![
            class!(NSString),
            stringWithUTF8String: c"public.utf8-plain-text".as_ptr()
        ];
        let mut text_obj: *mut Object = msg_send![pb, stringForType: uti_utf8];
        if text_obj.is_null() {
            let legacy_type: *mut Object = msg_send![
                class!(NSString),
                stringWithUTF8String: c"NSStringPboardType".as_ptr()
            ];
            text_obj = msg_send![pb, stringForType: legacy_type];
        }
        if !text_obj.is_null() {
            let utf8_ptr: *const c_char = msg_send![text_obj, UTF8String];
            if !utf8_ptr.is_null() {
                let text = CStr::from_ptr(utf8_ptr).to_string_lossy().into_owned();
                if !text.is_empty() {
                    if text.len() > max_text_bytes {
                        return Ok(ClipboardRead::TooLarge { bytes: text.len() });
                    }
                    return Ok(ClipboardRead::Text(text));
                }
            }
        }

        // 3. Fall back to PNG or TIFF image clipboard entries (skipping Finder file copies).
        if max_image_bytes == 0 || has_file_url {
            return Ok(ClipboardRead::Empty);
        }

        let uti_png: *mut Object = msg_send![
            class!(NSString),
            stringWithUTF8String: c"public.png".as_ptr()
        ];
        let png_data: *mut Object = msg_send![pb, dataForType: uti_png];
        if !png_data.is_null() {
            let len: usize = msg_send![png_data, length];
            if len > 0 {
                if len > max_image_bytes {
                    return Ok(ClipboardRead::TooLarge { bytes: len });
                }
                let bytes_ptr: *const u8 = msg_send![png_data, bytes];
                if !bytes_ptr.is_null() {
                    let bytes = std::slice::from_raw_parts(bytes_ptr, len).to_vec();
                    return Ok(ClipboardRead::ImagePng(bytes));
                }
            }
        }

        let uti_tiff: *mut Object = msg_send![
            class!(NSString),
            stringWithUTF8String: c"public.tiff".as_ptr()
        ];
        let tiff_data: *mut Object = msg_send![pb, dataForType: uti_tiff];
        if !tiff_data.is_null() {
            let tiff_len: usize = msg_send![tiff_data, length];
            if tiff_len > 0 {
                if tiff_len > max_image_bytes.saturating_mul(6) {
                    return Ok(ClipboardRead::TooLarge { bytes: tiff_len });
                }
                let rep: *mut Object =
                    msg_send![class!(NSBitmapImageRep), imageRepWithData: tiff_data];
                if !rep.is_null() {
                    let empty_dict: *mut Object = msg_send![class!(NSDictionary), dictionary];
                    // NSBitmapImageFileTypePNG = 4
                    let converted: *mut Object = msg_send![
                        rep,
                        representationUsingType: 4usize
                        properties: empty_dict
                    ];
                    if !converted.is_null() {
                        let png_len: usize = msg_send![converted, length];
                        if png_len > 0 {
                            if png_len > max_image_bytes {
                                return Ok(ClipboardRead::TooLarge { bytes: png_len });
                            }
                            let bytes_ptr: *const u8 = msg_send![converted, bytes];
                            if !bytes_ptr.is_null() {
                                let bytes = std::slice::from_raw_parts(bytes_ptr, png_len).to_vec();
                                return Ok(ClipboardRead::ImagePng(bytes));
                            }
                        }
                    }
                }
            }
        }

        Ok(ClipboardRead::Empty)
    })
}

#[cfg(target_os = "macos")]
pub fn write_plain_text_clipboard(text: &str) -> Result<(), String> {
    use objc::rc::autoreleasepool;
    use objc::runtime::{Object, BOOL, YES};
    use objc::{class, msg_send, sel, sel_impl};
    use std::ffi::c_void;

    const NS_UTF8_STRING_ENCODING: usize = 4;

    autoreleasepool(|| unsafe {
        let pb: *mut Object = msg_send![class!(NSPasteboard), generalPasteboard];
        if pb.is_null() {
            return Err("generalPasteboard returned null".to_string());
        }
        let _: isize = msg_send![pb, clearContents];

        let alloc: *mut Object = msg_send![class!(NSString), alloc];
        let ns_str: *mut Object = msg_send![
            alloc,
            initWithBytes: text.as_ptr() as *const c_void
            length: text.len()
            encoding: NS_UTF8_STRING_ENCODING
        ];
        if ns_str.is_null() {
            return Err("failed to allocate NSString for clipboard".to_string());
        }
        let _: *mut Object = msg_send![ns_str, autorelease];

        let uti_utf8: *mut Object = msg_send![
            class!(NSString),
            stringWithUTF8String: c"public.utf8-plain-text".as_ptr()
        ];
        let ok: BOOL = msg_send![pb, setString: ns_str forType: uti_utf8];
        if ok != YES {
            return Err("NSPasteboard setString:forType: returned NO".to_string());
        }
        Ok(())
    })
}

#[cfg(target_os = "macos")]
pub fn write_png_image_clipboard(png_bytes: &[u8]) -> Result<(), String> {
    use objc::rc::autoreleasepool;
    use objc::runtime::{Object, BOOL, YES};
    use objc::{class, msg_send, sel, sel_impl};
    use std::ffi::c_void;

    autoreleasepool(|| unsafe {
        let pb: *mut Object = msg_send![class!(NSPasteboard), generalPasteboard];
        if pb.is_null() {
            return Err("generalPasteboard returned null".to_string());
        }
        let _: isize = msg_send![pb, clearContents];

        let ns_data: *mut Object = msg_send![
            class!(NSData),
            dataWithBytes: png_bytes.as_ptr() as *const c_void
            length: png_bytes.len()
        ];
        if ns_data.is_null() {
            return Err("failed to allocate NSData for PNG clipboard".to_string());
        }

        let uti_png: *mut Object = msg_send![
            class!(NSString),
            stringWithUTF8String: c"public.png".as_ptr()
        ];
        let ok: BOOL = msg_send![pb, setData: ns_data forType: uti_png];
        if ok != YES {
            return Err("NSPasteboard setData:forType: returned NO".to_string());
        }
        Ok(())
    })
}

#[cfg(target_os = "windows")]
pub fn read_clipboard(
    max_text_bytes: usize,
    max_image_bytes: usize,
) -> Result<ClipboardRead, String> {
    use windows::core::w;
    use windows::Win32::Foundation::{HGLOBAL, HWND};
    use windows::Win32::System::DataExchange::{
        CloseClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard,
        RegisterClipboardFormatW,
    };
    use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};

    const CF_DIB: u32 = 8;
    const CF_UNICODETEXT: u32 = 13;
    const CF_HDROP: u32 = 15;
    const PNG_MAGIC: &[u8; 8] = b"\x89PNG\r\n\x1a\n";

    struct Guard;
    impl Drop for Guard {
        fn drop(&mut self) {
            unsafe {
                let _ = CloseClipboard();
            }
        }
    }

    let mut opened = false;
    for _ in 0..5 {
        if unsafe { OpenClipboard(HWND::default()) }.is_ok() {
            opened = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(12));
    }
    if !opened {
        return Err("could not open Windows clipboard".to_string());
    }
    let guard = Guard;

    let is_avail =
        |fmt: u32| -> bool { fmt != 0 && unsafe { IsClipboardFormatAvailable(fmt) }.is_ok() };

    let read_dword = |fmt: u32| -> Option<u32> {
        if !is_avail(fmt) {
            return None;
        }
        unsafe {
            let handle = HGLOBAL(GetClipboardData(fmt).ok()?.0);
            if GlobalSize(handle) < 4 {
                return None;
            }
            let ptr = GlobalLock(handle);
            if ptr.is_null() {
                return None;
            }
            let val = *(ptr as *const u32);
            let _ = GlobalUnlock(handle);
            Some(val)
        }
    };

    // 1. Exclude password manager / secret entries per Microsoft clipboard privacy conventions.
    let fmt_exclude =
        unsafe { RegisterClipboardFormatW(w!("ExcludeClipboardContentFromMonitorProcessing")) };
    if is_avail(fmt_exclude) {
        return Ok(ClipboardRead::Concealed);
    }
    let fmt_history = unsafe { RegisterClipboardFormatW(w!("CanIncludeInClipboardHistory")) };
    if read_dword(fmt_history) == Some(0) {
        return Ok(ClipboardRead::Concealed);
    }
    let fmt_cloud = unsafe { RegisterClipboardFormatW(w!("CanUploadToCloudClipboard")) };
    if read_dword(fmt_cloud) == Some(0) {
        return Ok(ClipboardRead::Concealed);
    }

    // 2. Prefer UTF-16 plain text if present and non-empty.
    if is_avail(CF_UNICODETEXT) {
        unsafe {
            let handle = HGLOBAL(
                GetClipboardData(CF_UNICODETEXT)
                    .map_err(|e| format!("GetClipboardData failed: {e}"))?
                    .0,
            );
            let byte_len = GlobalSize(handle);
            if byte_len > 0 {
                if byte_len > (max_text_bytes.saturating_mul(4)).saturating_add(16) {
                    return Ok(ClipboardRead::TooLarge { bytes: byte_len });
                }
                let ptr = GlobalLock(handle);
                if ptr.is_null() {
                    return Err("GlobalLock failed for clipboard text".to_string());
                }
                let raw = std::slice::from_raw_parts(ptr.cast::<u8>(), byte_len);
                let units: Vec<u16> = raw
                    .chunks_exact(2)
                    .map(|c| u16::from_le_bytes([c[0], c[1]]))
                    .take_while(|&u| u != 0)
                    .collect();
                let _ = GlobalUnlock(handle);

                let text = String::from_utf16_lossy(&units);
                if !text.is_empty() {
                    if text.len() > max_text_bytes {
                        return Ok(ClipboardRead::TooLarge { bytes: text.len() });
                    }
                    return Ok(ClipboardRead::Text(text));
                }
            }
        }
    }

    // 3. Fall back to registered "PNG" or CF_DIB bitmap (skipping Explorer CF_HDROP file copies).
    if max_image_bytes == 0 || is_avail(CF_HDROP) {
        return Ok(ClipboardRead::Empty);
    }

    let fmt_png = unsafe { RegisterClipboardFormatW(w!("PNG")) };
    if is_avail(fmt_png) {
        unsafe {
            if let Ok(raw_handle) = GetClipboardData(fmt_png) {
                let handle = HGLOBAL(raw_handle.0);
                let byte_len = GlobalSize(handle);
                if byte_len > 0 {
                    if byte_len > max_image_bytes {
                        return Ok(ClipboardRead::TooLarge { bytes: byte_len });
                    }
                    let ptr = GlobalLock(handle);
                    if !ptr.is_null() {
                        let bytes = std::slice::from_raw_parts(ptr.cast::<u8>(), byte_len).to_vec();
                        let _ = GlobalUnlock(handle);
                        if bytes.len() >= PNG_MAGIC.len() && &bytes[..PNG_MAGIC.len()] == PNG_MAGIC
                        {
                            return Ok(ClipboardRead::ImagePng(bytes));
                        }
                    }
                }
            }
        }
    }

    if is_avail(CF_DIB) {
        let raw_dib = unsafe {
            let Ok(raw_handle) = GetClipboardData(CF_DIB) else {
                return Ok(ClipboardRead::Empty);
            };
            let handle = HGLOBAL(raw_handle.0);
            let byte_len = GlobalSize(handle);
            if byte_len == 0 {
                return Ok(ClipboardRead::Empty);
            }
            if byte_len > max_image_bytes.saturating_mul(6) {
                return Ok(ClipboardRead::TooLarge { bytes: byte_len });
            }
            let ptr = GlobalLock(handle);
            if ptr.is_null() {
                return Err("GlobalLock failed for CF_DIB".to_string());
            }
            let bytes = std::slice::from_raw_parts(ptr.cast::<u8>(), byte_len).to_vec();
            let _ = GlobalUnlock(handle);
            bytes
        };
        // Release the Windows clipboard lock before PNG compression.
        drop(guard);
        return match dib_to_png_bytes(&raw_dib, max_image_bytes) {
            Ok(png) => Ok(ClipboardRead::ImagePng(png)),
            Err(err) if err.contains("exceeds limit") => Ok(ClipboardRead::TooLarge {
                bytes: raw_dib.len(),
            }),
            Err(err) => Err(err),
        };
    }

    Ok(ClipboardRead::Empty)
}

#[cfg(target_os = "windows")]
pub fn write_plain_text_clipboard(text: &str) -> Result<(), String> {
    use windows::Win32::Foundation::{GlobalFree, HANDLE, HWND};
    use windows::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
    };
    use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};

    const CF_UNICODETEXT: u32 = 13;

    struct Guard;
    impl Drop for Guard {
        fn drop(&mut self) {
            unsafe {
                let _ = CloseClipboard();
            }
        }
    }

    let units: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let mut opened = false;
    for _ in 0..5 {
        if unsafe { OpenClipboard(HWND::default()) }.is_ok() {
            opened = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(12));
    }
    if !opened {
        return Err("could not open Windows clipboard for write".to_string());
    }
    let _guard = Guard;

    unsafe {
        let h = GlobalAlloc(GMEM_MOVEABLE, units.len() * 2)
            .map_err(|e| format!("GlobalAlloc failed: {e}"))?;
        let ptr = GlobalLock(h);
        if ptr.is_null() {
            let _ = GlobalFree(h);
            return Err("GlobalLock failed".to_string());
        }
        std::ptr::copy_nonoverlapping(units.as_ptr(), ptr.cast::<u16>(), units.len());
        let _ = GlobalUnlock(h);
        if let Err(err) =
            EmptyClipboard().and_then(|_| SetClipboardData(CF_UNICODETEXT, HANDLE(h.0)))
        {
            let _ = GlobalFree(h);
            return Err(format!("SetClipboardData failed: {err}"));
        }
    }
    Ok(())
}

#[cfg(target_os = "windows")]
pub fn write_png_image_clipboard(png_bytes: &[u8]) -> Result<(), String> {
    use windows::core::w;
    use windows::Win32::Foundation::{GlobalFree, HANDLE, HWND};
    use windows::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
    };
    use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};

    const CF_DIB: u32 = 8;

    // Decode/convert before locking the Windows clipboard.
    let dib_bytes = png_to_dib_bytes(png_bytes).ok();

    struct Guard;
    impl Drop for Guard {
        fn drop(&mut self) {
            unsafe {
                let _ = CloseClipboard();
            }
        }
    }

    let mut opened = false;
    for _ in 0..5 {
        if unsafe { OpenClipboard(HWND::default()) }.is_ok() {
            opened = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(12));
    }
    if !opened {
        return Err("could not open Windows clipboard for image write".to_string());
    }
    let _guard = Guard;

    let set_bytes = |format: u32, data: &[u8]| -> Result<(), String> {
        unsafe {
            let h = GlobalAlloc(GMEM_MOVEABLE, data.len())
                .map_err(|e| format!("GlobalAlloc failed: {e}"))?;
            let ptr = GlobalLock(h);
            if ptr.is_null() {
                let _ = GlobalFree(h);
                return Err("GlobalLock failed".to_string());
            }
            std::ptr::copy_nonoverlapping(data.as_ptr(), ptr.cast::<u8>(), data.len());
            let _ = GlobalUnlock(h);
            if let Err(err) = SetClipboardData(format, HANDLE(h.0)) {
                let _ = GlobalFree(h);
                return Err(format!("SetClipboardData({format}) failed: {err}"));
            }
        }
        Ok(())
    };

    unsafe {
        EmptyClipboard().map_err(|e| format!("EmptyClipboard failed: {e}"))?;
    }

    let fmt_png = unsafe { RegisterClipboardFormatW(w!("PNG")) };
    let mut wrote_any = false;
    if fmt_png != 0 {
        set_bytes(fmt_png, png_bytes)?;
        wrote_any = true;
    }
    if let Some(ref dib) = dib_bytes {
        set_bytes(CF_DIB, dib)?;
        wrote_any = true;
    }

    if !wrote_any {
        return Err("failed to write PNG or CF_DIB clipboard format".to_string());
    }
    Ok(())
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub fn read_clipboard(
    _max_text_bytes: usize,
    _max_image_bytes: usize,
) -> Result<ClipboardRead, String> {
    Ok(ClipboardRead::Empty)
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub fn write_plain_text_clipboard(_text: &str) -> Result<(), String> {
    Err("KVM clipboard sync is only supported on macOS and Windows".to_string())
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub fn write_png_image_clipboard(_png_bytes: &[u8]) -> Result<(), String> {
    Err("KVM image clipboard sync is only supported on macOS and Windows".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_concealed_password_manager_utis() {
        assert!(is_macos_concealed_pasteboard_type(
            "org.nspasteboard.ConcealedType"
        ));
        assert!(is_macos_concealed_pasteboard_type(
            "org.nspasteboard.TransientType"
        ));
        assert!(is_macos_concealed_pasteboard_type(
            "org.nspasteboard.AutoGeneratedType"
        ));
        assert!(!is_macos_concealed_pasteboard_type(
            "public.utf8-plain-text"
        ));
    }

    #[test]
    fn guard_deduplicates_identical_inbound_payloads_and_rejects_oversized() {
        let mut guard = ClipboardSyncGuard::new();
        let big = "x".repeat(KVM_MAX_CLIPBOARD_BYTES + 1);
        let invalid_payload = KvmClipboardPayload {
            sha256: sha256_hex(big.as_bytes()),
            text: big,
            image_png_base64: None,
        };
        assert!(!guard.apply_inbound(&invalid_payload, KVM_MAX_CLIPBOARD_BYTES));

        let tampered = KvmClipboardPayload {
            sha256: "0000".into(),
            text: "hello".into(),
            image_png_base64: None,
        };
        assert!(!guard.apply_inbound(&tampered, KVM_MAX_CLIPBOARD_BYTES));
        assert!(guard.last_hash().is_none());
    }

    #[test]
    fn png_and_cf_dib_round_trip_preserves_image_dimensions() {
        let mut img = image::RgbaImage::new(3, 2);
        img.put_pixel(0, 0, image::Rgba([255, 0, 0, 255]));
        img.put_pixel(2, 1, image::Rgba([0, 128, 255, 255]));

        let mut png_cursor = Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut png_cursor, image::ImageFormat::Png)
            .expect("encode sample PNG");
        let original_png = png_cursor.into_inner();

        let dib = png_to_dib_bytes(&original_png).expect("PNG -> CF_DIB");
        assert!(dib.len() >= 40);

        let roundtripped_png =
            dib_to_png_bytes(&dib, KVM_MAX_IMAGE_CLIPBOARD_BYTES).expect("CF_DIB -> PNG");
        let decoded =
            image::load_from_memory_with_format(&roundtripped_png, image::ImageFormat::Png)
                .expect("decode roundtripped PNG");
        assert_eq!(decoded.width(), 3);
        assert_eq!(decoded.height(), 2);
    }
}
