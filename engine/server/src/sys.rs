use std::path::Path;

use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiskInfo {
    pub total_bytes: u64,
    pub free_bytes: u64,
    pub available_bytes: u64,
}

#[cfg(unix)]
pub fn disk_space(path: &Path) -> Option<DiskInfo> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;

    let probe = if path.exists() {
        path
    } else {
        path.parent().unwrap_or_else(|| Path::new("/"))
    };
    let c_path = CString::new(probe.as_os_str().as_bytes()).ok()?;
    let mut stat: libc::statvfs = unsafe { std::mem::zeroed() };
    let rc = unsafe { libc::statvfs(c_path.as_ptr(), &mut stat) };
    if rc != 0 {
        return None;
    }
    // Casts are needed on 32-bit/BSD platforms where statvfs fields are narrower than u64.
    #[allow(clippy::unnecessary_cast)]
    let unit = if stat.f_frsize > 0 {
        stat.f_frsize as u64
    } else {
        stat.f_bsize as u64
    };
    // Casts are needed on macOS/BSD where fsblkcnt_t is u32.
    #[allow(clippy::unnecessary_cast)]
    Some(DiskInfo {
        total_bytes: (stat.f_blocks as u64).saturating_mul(unit),
        free_bytes: (stat.f_bfree as u64).saturating_mul(unit),
        available_bytes: (stat.f_bavail as u64).saturating_mul(unit),
    })
}

#[cfg(not(unix))]
pub fn disk_space(_path: &Path) -> Option<DiskInfo> {
    None
}
