use super::{common_existing_target, get_total_size};
use crate::state::AppStateMutex;
use engine::{StagedStores, TransferHistoryStore, TransferRecord};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tauri::State;

/// Live report on a record's partial-receive store.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TransferTempData {
    pub exists: bool,
    pub size_bytes: u64,
}

#[tauri::command]
pub async fn list_transfer_history(
    history: State<'_, Arc<TransferHistoryStore>>,
) -> Result<Vec<TransferRecord>, String> {
    history.list().map_err(|e| e.to_string())
}

fn is_active_receive_record(record: &TransferRecord, active_hash: Option<&str>) -> bool {
    match (record.blob_hash.as_deref(), active_hash) {
        (Some(record_hash), Some(active)) => record_hash == active,
        _ => false,
    }
}

/// Removes one row and the partial store it pointed at — the row is the only
/// pointer to that disk space, so dropping it alone strands the bytes. Skips
/// reclaiming if that hash is actively downloading right now.
#[tauri::command]
pub async fn delete_transfer_record(
    id: String,
    history: State<'_, Arc<TransferHistoryStore>>,
    staged: State<'_, Arc<StagedStores>>,
    state: State<'_, AppStateMutex>,
) -> Result<(), String> {
    let active_hash = state.lock().await.current_receive_hash.clone();
    let removed = history.delete(&id).map_err(|e| e.to_string())?;
    if let Some(record) = removed {
        if !is_active_receive_record(&record, active_hash.as_deref()) {
            engine::reclaim_partial(&record, &engine::storage::temp_dir(), &staged);
        }
    }
    Ok(())
}

fn resolve_open_target(save_path: &str, file_names: &[String]) -> Option<PathBuf> {
    let base = PathBuf::from(save_path.trim());
    if base.as_os_str().is_empty() {
        return None;
    }

    let existing: Vec<PathBuf> = file_names
        .iter()
        // A recorded name is a relative path under the destination. Anything
        // absolute or climbing out of it did not come from this transfer, and
        // would drag the common ancestor below `base`.
        .filter(|name| {
            let name = Path::new(name.as_str());
            name.is_relative()
                && name
                    .components()
                    .all(|part| !matches!(part, std::path::Component::ParentDir))
        })
        .map(|name| base.join(name))
        .filter(|path| path.exists())
        .collect();

    if existing.is_empty() && file_names.is_empty() {
        return base.exists().then_some(base);
    }
    common_existing_target(&existing, Some(&base))
}

/// Resolves what a history row's "Open" should reveal. `None` means the files
/// are gone — the UI says so rather than opening an empty folder.
#[tauri::command]
pub async fn transfer_open_target(
    id: String,
    history: State<'_, Arc<TransferHistoryStore>>,
) -> Result<Option<String>, String> {
    let record = history
        .list()
        .map_err(|e| e.to_string())?
        .into_iter()
        .find(|record| record.id == id);

    let Some(record) = record else {
        return Ok(None);
    };
    let Some(save_path) = record.save_path.as_deref() else {
        return Ok(None);
    };

    Ok(resolve_open_target(save_path, &record.file_names)
        .map(|path| path.to_string_lossy().to_string()))
}

#[tauri::command]
pub async fn clear_transfer_history(
    history: State<'_, Arc<TransferHistoryStore>>,
    staged: State<'_, Arc<StagedStores>>,
    state: State<'_, AppStateMutex>,
) -> Result<(), String> {
    let active_hash = state.lock().await.current_receive_hash.clone();
    let removed = history.clear().map_err(|e| e.to_string())?;
    let temp_dir = engine::storage::temp_dir();
    for record in &removed {
        if !is_active_receive_record(record, active_hash.as_deref()) {
            engine::reclaim_partial(record, &temp_dir, &staged);
        }
    }
    Ok(())
}

/// Walks the record's partial store rather than trusting the record: the
/// directory can be removed by the OS, by the launch sweep, or by hand. Only a
/// store still on disk with bytes in it is worth offering to free.
fn stat_partial_store(
    raw_path: Option<&str>,
    temp_dir: &Path,
    staged: &StagedStores,
) -> TransferTempData {
    let nothing = TransferTempData {
        exists: false,
        size_bytes: 0,
    };
    let Some(path) = raw_path.map(PathBuf::from) else {
        return nothing;
    };
    if !path.is_dir() || !engine::is_reclaimable_partial(&path, temp_dir, staged) {
        return nothing;
    }
    let size_bytes = get_total_size(&path).unwrap_or(0);

    TransferTempData {
        exists: size_bytes > 0,
        size_bytes,
    }
}

