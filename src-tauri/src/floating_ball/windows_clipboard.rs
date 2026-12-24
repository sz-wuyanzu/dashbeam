//! Read Explorer file lists, screenshots and text without activating a webview.
use super::FloatingClipboardPayload as Payload;
use image::{codecs::bmp::BmpDecoder, DynamicImage, ImageDecoder, ImageFormat};
use std::io::Cursor;
use windows::core::w;
use windows::Win32::{
    Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND},
    System::{DataExchange::*, Memory::*},
    UI::Shell::{DragQueryFileW, HDROP},
};

const CF_HDROP: u32 = 15;
const CF_UNICODETEXT: u32 = 13;
const CF_DIBV5: u32 = 17;
const CF_DIB: u32 = 8;
const MAX_IMAGE_BYTES: usize = 20 * 1024 * 1024;
struct Clipboard;
impl Clipboard {
    fn open(hwnd: HWND) -> anyhow::Result<Self> {
        unsafe { OpenClipboard(hwnd)? };
        Ok(Self)
    }
}
impl Drop for Clipboard {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseClipboard();
        }
    }
}

impl Clipboard {
    fn bytes(&self, format: u32, limit: usize) -> anyhow::Result<Vec<u8>> {
        unsafe {
            let h = HGLOBAL(GetClipboardData(format)?.0);
            let len = GlobalSize(h);
            anyhow::ensure!(
                len > 0 && len <= limit,
                "Unsupported clipboard payload size"
            );
            let ptr = GlobalLock(h);
            anyhow::ensure!(!ptr.is_null(), "Could not read clipboard");
            let bytes = std::slice::from_raw_parts(ptr.cast::<u8>(), len).to_vec();
            let _ = GlobalUnlock(h);
            Ok(bytes)
        }
    }
}

pub(super) fn read(plain_text_only: bool) -> anyhow::Result<Payload> {
    let clipboard = Clipboard::open(HWND::default())?;
    let available = |f| unsafe { f != 0 && IsClipboardFormatAvailable(f).is_ok() };
    let read_dword = |f| {
        if !available(f) {
            return None;
        }
        let bytes = clipboard.bytes(f, 64).ok()?;
        (bytes.len() >= 4).then(|| u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    };
    // Skip password manager / concealed clipboard entries per Windows privacy conventions.
    let fmt_exclude =
        unsafe { RegisterClipboardFormatW(w!("ExcludeClipboardContentFromMonitorProcessing")) };
    if available(fmt_exclude) {
        return Ok(Payload::Empty);
    }
    let fmt_history = unsafe { RegisterClipboardFormatW(w!("CanIncludeInClipboardHistory")) };
    if read_dword(fmt_history) == Some(0) {
        return Ok(Payload::Empty);
    }
    let fmt_cloud = unsafe { RegisterClipboardFormatW(w!("CanUploadToCloudClipboard")) };
    if read_dword(fmt_cloud) == Some(0) {
        return Ok(Payload::Empty);
    }
    if !plain_text_only && available(CF_HDROP) {
        let mut paths = Vec::new();
        unsafe {
            let h = HDROP(GetClipboardData(CF_HDROP)?.0);
            let count = DragQueryFileW(h, u32::MAX, None);
            for i in 0..count {
                let mut buf = vec![0; DragQueryFileW(h, i, None) as usize + 1];
                let len = DragQueryFileW(h, i, Some(&mut buf)) as usize;
                anyhow::ensure!(len > 0, "Could not read a path from the clipboard");
                paths.push(String::from_utf16(&buf[..len])?);
            }
        }
        return Ok(Payload::Files { paths });
    }
    let png = unsafe { RegisterClipboardFormatW(w!("PNG")) };
    if !plain_text_only {
        if let Some(f) = [png, CF_DIBV5, CF_DIB].into_iter().find(|f| available(*f)) {
            let data = clipboard.bytes(
                f,
                if f == png {
                    MAX_IMAGE_BYTES
                } else {
                    64 * 1024 * 1024
                },
            )?;
            drop(clipboard); // Release before decoding or doing disk I/O.
            let bytes = if f == png {
                data
            } else {
                let decoder = BmpDecoder::new_without_file_header(Cursor::new(data))?;
                anyhow::ensure!(
                    decoder.total_bytes() <= 64 * 1024 * 1024,
                    "Clipboard image too large"
                );
                let mut out = Cursor::new(Vec::new());
                DynamicImage::from_decoder(decoder)?.write_to(&mut out, ImageFormat::Png)?;
                out.into_inner()
            };
            let path = crate::commands::write_staged_clipboard_image(
                &engine::storage::temp_dir(),
                &bytes,
                Some("image/png"),
            )
            .map_err(anyhow::Error::msg)?;
            return Ok(Payload::Image {
                path: path.to_string_lossy().into_owned(),
            });
        }
    }
    if available(CF_UNICODETEXT) {
        let bytes = clipboard.bytes(CF_UNICODETEXT, 1024 * 1024)?;
        let units: Vec<_> = bytes
            .chunks_exact(2)
            .map(|u| u16::from_le_bytes([u[0], u[1]]))
            .take_while(|u| *u != 0)
            .collect();
        return Ok(Payload::Text {
            text: String::from_utf16(&units)?,
        });
    }
    Ok(Payload::Empty)
}

pub(super) fn write_text(hwnd: HWND, text: &str) -> anyhow::Result<()> {
    let units: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let _clipboard = Clipboard::open(hwnd)?;
    unsafe {
        let h = GlobalAlloc(GMEM_MOVEABLE, units.len() * 2)?;
        let ptr = GlobalLock(h);
        if ptr.is_null() {
            let _ = GlobalFree(h);
            anyhow::bail!("Could not allocate clipboard text");
        }
        std::ptr::copy_nonoverlapping(units.as_ptr(), ptr.cast::<u16>(), units.len());
        let _ = GlobalUnlock(h);
        if let Err(error) =
            EmptyClipboard().and_then(|_| SetClipboardData(CF_UNICODETEXT, HANDLE(h.0)))
        {
            let _ = GlobalFree(h);
            return Err(error.into());
        }
        // The clipboard owns h after SetClipboardData succeeds.
    }
    Ok(())
}
