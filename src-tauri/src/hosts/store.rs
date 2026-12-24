//! Where the hosts feature keeps its data, and how the system file is replaced.
//!
//! Two files are involved:
//!
//! * the app's own list of entries, in the app data directory. It holds the note,
//!   group, and import flags of each entry, which the `hosts` file has no room for.
//! * the system `hosts` file itself, which only ever receives the marked block.
//!
//! Every function here takes the paths explicitly. Production code passes the
//! real locations; tests pass temporary ones, so the system file is never
//! touched by a test.

use super::{
    canonical_host, entries_in_block, entries_in_block_lossy, normalize_entries, parse,
    plan_import, Entry, HostsFile, ValidationError,
};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

/// Name of the app's own entry list, inside the app data directory.
const LIST_FILE: &str = "hosts-entries.json";
/// Backups of the system file are kept in this subdirectory.
const BACKUP_DIR: &str = "hosts-backups";
/// Extension of a backup's copy of the entry list.
const LIST_SIDECAR: &str = "json";
/// How many backups to keep.
const BACKUPS_KEPT: usize = 20;

/// The app's list, as stored on disk.
#[derive(Debug, Default, Clone, serde::Serialize, serde::Deserialize)]
struct SavedList {
    #[serde(default)]
    entries: Vec<Entry>,
    /// Set once existing lines have been moved into the block (or when no
    /// importable user entries existed outside the block).
    #[serde(default)]
    imported: bool,
    /// Unix timestamp in seconds when DashBeam last applied changes.
    #[serde(default)]
    last_applied_at: Option<u64>,
}

/// Metadata for one automatic backup stored on disk.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct BackupInfo {
    pub name: String,
    /// Unix timestamp in seconds.
    pub created_at: u64,
    pub entry_count: usize,
}

/// Paths the feature reads and writes.
#[derive(Debug, Clone)]
pub struct Locations {
    /// Directory for the app's own files.
    pub data_dir: PathBuf,
    /// The system `hosts` file.
    pub hosts_file: PathBuf,
}

impl Locations {
    pub fn list_file(&self) -> PathBuf {
        self.data_dir.join(LIST_FILE)
    }

    pub fn backup_dir(&self) -> PathBuf {
        self.data_dir.join(BACKUP_DIR)
    }
}

/// Serialises short local metadata/backup critical sections. Never held across
/// external or elevated `writer` calls (which may wait on interactive OS auth prompts).
static WRITE_LOCK: Mutex<()> = Mutex::new(());

/// Tracks target hosts file paths that currently have an update in flight so
/// concurrent callers fail fast instead of stalling behind an OS auth dialog.
static IN_FLIGHT_PATHS: OnceLock<Mutex<HashSet<PathBuf>>> = OnceLock::new();

/// Non-blocking RAII guard for an in-flight update targeting a specific hosts file.
/// Always releases on drop, including on early error returns or panics.
struct StoreWriteGuard {
    key: PathBuf,
}

impl StoreWriteGuard {
    fn try_acquire(hosts_file: &Path) -> Result<Self, Error> {
        let key = std::fs::canonicalize(hosts_file).unwrap_or_else(|_| hosts_file.to_path_buf());
        let set = IN_FLIGHT_PATHS.get_or_init(|| Mutex::new(HashSet::new()));
        let mut guard = set.lock().unwrap_or_else(|e| e.into_inner());
        if !guard.insert(key.clone()) {
            return Err(Error::new(
                "A hosts update is already in progress. Try again once it finishes.",
            ));
        }
        Ok(Self { key })
    }
}

impl Drop for StoreWriteGuard {
    fn drop(&mut self) {
        if let Some(set) = IN_FLIGHT_PATHS.get() {
            let mut guard = set.lock().unwrap_or_else(|e| e.into_inner());
            guard.remove(&self.key);
        }
    }
}

/// Removes a temporary file on drop unless disarmed after a successful rename.
struct TempFileGuard {
    path: PathBuf,
    armed: bool,
}

