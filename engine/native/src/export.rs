//! Native filesystem export: iroh-blobs collection → directory on disk.

use iroh_blobs::{
    api::{
        blobs::{ExportMode, ExportOptions, ExportProgressItem},
        Store,
    },
    format::collection::Collection,
};
use n0_future::StreamExt;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportConflict {
    pub original: String,
    pub resolved: String,
}

#[derive(Debug, Default)]
pub struct ExportSummary {
    pub conflicts: Vec<ExportConflict>,
    pub saved_paths: Vec<PathBuf>,
}

/// Export a collection into `output_dir`, resolving filename conflicts when needed.
///
/// `ExportMode::TryReference` moves each blob out of the store instead of
/// copying it. Only ask for it when the store is on the destination's volume:
/// it is then a rename, so the payload never exists twice.
pub async fn export_to_directory(
    db: &Store,
    collection: Collection,
    output_dir: &Path,
    mode: ExportMode,
) -> anyhow::Result<ExportSummary> {
    let mut conflicts = Vec::new();
    let mut saved_paths = Vec::new();
    let mut empty_dirs_manifest_hash = None;
    let mut regular_entries = Vec::new();

    for (name, hash) in collection.iter() {
        if name == protocol::EMPTY_DIRS_MANIFEST_NAME {
            empty_dirs_manifest_hash = Some(*hash);
            continue;
        }
        regular_entries.push((name.as_str(), *hash));
    }
    let has_regular_files = !regular_entries.is_empty();

    for (name, hash) in regular_entries {
        let desired_target = get_export_path(output_dir, name)?;
        let target = if desired_target.exists() {
            let resolved = resolve_conflict_path(&desired_target)?;
            conflicts.push(ExportConflict {
                original: desired_target.to_string_lossy().to_string(),
                resolved: resolved.to_string_lossy().to_string(),
            });
            resolved
        } else {
            desired_target
        };

        if let Some(parent) = target.parent() {
            tokio::fs::create_dir_all(parent).await.map_err(|e| {
                anyhow::anyhow!("failed creating export parent {}: {}", parent.display(), e)
            })?;
        }

        if mode == ExportMode::TryReference {
            match export_blob(db, hash, &target, mode).await {
                Ok(()) => {
                    saved_paths.push(target);
                    continue;
                }
                // A failed move leaves the blob in the store (e.g. the target
                // sits behind a mount point), so a plain copy can still succeed.
                Err(cause) => {
                    tracing::warn!("could not move {name} into place, copying: {cause}")
                }
            }
        }
        export_blob(db, hash, &target, ExportMode::Copy)
            .await
            .map_err(|cause| anyhow::anyhow!("error exporting {}: {}", name, cause))?;
        saved_paths.push(target);
    }

    if let Some(manifest_hash) = empty_dirs_manifest_hash {
        let bytes = db
            .blobs()
            .get_bytes(manifest_hash)
            .await
            .map_err(|e| anyhow::anyhow!("error reading empty dirs manifest: {e}"))?;
        let empty_dirs: Vec<String> = serde_json::from_slice(&bytes)
            .map_err(|e| anyhow::anyhow!("invalid empty dirs manifest: {e}"))?;
        let mut resolved_tops: std::collections::HashMap<String, PathBuf> =
            std::collections::HashMap::new();

        for dir_rel in empty_dirs {
            let desired_dir = get_export_path(output_dir, &dir_rel)?;
            let target = if !has_regular_files {
                let mut parts = dir_rel.split('/');
                let top = parts.next().unwrap_or("");
                let top_target = if let Some(mapped) = resolved_tops.get(top) {
                    mapped.clone()
                } else {
                    let top_desired = get_export_path(output_dir, top)?;
                    let resolved_top = if top_desired.exists() {
                        let resolved = resolve_conflict_path(&top_desired)?;
                        conflicts.push(ExportConflict {
                            original: top_desired.to_string_lossy().to_string(),
                            resolved: resolved.to_string_lossy().to_string(),
                        });
                        resolved
                    } else {
                        top_desired
                    };
                    resolved_tops.insert(top.to_string(), resolved_top.clone());
                    resolved_top
                };
                let mut full = top_target;
                for rest in parts {
                    validate_path_component(rest)?;
                    full.push(rest);
                }
                full
            } else if desired_dir.is_file() {
                let resolved = resolve_conflict_path(&desired_dir)?;
                conflicts.push(ExportConflict {
                    original: desired_dir.to_string_lossy().to_string(),
                    resolved: resolved.to_string_lossy().to_string(),
                });
                resolved
            } else {
                desired_dir
            };

            tokio::fs::create_dir_all(&target).await.map_err(|e| {
                anyhow::anyhow!("failed creating empty dir {}: {}", target.display(), e)
            })?;
            saved_paths.push(target);
        }
    }

    Ok(ExportSummary {
        conflicts,
        saved_paths,
    })
}

