#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
fn clipboard_image_extension(mime_type: Option<&str>) -> &'static str {
    match mime_type.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
        Some("image/jpeg" | "image/jpg") => "jpg",
        Some("image/webp") => "webp",
        Some("image/gif") => "gif",
        _ => "png",
    }
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
pub(crate) fn write_staged_clipboard_image(
    base_temp_dir: &std::path::Path,
    bytes: &[u8],
    mime_type: Option<&str>,
) -> Result<std::path::PathBuf, String> {
    const MAX_CLIPBOARD_IMAGE_BYTES: usize = 20 * 1024 * 1024;
    if bytes.is_empty() {
        return Err("Clipboard image is empty".to_string());
    }
    if bytes.len() > MAX_CLIPBOARD_IMAGE_BYTES {
        return Err("Clipboard image exceeds 20 MB limit".to_string());
    }
    let ext = clipboard_image_extension(mime_type);
    let dir = base_temp_dir.join(format!(
        "{}clip-{}",
        engine::storage::SEND_DIR_PREFIX,
        uuid::Uuid::new_v4().simple()
    ));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let file_path = dir.join(format!("clipboard-image.{ext}"));
    std::fs::write(&file_path, bytes).map_err(|e| e.to_string())?;
    Ok(file_path)
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
#[tauri::command]
pub async fn stage_clipboard_image(
    bytes: Vec<u8>,
    mime_type: Option<String>,
) -> Result<String, String> {
    let file_path =
        write_staged_clipboard_image(&engine::storage::temp_dir(), &bytes, mime_type.as_deref())?;
    Ok(file_path.to_string_lossy().into_owned())
}