impl TempFileGuard {
    fn new(path: PathBuf) -> Self {
        Self { path, armed: true }
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        if self.armed {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

/// Removes a staged backup on drop unless disarmed after the write succeeds.
struct BackupRollbackGuard {
    staged: PathBuf,
    armed: bool,
}

impl BackupRollbackGuard {
    fn new(staged: PathBuf) -> Self {
        Self {
            staged,
            armed: true,
        }
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for BackupRollbackGuard {
    fn drop(&mut self) {
        if self.armed {
            let _guard = WRITE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
            remove_backup(&self.staged);
        }
    }
}

/// Why an operation failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// The system file could not be written without administrator rights.
    NeedsElevation,
    /// The user cancelled the OS administrator authorization prompt.
    Cancelled,
    /// Hosts management is not supported on the current OS yet.
    Unsupported(String),
    /// Validation failed before touching disk.
    Validation(ValidationError),
    /// Shown to the user as it is.
    Message(String),
}

impl Error {
    pub fn new(text: impl Into<String>) -> Error {
        Error::Message(text.into())
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::NeedsElevation => {
                f.write_str("Writing the hosts file needs administrator rights.")
            }
            Error::Cancelled => f.write_str("Administrator authorization was cancelled."),
            Error::Unsupported(text) => f.write_str(text),
            Error::Validation(v) => match v {
                ValidationError::InvalidAddress(val) => {
                    write!(f, "\"{val}\" is not a valid IP address.")
                }
                ValidationError::ReservedHostname(val) => {
                    write!(
                        f,
                        "\"{val}\" is a reserved system hostname and cannot be managed here."
                    )
                }
                ValidationError::InvalidHostname(val) => {
                    write!(f, "\"{val}\" is not a valid hostname.")
                }
                ValidationError::DuplicateInList(val) => {
                    write!(f, "\"{val}\" is already in the list.")
                }
                ValidationError::DefinedOutsideBlock(val) => write!(
                    f,
                    "\"{val}\" is already defined elsewhere in the hosts file, so it cannot be added here."
                ),
            },
            Error::Message(text) => f.write_str(text),
        }
    }
}

impl From<ValidationError> for Error {
    fn from(e: ValidationError) -> Error {
        Error::Validation(e)
    }
}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Error {
        if e.kind() == std::io::ErrorKind::PermissionDenied {
            return Error::NeedsElevation;
        }
        Error::new(format!("{}: {}", e.kind(), e))
    }
}

/// What the UI needs in order to show the Hosts page.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Snapshot {
    pub supported: bool,
    pub hosts_path: String,
    pub entries: Vec<Entry>,
    /// False until existing lines have been moved into the block.
    pub imported: bool,
    /// Entries that are in the file outside the block and can be safely imported.
    pub pending_import: Vec<Entry>,
    /// Non-system active hostnames currently defined outside the DashBeam block.
    pub outside_hosts: Vec<String>,
    /// Backups on disk, newest first.
    pub backups: Vec<BackupInfo>,
    /// Unix timestamp in seconds when DashBeam last wrote changes.
    pub last_applied_at: Option<u64>,
    /// True when the DashBeam block in the hosts file diverges from the stored list.
    pub external_modified: bool,
    /// Reconciled entries read from the DashBeam block when `external_modified` is true.
    pub file_entries: Vec<Entry>,
}

fn read_list(loc: &Locations) -> Result<SavedList, Error> {
    let raw = match std::fs::read_to_string(loc.list_file()) {
        Ok(raw) => raw,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(SavedList::default()),
        Err(e) => return Err(e.into()),
    };
    serde_json::from_str(&raw).map_err(|e| Error::new(format!("The entry list is damaged: {e}")))
}

fn write_list(loc: &Locations, list: &SavedList) -> Result<(), Error> {
    std::fs::create_dir_all(&loc.data_dir)?;
    let json = serde_json::to_string_pretty(list).map_err(|e| Error::new(e.to_string()))?;
    // Write beside the target and rename, so a failure halfway cannot leave an empty list.
    let tmp = loc
        .data_dir
        .join(format!(".hosts-entries.{}.tmp", uuid::Uuid::new_v4()));
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts.open(&tmp)?;
    let mut guard = TempFileGuard::new(tmp.clone());
    {
        use std::io::Write;
        file.write_all(json.as_bytes())?;
        file.sync_all()?;
    }
    drop(file);
    std::fs::rename(&tmp, loc.list_file())?;
    guard.disarm();
    Ok(())
}

fn read_hosts(loc: &Locations) -> Result<HostsFile, Error> {
    let raw = std::fs::read_to_string(&loc.hosts_file)?;
    Ok(parse(&raw))
}

/// Parse `<secs>` or `<secs>-<tie>` from a backup filename stem.
fn parse_backup_name(name: &str) -> Option<(u64, u64)> {
    let stem = name.strip_suffix(".hosts")?;
    match stem.rsplit_once('-') {
        Some((secs_str, tie_str)) => {
            let secs = secs_str.parse::<u64>().ok()?;
            let tie = tie_str.parse::<u64>().ok()?;
            Some((secs, tie))
        }
        None => {
            let secs = stem.parse::<u64>().ok()?;
            Some((secs, 1))
        }
    }
}

/// List the backups, newest first.
fn list_backups(loc: &Locations) -> Vec<BackupInfo> {
    let Ok(dir) = std::fs::read_dir(loc.backup_dir()) else {
        return Vec::new();
    };
    let mut rows: Vec<(u64, u64, BackupInfo)> = dir
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "hosts"))
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let (secs, tie) = if let Some(parsed) = parse_backup_name(&name) {
                parsed
            } else {
                let modified = e.metadata().ok()?.modified().ok()?;
                let secs = modified
                    .duration_since(std::time::UNIX_EPOCH)
                    .ok()?
                    .as_secs();
                (secs, 1)
            };
            let path = e.path();
            let entry_count = read_sidecar(&path)
                .map(|s| s.entries.len())
                .unwrap_or_else(|_| {
                    std::fs::read_to_string(&path)
                        .map(|t| entries_from_text(&t).len())
                        .unwrap_or(0)
                });
            Some((
                secs,
                tie,
                BackupInfo {
                    name,
                    created_at: secs,
                    entry_count,
                },
            ))
        })
        .collect();
    rows.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then(b.1.cmp(&a.1))
            .then(b.2.name.cmp(&a.2.name))
    });
    rows.into_iter().map(|(_, _, info)| info).collect()
}

/// Stage a backup of the current system file without pruning old backups yet.
///
/// If the subsequent write fails (e.g. cancelled authorization or IO error),
/// call [`remove_backup`] on the returned path so failed saves never accumulate
/// or evict good backups.
fn stage_backup(loc: &Locations, now: u64, list: &SavedList) -> Result<PathBuf, Error> {
    std::fs::create_dir_all(loc.backup_dir())?;
    let name = unused_backup_name(loc, now);
    let hosts_path = loc.backup_dir().join(&name);
    std::fs::copy(&loc.hosts_file, &hosts_path)?;
    // Keep the entry list beside it: notes, groups, and imported flag live only there.
    if let Ok(json) = serde_json::to_string(list) {
        let _ = std::fs::write(sidecar_path(&hosts_path), json);
    }
    Ok(hosts_path)
}

fn remove_backup(hosts_backup: &Path) {
    let _ = std::fs::remove_file(sidecar_path(hosts_backup));
    let _ = std::fs::remove_file(hosts_backup);
}

fn prune_backups(loc: &Locations) {
    for old in list_backups(loc).into_iter().skip(BACKUPS_KEPT) {
        remove_backup(&loc.backup_dir().join(old.name));
    }
}

/// The entry list that was saved together with a backup of the hosts file.
fn sidecar_path(hosts_backup: &Path) -> PathBuf {
    hosts_backup.with_extension(LIST_SIDECAR)
}