async fn export_blob(
    db: &Store,
    hash: iroh_blobs::Hash,
    target: &Path,
    mode: ExportMode,
) -> Result<(), String> {
    let mut stream = db
        .export_with_opts(ExportOptions {
            hash,
            target: target.to_path_buf(),
            mode,
        })
        .stream()
        .await;

    // Only `Done` proves the file was written: a stream that just ends means
    // the export task died, and the caller deletes the store on success.
    while let Some(item) = stream.next().await {
        match item {
            ExportProgressItem::Done => return Ok(()),
            ExportProgressItem::Error(cause) => return Err(cause.to_string()),
            _ => {}
        }
    }
    Err("export ended before it completed".to_string())
}

fn resolve_conflict_path(path: &Path) -> anyhow::Result<PathBuf> {
    let parent = path
        .parent()
        .ok_or_else(|| anyhow::anyhow!("path has no parent: {}", path.display()))?;

    let file_name = path
        .file_name()
        .and_then(|x| x.to_str())
        .ok_or_else(|| anyhow::anyhow!("invalid filename: {}", path.display()))?;

    let stem = path
        .file_stem()
        .and_then(|x| x.to_str())
        .ok_or_else(|| anyhow::anyhow!("invalid file stem: {}", path.display()))?;

    let is_dir = path.is_dir();
    let extension = if is_dir {
        None
    } else {
        path.extension().and_then(|x| x.to_str())
    };

    for index in 1..10_000u32 {
        let candidate_name = if let Some(ext) = extension {
            format!("{} ({}).{}", stem, index, ext)
        } else {
            format!("{} ({})", file_name, index)
        };
        let candidate = parent.join(candidate_name);
        if !candidate.exists() {
            return Ok(candidate);
        }
    }

    anyhow::bail!("too many filename conflicts for {}", path.display())
}

fn get_export_path(root: &Path, name: &str) -> anyhow::Result<PathBuf> {
    let parts = name.split('/');
    let mut path = root.to_path_buf();
    for part in parts {
        validate_path_component(part)?;
        path.push(part);
    }
    Ok(path)
}