#[tauri::command]
pub async fn get_transfer_temp_data(
    id: String,
    history: State<'_, Arc<TransferHistoryStore>>,
    staged: State<'_, Arc<StagedStores>>,
) -> Result<TransferTempData, String> {
    let raw_path = history
        .list()
        .map_err(|e| e.to_string())?
        .into_iter()
        .find(|r| r.id == id)
        .and_then(|r| r.resumable_store_path);

    let staged = staged.inner().clone();
    tokio::task::spawn_blocking(move || {
        stat_partial_store(raw_path.as_deref(), &engine::storage::temp_dir(), &staged)
    })
    .await
    .map_err(|e| format!("Task join error: {}", e))
}

/// Frees a record's partial store without removing the row.
#[tauri::command]
pub async fn clear_transfer_temp_data(
    id: String,
    history: State<'_, Arc<TransferHistoryStore>>,
    staged: State<'_, Arc<StagedStores>>,
    state: State<'_, AppStateMutex>,
) -> Result<(), String> {
    let record = history
        .list()
        .map_err(|e| e.to_string())?
        .into_iter()
        .find(|r| r.id == id)
        .ok_or_else(|| "Transfer not found".to_string())?;

    // Deleting the store a running download is writing into would corrupt it.
    if let Some(active) = state.lock().await.current_receive_hash.as_deref() {
        if record.blob_hash.as_deref() == Some(active) {
            return Err("That transfer is downloading right now.".to_string());
        }
    }

    engine::reclaim_partial(&record, &engine::storage::temp_dir(), &staged);
    history
        .update(&id, |r| r.resumable_store_path = None)
        .map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    #[test]
    fn a_single_received_file_opens_the_file_itself() {
        let dir = tempfile::TempDir::new().expect("tempdir");
        fs::write(dir.path().join("photo.jpg"), b"x").expect("write");

        assert_eq!(
            resolve_open_target(&dir.path().to_string_lossy(), &["photo.jpg".to_string()],),
            Some(dir.path().join("photo.jpg"))
        );
    }

    #[test]
    fn a_received_folder_opens_the_folder_not_the_download_dir() {
        let dir = tempfile::TempDir::new().expect("tempdir");
        fs::create_dir(dir.path().join("Photos")).expect("mkdir");
        fs::write(dir.path().join("Photos/a.jpg"), b"x").expect("write");
        fs::write(dir.path().join("Photos/b.jpg"), b"x").expect("write");

        assert_eq!(
            resolve_open_target(
                &dir.path().to_string_lossy(),
                &["Photos/a.jpg".to_string(), "Photos/b.jpg".to_string()],
            ),
            Some(dir.path().join("Photos")),
            "the transfer's own folder is a better answer than everything around it"
        );
    }

    #[test]
    fn loose_files_open_the_directory_that_holds_them() {
        let dir = tempfile::TempDir::new().expect("tempdir");
        fs::write(dir.path().join("a.txt"), b"x").expect("write");
        fs::write(dir.path().join("b.txt"), b"x").expect("write");

        assert_eq!(
            resolve_open_target(
                &dir.path().to_string_lossy(),
                &["a.txt".to_string(), "b.txt".to_string()],
            ),
            Some(dir.path().to_path_buf())
        );
    }

    #[test]
    fn a_file_deleted_after_the_transfer_has_nothing_to_open() {
        let dir = tempfile::TempDir::new().expect("tempdir");

        assert_eq!(
            resolve_open_target(&dir.path().to_string_lossy(), &["gone.jpg".to_string()],),
            None,
            "the folder surviving is not the same as the files surviving"
        );
    }

    #[test]
    fn a_partly_deleted_transfer_still_opens_what_is_left() {
        let dir = tempfile::TempDir::new().expect("tempdir");
        fs::write(dir.path().join("kept.txt"), b"x").expect("write");

        assert_eq!(
            resolve_open_target(
                &dir.path().to_string_lossy(),
                &["kept.txt".to_string(), "gone.txt".to_string()],
            ),
            Some(dir.path().join("kept.txt"))
        );
    }

    #[test]
    fn a_row_without_file_names_falls_back_to_its_folder() {
        let dir = tempfile::TempDir::new().expect("tempdir");

        assert_eq!(
            resolve_open_target(&dir.path().to_string_lossy(), &[]),
            Some(dir.path().to_path_buf())
        );
    }

    fn partial_store_path(root: &Path, hash: &str) -> PathBuf {
        root.join(format!("{}{hash}", engine::storage::RECV_DIR_PREFIX))
    }

    #[test]
    fn a_partial_store_the_launch_sweep_removed_has_nothing_to_free() {
        let temp = tempfile::TempDir::new().expect("tempdir");
        let gone = partial_store_path(temp.path(), &"a".repeat(64));

        let staged = StagedStores::new(temp.path());

        let stats = stat_partial_store(Some(&gone.to_string_lossy()), temp.path(), &staged);

        assert!(!stats.exists, "a store that is gone cannot be freed");
        assert_eq!(stats.size_bytes, 0);
    }

    #[test]
    fn an_empty_partial_store_has_nothing_to_free() {
        let temp = tempfile::TempDir::new().expect("tempdir");
        let empty = partial_store_path(temp.path(), &"b".repeat(64));
        fs::create_dir_all(&empty).expect("mkdir");

        let staged = StagedStores::new(temp.path());

        let stats = stat_partial_store(Some(&empty.to_string_lossy()), temp.path(), &staged);

        assert!(!stats.exists, "0 bytes is never worth offering to free");
    }

    #[test]
    fn a_partial_store_holding_bytes_reports_what_it_would_free() {
        let temp = tempfile::TempDir::new().expect("tempdir");
        let store = partial_store_path(temp.path(), &"c".repeat(64));
        fs::create_dir_all(store.join("data")).expect("mkdir");
        fs::write(store.join("data").join("blob"), b"1234").expect("write");

        let staged = StagedStores::new(temp.path());

        let stats = stat_partial_store(Some(&store.to_string_lossy()), temp.path(), &staged);

        assert!(stats.exists);
        assert_eq!(stats.size_bytes, 4);
    }

    #[test]
    fn a_name_that_escapes_the_destination_is_not_followed() {
        let dir = tempfile::TempDir::new().expect("tempdir");
        let outside = dir.path().join("outside");
        let dest = dir.path().join("dest");
        fs::create_dir_all(&outside).expect("mkdir");
        fs::create_dir_all(&dest).expect("mkdir");
        fs::write(outside.join("secret.txt"), b"x").expect("write");
        fs::write(dest.join("kept.txt"), b"x").expect("write");

        assert_eq!(
            resolve_open_target(
                &dest.to_string_lossy(),
                &["kept.txt".to_string(), "../outside/secret.txt".to_string()],
            ),
            Some(dest.join("kept.txt")),
            "only the name that stays under the destination counts"
        );
    }

    #[test]
    fn a_destination_that_is_gone_opens_nothing() {
        let dir = tempfile::TempDir::new().expect("tempdir");
        let missing = dir.path().join("removed");

        assert_eq!(resolve_open_target(&missing.to_string_lossy(), &[]), None);
        assert_eq!(resolve_open_target("", &["a.txt".to_string()]), None);
    }

    #[test]
    fn active_receive_record_matches_only_current_hash() {
        let mut record = engine::TransferRecord::new(
            engine::TransferDirection::Receive,
            "a.bin".to_string(),
            10,
        );
        record.status = engine::TransferStatus::Cancelled;
        record.save_path = Some("/tmp".to_string());
        record.resumable_store_path = Some("/tmp/.dashbeam-recv-abc".to_string());
        record.blob_hash = Some("hash-active".to_string());
        assert!(super::is_active_receive_record(
            &record,
            Some("hash-active")
        ));
        assert!(!super::is_active_receive_record(
            &record,
            Some("hash-other")
        ));
        assert!(!super::is_active_receive_record(&record, None));
        record.blob_hash = None;
        assert!(!super::is_active_receive_record(
            &record,
            Some("hash-active")
        ));
    }
}