/// A backup name nobody has used yet: `<seconds>.hosts`, with `-2`, `-3`, … added
/// when several backups are taken within one second.
fn unused_backup_name(loc: &Locations, now: u64) -> String {
    let mut name = format!("{now}.hosts");
    let mut attempt = 1;
    while loc.backup_dir().join(&name).exists() {
        attempt += 1;
        name = format!("{now}-{attempt}.hosts");
    }
    name
}

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Compare the DashBeam block currently on disk against the stored list.
///
/// `render_block` always places enabled entries before disabled entries, so we
/// compare in rendered order to avoid false positives when a user interleaves
/// enabled and disabled rows in the table.
fn detect_external_change(hosts: &HostsFile, stored: &[Entry]) -> (bool, Vec<Entry>) {
    if !hosts.has_block() {
        return (!stored.is_empty(), Vec::new());
    }

    let expected: Vec<(String, String, bool)> = stored
        .iter()
        .filter(|e| e.enabled)
        .chain(stored.iter().filter(|e| !e.enabled))
        .map(|e| (e.ip.trim().to_string(), canonical_host(&e.host), e.enabled))
        .collect();

    let by_host: HashMap<String, &Entry> = stored
        .iter()
        .map(|e| (canonical_host(&e.host), e))
        .collect();

    let reconcile = |block_entries: Vec<super::BlockEntry>| -> Vec<Entry> {
        block_entries
            .into_iter()
            .map(|b| {
                let prev = by_host.get(&canonical_host(&b.host)).copied();
                Entry {
                    ip: b.ip,
                    host: b.host,
                    note: if !b.note.is_empty() {
                        b.note
                    } else {
                        prev.map(|p| p.note.clone()).unwrap_or_default()
                    },
                    group: prev.map(|p| p.group.clone()).unwrap_or_default(),
                    enabled: b.enabled,
                    imported: prev.map(|p| p.imported).unwrap_or(false),
                }
            })
            .collect()
    };

    match entries_in_block(&hosts.block) {
        Some(actual) => {
            let actual_key: Vec<(String, String, bool)> = actual
                .iter()
                .filter(|b| b.enabled)
                .chain(actual.iter().filter(|b| !b.enabled))
                .map(|b| (b.ip.clone(), canonical_host(&b.host), b.enabled))
                .collect();
            if actual_key == expected {
                (false, Vec::new())
            } else {
                (true, reconcile(actual))
            }
        }
        None => (true, reconcile(entries_in_block_lossy(&hosts.block))),
    }
}

/// Everything the page shows, without changing anything on disk.
pub fn load(loc: &Locations) -> Result<Snapshot, Error> {
    let list = read_list(loc)?;
    let hosts =
        read_hosts(loc).map_err(|e| Error::new(format!("Could not read the hosts file. {e}")))?;
    let pending_import = if list.imported {
        Vec::new()
    } else {
        plan_import(&hosts, &list.entries).entries
    };
    let (external_modified, file_entries) = detect_external_change(&hosts, &list.entries);

    Ok(Snapshot {
        supported: super::system::is_supported(),
        hosts_path: loc.hosts_file.display().to_string(),
        outside_hosts: hosts.user_hosts_outside_block(),
        entries: list.entries,
        imported: list.imported,
        pending_import,
        backups: list_backups(loc),
        last_applied_at: list.last_applied_at,
        external_modified,
        file_entries,
    })
}

/// Apply `apply` to the system file using a custom `writer`: read, compute,
/// stage backup, write, prune old backups on success (or roll back staged
/// backup on failure), then persist the app-side list.
fn write_through_with<F, W>(loc: &Locations, writer: W, apply: F) -> Result<Snapshot, Error>
where
    F: FnOnce(&HostsFile, &SavedList) -> Result<(Vec<Entry>, String, bool), Error>,
    W: FnOnce(&Path, &str) -> Result<(), Error>,
{
    let _in_flight = StoreWriteGuard::try_acquire(&loc.hosts_file)?;

    let (entries, text, next_imported, now, mut backup_guard) = {
        let _guard = WRITE_LOCK
            .lock()
            .map_err(|_| Error::new("The hosts file is busy. Try again."))?;
        let list = read_list(loc)?;
        let hosts = read_hosts(loc)
            .map_err(|e| Error::new(format!("Could not read the hosts file. {e}")))?;
        let (entries, text, next_imported) = apply(&hosts, &list)?;
        let now = now_secs();
        let staged = stage_backup(loc, now, &list)?;
        (
            entries,
            text,
            next_imported,
            now,
            BackupRollbackGuard::new(staged),
        )
    };

    // `WRITE_LOCK` is intentionally released across `writer(...)`, which may wait
    // indefinitely on an interactive OS privilege elevation dialog. `_in_flight`
    // prevents overlapping writes non-blockingly and resets on drop/error/panic.
    writer(&loc.hosts_file, &text)?;
    backup_guard.disarm();

    {
        let _guard = WRITE_LOCK
            .lock()
            .map_err(|_| Error::new("The hosts file is busy. Try again."))?;
        prune_backups(loc);
        write_list(
            loc,
            &SavedList {
                entries,
                imported: next_imported,
                last_applied_at: Some(now),
            },
        )?;
    }
    load(loc)
}