fn validate_path_component(component: &str) -> anyhow::Result<()> {
    anyhow::ensure!(!component.is_empty(), "empty path component");
    anyhow::ensure!(!component.contains('/'), "contains /");
    anyhow::ensure!(!component.contains('\\'), "contains \\");
    anyhow::ensure!(!component.contains(':'), "contains colon");
    anyhow::ensure!(component != "..", "parent directory traversal");
    anyhow::ensure!(component != ".", "current directory reference");
    anyhow::ensure!(!component.contains('\0'), "contains null byte");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_rejects_empty() {
        assert!(validate_path_component("").is_err());
    }

    #[test]
    fn validate_rejects_slash() {
        assert!(validate_path_component("a/b").is_err());
    }

    #[test]
    fn validate_rejects_backslash() {
        assert!(validate_path_component("a\\b").is_err());
    }

    #[test]
    fn validate_rejects_parent_traversal() {
        assert!(validate_path_component("..").is_err());
    }

    #[test]
    fn validate_rejects_dot() {
        assert!(validate_path_component(".").is_err());
    }

    #[test]
    fn validate_rejects_null_byte() {
        assert!(validate_path_component("a\0b").is_err());
    }

    #[test]
    fn validate_rejects_colon() {
        assert!(validate_path_component("C:foo").is_err());
    }

    #[test]
    fn validate_accepts_normal() {
        assert!(validate_path_component("file.txt").is_ok());
        assert!(validate_path_component("my-file_v2.tar.gz").is_ok());
    }

    #[test]
    fn get_export_path_blocks_drive_prefix() {
        let root = Path::new("/tmp/test");
        assert!(get_export_path(root, "C:foo").is_err());
    }

    #[test]
    fn get_export_path_blocks_traversal() {
        let root = Path::new("/tmp/test");
        assert!(get_export_path(root, "../etc/passwd").is_err());
        assert!(get_export_path(root, "subdir/../../etc/passwd").is_err());
    }

    #[test]
    fn get_export_path_blocks_backslash() {
        assert!(get_export_path(Path::new("/tmp/test"), "file\\name").is_err());
    }

    #[test]
    fn get_export_path_allows_normal() {
        let p = get_export_path(Path::new("/tmp/test"), "subdir/file.txt").unwrap();
        assert_eq!(p, PathBuf::from("/tmp/test/subdir/file.txt"));
    }

    #[tokio::test]
    async fn import_and_export_empty_and_mixed_directories() {
        use tempfile::TempDir;

        let src = TempDir::new().unwrap();
        let empty_root = src.path().join("EmptyOnly");
        std::fs::create_dir_all(&empty_root).unwrap();

        let mixed_root = src.path().join("MixedProject");
        std::fs::create_dir_all(mixed_root.join("src")).unwrap();
        std::fs::create_dir_all(mixed_root.join("empty_sub/nested_empty")).unwrap();
        std::fs::write(mixed_root.join("src/main.rs"), b"fn main() {}").unwrap();

        let store_dir = TempDir::new().unwrap();
        let store = crate::storage::create_send_store(store_dir.path())
            .await
            .unwrap();

        // 1. Pure empty directory roundtrip + conflict check.
        let (_tag1, size1, col1) =
            crate::import::import_paths(vec![empty_root.clone()], &store)
                .await
                .unwrap();
        assert_eq!(size1, 0);

        let out1 = TempDir::new().unwrap();
        let sum1 = export_to_directory(&store, col1.clone(), out1.path(), ExportMode::Copy)
            .await
            .unwrap();
        assert!(out1.path().join("EmptyOnly").is_dir());
        assert!(!out1
            .path()
            .join(protocol::EMPTY_DIRS_MANIFEST_NAME)
            .exists());
        assert!(sum1.conflicts.is_empty());
        assert_eq!(sum1.saved_paths, vec![out1.path().join("EmptyOnly")]);

        let sum1_conflict = export_to_directory(&store, col1, out1.path(), ExportMode::Copy)
            .await
            .unwrap();
        assert!(out1.path().join("EmptyOnly (1)").is_dir());
        assert_eq!(sum1_conflict.conflicts.len(), 1);

        // 2. Mixed folder with file + nested empty directory.
        let (_tag2, size2, col2) =
            crate::import::import_paths(vec![mixed_root], &store)
                .await
                .unwrap();
        assert_eq!(size2, b"fn main() {}".len() as u64);

        let out2 = TempDir::new().unwrap();
        let sum2 = export_to_directory(&store, col2, out2.path(), ExportMode::Copy)
            .await
            .unwrap();
        assert!(out2.path().join("MixedProject/src/main.rs").is_file());
        assert!(out2
            .path()
            .join("MixedProject/empty_sub/nested_empty")
            .is_dir());
        assert!(!out2
            .path()
            .join(protocol::EMPTY_DIRS_MANIFEST_NAME)
            .exists());
        assert!(sum2.conflicts.is_empty());

        store.shutdown().await.unwrap();
    }
}