/// Atomically replace `path` using a unique same-directory temp file,
/// `sync_all()`, and `fs::rename()`, ensuring `0o644` permissions on Unix and
/// cleaning up the temporary file on any error.
pub(crate) fn write_text(path: &Path, text: &str) -> Result<(), Error> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let tmp_path = parent.join(format!(".dashbeam-hosts.{}.tmp", uuid::Uuid::new_v4()));

    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o644);
    }

    let mut file = match opts.open(&tmp_path) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
            return Err(Error::NeedsElevation);
        }
        Err(e) => return Err(e.into()),
    };

    let mut guard = TempFileGuard::new(tmp_path.clone());

    {
        use std::io::Write;
        file.write_all(text.as_bytes())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            file.set_permissions(std::fs::Permissions::from_mode(0o644))?;
        }
        file.sync_all()?;
    }
    drop(file);

    #[cfg(windows)]
    {
        if let Ok(meta) = std::fs::metadata(path) {
            let mut perms = meta.permissions();
            if perms.readonly() {
                perms.set_readonly(false);
                if let Err(e) = std::fs::set_permissions(path, perms) {
                    if e.kind() == std::io::ErrorKind::PermissionDenied {
                        return Err(Error::NeedsElevation);
                    }
                    return Err(e.into());
                }
            }
        }
    }

    match std::fs::rename(&tmp_path, path) {
        Ok(()) => {
            guard.disarm();
            #[cfg(unix)]
            if let Ok(dir) = std::fs::File::open(parent) {
                let _ = dir.sync_all();
            }
            Ok(())
        }
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => Err(Error::NeedsElevation),
        Err(e) => Err(e.into()),
    }
}

/// Save user-edited entries with a custom writer (e.g. elevated write + DNS flush).
pub fn save_with<W>(loc: &Locations, entries: &[Entry], writer: W) -> Result<Snapshot, Error>
where
    W: FnOnce(&Path, &str) -> Result<(), Error>,
{
    let normalized = normalize_entries(entries);
    write_through_with(loc, writer, |hosts, list| {
        super::validate(&normalized, hosts)?;
        let text = hosts.render(&normalized);
        // Preserve pending imports if user saves new entries before importing.
        let next_imported = list.imported || plan_import(hosts, &normalized).entries.is_empty();
        Ok((normalized, text, next_imported))
    })
}

/// Save entries directly to `loc.hosts_file` (used by tests).
#[cfg_attr(not(test), allow(dead_code))]
pub fn save(loc: &Locations, entries: &[Entry]) -> Result<Snapshot, Error> {
    save_with(loc, entries, write_text)
}

/// Move existing user entries outside the block into the DashBeam block using `writer`.
pub fn import_with<W>(loc: &Locations, writer: W) -> Result<Snapshot, Error>
where
    W: FnOnce(&Path, &str) -> Result<(), Error>,
{
    write_through_with(loc, writer, |hosts, list| {
        let plan = plan_import(hosts, &list.entries);
        let mut entries = list.entries.clone();
        entries.extend(plan.entries.iter().cloned());
        let rest = plan.strip_from(hosts);
        super::validate(&entries, &rest)?;
        let text = rest.render(&entries);
        Ok((entries, text, true))
    })
}

/// Move existing entries directly (used by tests).
#[cfg_attr(not(test), allow(dead_code))]
pub fn import(loc: &Locations) -> Result<Snapshot, Error> {
    import_with(loc, write_text)
}

/// The entry list stored with a backup.
fn read_sidecar(hosts_backup: &Path) -> Result<SavedList, Error> {
    let json = std::fs::read_to_string(sidecar_path(hosts_backup))?;
    serde_json::from_str(&json)
        .map_err(|e| Error::new(format!("The saved entry list is damaged: {e}")))
}

/// Entries read from a `hosts` file alone, for a backup that has no sidecar list.
fn entries_from_text(text: &str) -> Vec<Entry> {
    let file = parse(text);
    entries_in_block_lossy(&file.block)
        .into_iter()
        .map(|b| Entry {
            ip: b.ip,
            host: b.host,
            note: b.note,
            group: String::new(),
            enabled: b.enabled,
            imported: false,
        })
        .collect()
}

/// Put a backup back using `writer`. The current file is backed up first, so a
/// restore can itself be undone. Preserves the backup's `imported` state.
pub fn restore_with<W>(loc: &Locations, backup: &str, writer: W) -> Result<Snapshot, Error>
where
    W: FnOnce(&Path, &str) -> Result<(), Error>,
{
    // Only file names this module created may be restored.
    if backup.is_empty()
        || !backup.ends_with(".hosts")
        || !backup[..backup.len() - 6]
            .split('-')
            .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
    {
        return Err(Error::new("That is not a backup made by DashBeam."));
    }
    let path = loc.backup_dir().join(backup);
    let text =
        std::fs::read_to_string(&path).map_err(|_| Error::new("That backup no longer exists."))?;
    let saved = read_sidecar(&path).unwrap_or_else(|_| {
        let parsed = parse(&text);
        SavedList {
            entries: entries_from_text(&text),
            imported: parsed.has_block(),
            last_applied_at: None,
        }
    });
    let restored_imported = saved.imported;
    write_through_with(loc, writer, |_hosts, _list| {
        Ok((saved.entries, text, restored_imported))
    })
}

/// Restore a backup directly (used by tests).
#[cfg_attr(not(test), allow(dead_code))]
pub fn restore(loc: &Locations, backup: &str) -> Result<Snapshot, Error> {
    restore_with(loc, backup, write_text)
}

/// Adopt whatever is currently inside the DashBeam block of the hosts file into
/// `hosts-entries.json`, preserving groups/notes where hostnames still match.
/// Does not touch the system hosts file and requires no elevation.
pub fn accept_file(loc: &Locations) -> Result<Snapshot, Error> {
    let _in_flight = StoreWriteGuard::try_acquire(&loc.hosts_file)?;
    let _guard = WRITE_LOCK
        .lock()
        .map_err(|_| Error::new("The hosts file is busy. Try again."))?;
    let list = read_list(loc)?;
    let hosts =
        read_hosts(loc).map_err(|e| Error::new(format!("Could not read the hosts file. {e}")))?;
    let (external_modified, file_entries) = detect_external_change(&hosts, &list.entries);
    if external_modified {
        write_list(
            loc,
            &SavedList {
                entries: file_entries,
                imported: list.imported || hosts.has_block(),
                last_applied_at: Some(now_secs()),
            },
        )?;
    }
    load(loc)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hosts::{BLOCK_BEGIN, BLOCK_END};
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

    fn e(ip: &str, host: &str) -> Entry {
        Entry {
            ip: ip.to_string(),
            host: host.to_string(),
            note: String::new(),
            group: String::new(),
            enabled: true,
            imported: false,
        }
    }

    struct Temp {
        dir: PathBuf,
    }

    impl Temp {
        fn new() -> Self {
            let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!(
                "dashbeam-hosts-test-{}-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos(),
                seq
            ));
            std::fs::create_dir_all(&dir).unwrap();
            Self { dir }
        }

        fn loc(&self) -> Locations {
            Locations {
                data_dir: self.dir.join("data"),
                hosts_file: self.dir.join("hosts"),
            }
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    const SYSTEM: &str =
        "# system\n127.0.0.1\tlocalhost\n255.255.255.255\tbroadcasthost\n::1\tlocalhost\n";

    fn write_hosts(loc: &Locations, text: &str) {
        std::fs::write(&loc.hosts_file, text).unwrap();
    }

    #[test]
    fn a_fresh_setup_offers_to_import_what_is_already_there() {
        let t = Temp::new();
        let loc = t.loc();
        write_hosts(&loc, &format!("{SYSTEM}10.0.0.5  build.corp.example\n"));
        let snap = load(&loc).unwrap();
        assert!(!snap.imported);
        let hosts: Vec<&str> = snap
            .pending_import
            .iter()
            .map(|e| e.host.as_str())
            .collect();
        assert_eq!(hosts, vec!["build.corp.example"]);
    }

    #[test]
    fn import_moves_entries_into_the_block_and_leaves_the_rest() {
        let t = Temp::new();
        let loc = t.loc();
        let original =
            format!("{SYSTEM}# company intranet\n10.0.0.5  build.corp.example\n# trailing note\n");
        write_hosts(&loc, &original);
        let snap = import(&loc).unwrap();
        assert!(snap.imported);
        let after = std::fs::read_to_string(&loc.hosts_file).unwrap();
        assert!(
            after.contains("10.0.0.5  build.corp.example"),
            "the entry must still resolve"
        );
        assert_eq!(
            after.matches("build.corp.example").count(),
            1,
            "exactly once"
        );
        assert!(after.contains("127.0.0.1\tlocalhost"), "system lines stay");
        assert!(
            after.contains("# company intranet"),
            "unrelated comments stay"
        );
        assert!(after.contains("# trailing note"), "trailing comments stay");
        assert!(after.contains(BLOCK_BEGIN) && after.contains(BLOCK_END));
        assert_eq!(snap.entries.len(), 1);
        assert!(snap.entries[0].imported);
        assert!(
            load(&loc).unwrap().pending_import.is_empty(),
            "nothing left to import"
        );
    }

    #[test]
    fn save_keeps_the_file_outside_the_block_and_round_trips_the_list() {
        let t = Temp::new();
        let loc = t.loc();
        write_hosts(&loc, SYSTEM);
        let mut a = e("127.0.0.1", "app.local.test");
        a.note = "local frontend".into();
        a.group = "shop".into();
        let snap = save(&loc, &[a.clone()]).unwrap();
        assert!(snap.last_applied_at.is_some());
        let after = std::fs::read_to_string(&loc.hosts_file).unwrap();
        assert!(
            after.starts_with(SYSTEM),
            "system lines must come first and unchanged"
        );
        assert!(after.contains("127.0.0.1  app.local.test   # local frontend"));
        let snap = load(&loc).unwrap();
        assert_eq!(
            snap.entries,
            vec![a],
            "note and group come back from the list"
        );
        assert!(!snap.external_modified);
    }

    #[test]
    fn save_before_import_does_not_drop_pending_import() {
        let t = Temp::new();
        let loc = t.loc();
        write_hosts(&loc, &format!("{SYSTEM}10.0.0.5  existing.corp.example\n"));

        // Save a brand-new entry before importing existing entries.
        let snap = save(&loc, &[e("127.0.0.1", "new.local.test")]).unwrap();
        assert!(
            !snap.imported,
            "pending entries still exist outside the block"
        );
        assert_eq!(snap.pending_import.len(), 1);
        assert_eq!(snap.pending_import[0].host, "existing.corp.example");

        // Now import merges existing.corp.example alongside new.local.test.
        let snap = import(&loc).unwrap();
        assert!(snap.imported);
        assert!(snap.pending_import.is_empty());
        let hosts: Vec<&str> = snap.entries.iter().map(|x| x.host.as_str()).collect();
        assert_eq!(hosts, vec!["new.local.test", "existing.corp.example"]);
    }

    #[test]
    fn save_refuses_a_hostname_that_is_defined_elsewhere() {
        let t = Temp::new();
        let loc = t.loc();
        write_hosts(&loc, &format!("{SYSTEM}10.0.0.5  outside.example\n"));
        let err = save(&loc, &[e("127.0.0.1", "outside.example")]).unwrap_err();
        assert!(err.to_string().contains("outside.example"), "{err}");
        assert_eq!(
            std::fs::read_to_string(&loc.hosts_file).unwrap(),
            format!("{SYSTEM}10.0.0.5  outside.example\n"),
            "the file must not change"
        );
    }

    #[test]
    fn a_refused_save_leaves_no_backup_and_does_not_touch_the_list() {
        let t = Temp::new();
        let loc = t.loc();
        write_hosts(&loc, SYSTEM);
        assert!(save(&loc, &[e("999.1.1.1", "a.example")]).is_err());
        let snap = load(&loc).unwrap();
        assert!(snap.backups.is_empty());
        assert!(snap.entries.is_empty());
    }

    #[test]
    fn failed_writes_do_not_leak_backups_or_evict_existing_ones() {
        let t = Temp::new();
        let loc = t.loc();
        write_hosts(&loc, SYSTEM);
        for i in 0..BACKUPS_KEPT {
            save(&loc, &[e("127.0.0.1", &format!("ok{i}.example"))]).unwrap();
        }
        let before_backups = load(&loc).unwrap().backups;
        assert_eq!(before_backups.len(), BACKUPS_KEPT);

        // Simulate repeated cancelled/denied elevation attempts.
        for _ in 0..(BACKUPS_KEPT + 3) {
            let err = save_with(&loc, &[e("127.0.0.1", "denied.example")], |_path, _text| {
                Err(Error::Cancelled)
            })
            .unwrap_err();
            assert_eq!(err, Error::Cancelled);
        }

        let after_backups = load(&loc).unwrap().backups;
        assert_eq!(
            after_backups, before_backups,
            "failed writes must leave existing backups untouched"
        );
    }

    #[test]
    fn every_save_makes_a_backup_and_only_the_newest_are_kept() {
        let t = Temp::new();
        let loc = t.loc();
        write_hosts(&loc, SYSTEM);
        for i in 0..(BACKUPS_KEPT + 2) {
            save(&loc, &[e("127.0.0.1", &format!("n{i}.example"))]).unwrap();
        }
        let snap = load(&loc).unwrap();
        assert_eq!(snap.backups.len(), BACKUPS_KEPT, "old backups are pruned");
        // Verify timestamps are real Unix seconds, not milliseconds or scaled tie values.
        let now = now_secs();
        for b in &snap.backups {
            assert!(
                b.created_at <= now + 5 && b.created_at + 60 >= now,
                "created_at should be Unix seconds, got {}",
                b.created_at
            );
        }
    }

    #[test]
    fn restore_puts_a_previous_version_back_and_preserves_pre_import_state() {
        let t = Temp::new();
        let loc = t.loc();
        let pre_import = format!("{SYSTEM}10.0.0.5  legacy.corp.example\n");
        write_hosts(&loc, &pre_import);

        // Import creates a backup of the pre-import file with imported=false in sidecar.
        import(&loc).unwrap();
        let pre_import_backup = load(&loc).unwrap().backups[0].name.clone();

        // Save another change.
        save(&loc, &[e("127.0.0.1", "second.example")]).unwrap();

        // Restore the pre-import backup.
        let snap = restore(&loc, &pre_import_backup).unwrap();
        assert_eq!(
            std::fs::read_to_string(&loc.hosts_file).unwrap(),
            pre_import
        );
        assert!(
            !snap.imported,
            "restoring a pre-import backup must preserve imported=false"
        );
        assert_eq!(snap.pending_import.len(), 1);
        assert_eq!(snap.pending_import[0].host, "legacy.corp.example");
    }

    #[test]
    fn external_modification_is_detected_and_can_be_adopted() {
        let t = Temp::new();
        let loc = t.loc();
        write_hosts(&loc, SYSTEM);

        let mut a = e("127.0.0.1", "a.example");
        a.group = "work".into();
        let mut b = e("10.0.0.2", "b.example");
        b.enabled = false;
        let c = e("127.0.0.1", "c.example");

        // Interleaved enabled/disabled order must NOT false-positive external_modified.
        let snap = save(&loc, &[a, b, c]).unwrap();
        assert!(!snap.external_modified);

        // Externally modify a.example's IP inside the DashBeam block.
        let current = std::fs::read_to_string(&loc.hosts_file).unwrap();
        let tampered = current.replace("127.0.0.1  a.example", "192.168.1.99  a.example");
        write_hosts(&loc, &tampered);

        let snap = load(&loc).unwrap();
        assert!(snap.external_modified);
        let a_from_file = snap
            .file_entries
            .iter()
            .find(|x| x.host == "a.example")
            .unwrap();
        assert_eq!(a_from_file.ip, "192.168.1.99");
        assert_eq!(a_from_file.group, "work", "stored group is preserved");

        // Adopting the file updates hosts-entries.json without rewriting /etc/hosts.
        let adopted = accept_file(&loc).unwrap();
        assert!(!adopted.external_modified);
        assert_eq!(
            adopted
                .entries
                .iter()
                .find(|x| x.host == "a.example")
                .unwrap()
                .ip,
            "192.168.1.99"
        );
    }

    #[test]
    fn accept_file_clears_external_modified_even_when_disabled_precedes_enabled() {
        let t = Temp::new();
        let loc = t.loc();
        write_hosts(&loc, SYSTEM);

        save(&loc, &[e("127.0.0.1", "a.example")]).unwrap();

        // External editor places a commented/disabled mapping ahead of an enabled one.
        let edited = format!(
            "{SYSTEM}\n{BLOCK_BEGIN}\n# 10.0.0.2  paused.example\n127.0.0.1  a.example\n{BLOCK_END}\n"
        );
        write_hosts(&loc, &edited);

        let snap = load(&loc).unwrap();
        assert!(snap.external_modified);

        let adopted = accept_file(&loc).unwrap();
        assert!(
            !adopted.external_modified,
            "adopting a valid reordered block must clear external_modified"
        );
        assert_eq!(adopted.entries.len(), 2);
    }

    #[test]
    fn restore_refuses_a_name_that_is_not_one_of_ours() {
        let t = Temp::new();
        let loc = t.loc();
        write_hosts(&loc, SYSTEM);
        for bad in [
            "",
            ".hosts",
            "../../etc/passwd",
            "../12345.hosts",
            "notes.txt",
            "123-abc.hosts",
            "123-.hosts",
            "-123.hosts",
            "9999999999.hosts",
        ] {
            assert!(restore(&loc, bad).is_err(), "{bad:?} must be refused");
        }
    }

    #[test]
    fn full_lifecycle_import_edit_external_change_and_restore() {
        let t = Temp::new();
        let loc = t.loc();
        let legacy_file = format!(
            "{SYSTEM}\n# legacy section\n10.0.0.5  legacy.corp.example  # intranet\n# 10.0.0.6  paused.corp.example\n"
        );
        write_hosts(&loc, &legacy_file);

        // 1. Fresh load detects pending import without modifying the file or making backups.
        let snap = load(&loc).unwrap();
        assert!(!snap.imported);
        assert_eq!(snap.pending_import.len(), 2);
        assert_eq!(snap.outside_hosts, vec!["legacy.corp.example"]);
        assert!(snap.backups.is_empty());
        assert!(!snap.external_modified);
        assert_eq!(
            std::fs::read_to_string(&loc.hosts_file).unwrap(),
            legacy_file
        );

        // 2. Import moves entries into the managed block and saves a pre-import backup.
        let snap = import(&loc).unwrap();
        assert!(snap.imported);
        assert!(snap.pending_import.is_empty());
        assert!(snap.outside_hosts.is_empty());
        assert_eq!(snap.entries.len(), 2);
        assert_eq!(snap.backups.len(), 1);
        let pre_import_backup = snap.backups[0].name.clone();

        // 3. Edit entries: add IPv6, assign groups/notes, toggle enabled, save.
        let mut edited = snap.entries.clone();
        edited[0].group = "公司".into();
        let mut ipv6 = e("::1", "ipv6.local.test.");
        ipv6.group = "本地开发".into();
        ipv6.note = "IPv6 网关".into();
        edited.push(ipv6);

        let snap = save(&loc, &edited).unwrap();
        assert!(!snap.external_modified);
        assert_eq!(snap.entries.len(), 3);
        assert_eq!(snap.entries[2].host, "ipv6.local.test");
        assert_eq!(snap.entries[2].group, "本地开发");
        assert_eq!(snap.entries[2].note, "IPv6 网关");
        assert_eq!(snap.backups.len(), 2);

        // Verify outside comments and system entries survived byte-for-byte.
        let on_disk = std::fs::read_to_string(&loc.hosts_file).unwrap();
        assert!(on_disk.contains("# legacy section"));
        assert!(on_disk.contains("127.0.0.1\tlocalhost"));
        assert!(!on_disk.contains("ipv6.local.test."));

        // Save another change so backup #3 captures the 3-entry grouped state.
        let mut after_group = snap.entries.clone();
        after_group.push(e("127.0.0.1", "extra.local.test"));
        let snap = save(&loc, &after_group).unwrap();
        let grouped_backup = snap.backups[0].name.clone();

        // 4. External edit inside the block -> detected, stored metadata preserved in file_entries.
        let tampered = std::fs::read_to_string(&loc.hosts_file)
            .unwrap()
            .replace("10.0.0.5", "10.0.0.99");
        write_hosts(&loc, &tampered);

        let snap = load(&loc).unwrap();
        assert!(snap.external_modified);
        let modified_in_file = snap
            .file_entries
            .iter()
            .find(|x| x.host == "legacy.corp.example")
            .unwrap();
        assert_eq!(modified_in_file.ip, "10.0.0.99");
        assert_eq!(modified_in_file.group, "公司");

        // 5. Path A: user keeps current list and re-saves -> overwrites external edit cleanly.
        let snap = save(&loc, &snap.entries).unwrap();
        assert!(!snap.external_modified);
        assert!(std::fs::read_to_string(&loc.hosts_file)
            .unwrap()
            .contains("10.0.0.5"));

        // 6. Path B: external edit deletes the DashBeam block completely -> detected;
        //    re-saving restores the block cleanly.
        write_hosts(&loc, SYSTEM);
        let snap = load(&loc).unwrap();
        assert!(snap.external_modified);
        assert!(snap.file_entries.is_empty());
        let snap = save(&loc, &snap.entries).unwrap();
        assert!(!snap.external_modified);
        assert!(std::fs::read_to_string(&loc.hosts_file)
            .unwrap()
            .contains(BLOCK_BEGIN));

        // 7. Clearing all entries leaves a clean empty block and zero entries.
        let snap = save(&loc, &[]).unwrap();
        assert!(snap.entries.is_empty());
        assert!(!snap.external_modified);

        // 8. Restoring the grouped backup brings back entries, groups, and notes.
        let snap = restore(&loc, &grouped_backup).unwrap();
        assert_eq!(snap.entries.len(), 3);
        assert_eq!(snap.entries[0].group, "公司");
        assert_eq!(snap.entries[2].host, "ipv6.local.test");
        assert_eq!(snap.entries[2].group, "本地开发");
        assert!(!snap.external_modified);

        // 9. Restoring a backup whose JSON sidecar was removed falls back to parsing `.hosts`.
        let sidecar = sidecar_path(&loc.backup_dir().join(&grouped_backup));
        std::fs::remove_file(&sidecar).unwrap();
        let snap = restore(&loc, &grouped_backup).unwrap();
        assert_eq!(snap.entries.len(), 3);
        assert!(!snap.external_modified);

        // 10. Restoring the pre-import backup restores the exact legacy file and `imported=false`.
        let snap = restore(&loc, &pre_import_backup).unwrap();
        assert_eq!(
            std::fs::read_to_string(&loc.hosts_file).unwrap(),
            legacy_file
        );
        assert!(!snap.imported);
        assert_eq!(snap.pending_import.len(), 2);
    }

    #[test]
    fn fault_injection_rolls_back_on_needs_elevation_and_io_errors() {
        let t = Temp::new();
        let loc = t.loc();
        write_hosts(&loc, SYSTEM);
        save(&loc, &[e("127.0.0.1", "stable.example")]).unwrap();

        let before_file = std::fs::read_to_string(&loc.hosts_file).unwrap();
        let before_snap = load(&loc).unwrap();

        for injected in [Error::NeedsElevation, Error::new("disk full")] {
            let err = save_with(
                &loc,
                &[e("127.0.0.1", "should-not-apply.example")],
                |_path, _text| Err(injected.clone()),
            )
            .unwrap_err();
            assert_eq!(err, injected);
            assert_eq!(
                std::fs::read_to_string(&loc.hosts_file).unwrap(),
                before_file
            );
            let after_snap = load(&loc).unwrap();
            assert_eq!(after_snap.entries, before_snap.entries);
            assert_eq!(after_snap.backups, before_snap.backups);
        }
    }

    #[test]
    fn corrupt_list_or_missing_hosts_file_returns_clear_error() {
        let t = Temp::new();
        let loc = t.loc();

        // Missing hosts file.
        let missing_err = load(&loc).unwrap_err();
        assert!(!missing_err.to_string().is_empty());

        // Corrupt hosts-entries.json.
        write_hosts(&loc, SYSTEM);
        std::fs::create_dir_all(&loc.data_dir).unwrap();
        std::fs::write(loc.list_file(), "{not valid json").unwrap();
        let err = load(&loc).unwrap_err();
        assert!(err.to_string().contains("damaged"), "{err}");
    }

    #[test]
    fn concurrent_saves_reject_overlap_cleanly_without_corruption() {
        let t = Temp::new();
        let loc = t.loc();
        write_hosts(&loc, SYSTEM);

        let handles: Vec<_> = (0..8)
            .map(|i| {
                let loc = loc.clone();
                std::thread::spawn(move || {
                    save(&loc, &[e("127.0.0.1", &format!("worker-{i}.local.test"))])
                })
            })
            .collect();

        let mut succeeded = 0usize;
        for h in handles {
            match h.join().unwrap() {
                Ok(_) => succeeded += 1,
                Err(Error::Message(msg)) if msg.contains("already in progress") => {}
                Err(other) => panic!("unexpected error during concurrent save: {other}"),
            }
        }

        assert!(succeeded >= 1, "at least one concurrent save must succeed");
        let snap = load(&loc).unwrap();
        assert_eq!(snap.entries.len(), 1);
        assert!(!snap.external_modified);
        assert_eq!(snap.backups.len(), succeeded);
    }

    #[test]
    fn write_text_is_atomic_preserves_permissions_and_leaves_no_temp_files() {
        let dir = tempfile::tempdir().unwrap();
        let hosts_path = dir.path().join("hosts");
        std::fs::write(&hosts_path, "127.0.0.1 localhost\n").unwrap();

        let updated = "127.0.0.1 localhost\n10.0.0.42 app.local.test\n";
        write_text(&hosts_path, updated).unwrap();
        assert_eq!(std::fs::read_to_string(&hosts_path).unwrap(), updated);

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&hosts_path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o644, "atomic hosts write must preserve 0o644 mode");
        }

        let entries: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            entries,
            vec!["hosts"],
            "no temporary files may remain in target directory: {entries:?}"
        );
    }

    #[test]
    fn in_flight_write_releases_write_lock_and_rejects_overlap_immediately() {
        use std::sync::{Arc, Barrier};

        let t = Temp::new();
        let loc = t.loc();
        write_hosts(&loc, SYSTEM);

        let other = Temp::new();
        let other_loc = other.loc();
        write_hosts(&other_loc, SYSTEM);

        let entered = Arc::new(Barrier::new(2));
        let release = Arc::new(Barrier::new(2));

        let loc_bg = loc.clone();
        let entered_bg = Arc::clone(&entered);
        let release_bg = Arc::clone(&release);
        let handle = std::thread::spawn(move || {
            save_with(&loc_bg, &[e("127.0.0.1", "first.local.test")], |p, text| {
                entered_bg.wait();
                release_bg.wait();
                write_text(p, text)
            })
        });

        // Wait until background thread is paused inside `writer(...)` (simulating an OS auth dialog).
        entered.wait();

        // WRITE_LOCK must NOT be held while `writer(...)` is awaiting interactive authorization.
        // Acquiring it here before `release.wait()` would deadlock if the paused writer held it.
        {
            let _lock = WRITE_LOCK
                .lock()
                .expect("WRITE_LOCK must not be poisoned or held by paused writer");
        }

        // Concurrent save on the same target must fail immediately without blocking.
        let overlap_err = save(&loc, &[e("127.0.0.1", "second.local.test")]).unwrap_err();
        assert!(
            overlap_err.to_string().contains("already in progress"),
            "expected in-progress error, got: {overlap_err}"
        );

        // Concurrent accept_file on the same target must also fail fast without blocking.
        let accept_err = accept_file(&loc).unwrap_err();
        assert!(
            accept_err.to_string().contains("already in progress"),
            "expected in-progress error from accept_file, got: {accept_err}"
        );

        // An independent target file is unaffected and proceeds immediately.
        save(&other_loc, &[e("127.0.0.1", "other.local.test")]).unwrap();

        // Allow the first writer to finish; subsequent saves must succeed cleanly.
        release.wait();
        let snap = handle.join().unwrap().unwrap();
        assert_eq!(snap.entries.len(), 1);
        assert_eq!(snap.entries[0].host, "first.local.test");

        let next = save(&loc, &[e("127.0.0.1", "after.local.test")]).unwrap();
        assert_eq!(next.entries[0].host, "after.local.test");
    }

    #[test]
    fn in_flight_write_guard_and_backup_clean_up_on_writer_panic() {
        let t = Temp::new();
        let loc = t.loc();
        write_hosts(&loc, SYSTEM);

        let loc_panic = loc.clone();
        let panic_res = std::panic::catch_unwind(move || {
            let _ = save_with(&loc_panic, &[e("127.0.0.1", "panic.local.test")], |_, _| {
                panic!("simulated writer panic");
            });
        });
        assert!(panic_res.is_err());

        // Staged backup must have been rolled back and guard released.
        assert!(load(&loc).unwrap().backups.is_empty());
        let snap = save(&loc, &[e("127.0.0.1", "recovered.local.test")]).unwrap();
        assert_eq!(snap.entries[0].host, "recovered.local.test");
        assert_eq!(snap.backups.len(), 1);
    }
}
