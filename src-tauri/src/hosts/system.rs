//! OS-specific hosts file path resolution, single-prompt privileged writes with
//! DNS cache flushing, standalone DNS flushing, and live OS resolution checks.
//!
//! Currently supports macOS and Windows. Linux desktop builds compile cleanly
//! and report `is_supported() == false`.

use super::store::{self, Error};
use super::Entry;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

static WRITE_IN_FLIGHT: AtomicBool = AtomicBool::new(false);

/// Non-blocking RAII guard preventing overlapping elevated hosts updates while
/// an interactive OS authorization prompt is waiting for user input. Always
/// resets on drop (including on early errors or panics).
pub(crate) struct WriteInFlightGuard {
    _private: (),
}

impl WriteInFlightGuard {
    pub(crate) fn try_acquire() -> Result<Self, Error> {
        WRITE_IN_FLIGHT
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .map(|_| Self { _private: () })
            .map_err(|_| {
                Error::new("A hosts update is already in progress. Try again once it finishes.")
            })
    }
}

impl Drop for WriteInFlightGuard {
    fn drop(&mut self) {
        WRITE_IN_FLIGHT.store(false, Ordering::Release);
    }
}

const SHA256_H: [u32; 8] = [
    0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
];

const SHA256_K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

/// Pure-Rust FIPS 180-4 SHA-256 returning a 64-character lowercase hex digest.
pub(crate) fn sha256_hex(data: &[u8]) -> String {
    let mut state = SHA256_H;
    let bit_len = (data.len() as u64).wrapping_mul(8);

    let mut padded = Vec::with_capacity((data.len() + 9).div_ceil(64) * 64);
    padded.extend_from_slice(data);
    padded.push(0x80);
    while padded.len() % 64 != 56 {
        padded.push(0x00);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    for block in padded.chunks_exact(64) {
        let mut w = [0u32; 64];
        for (i, word) in block.chunks_exact(4).enumerate() {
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

        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = state;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = h
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(SHA256_K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }

        for (slot, delta) in state.iter_mut().zip([a, b, c, d, e, f, g, h]) {
            *slot = slot.wrapping_add(delta);
        }
    }

    let mut hex = String::with_capacity(64);
    for word in state {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{word:08x}");
    }
    hex
}

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows", test))]
fn validate_sha256_hex(digest: &str) -> Result<(), Error> {
    if digest.len() == 64
        && digest
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    {
        Ok(())
    } else {
        Err(Error::new("Invalid SHA-256 digest format."))
    }
}

/// Whether the current platform supports DashBeam's hosts management feature.
pub fn is_supported() -> bool {
    cfg!(any(target_os = "macos", target_os = "windows"))
}

/// Default location of the system `hosts` file on this OS.
pub fn default_hosts_path() -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        let root = std::env::var_os("SystemRoot")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
        root.join("System32")
            .join("drivers")
            .join("etc")
            .join("hosts")
    }
    #[cfg(not(target_os = "windows"))]
    {
        PathBuf::from("/etc/hosts")
    }
}

/// Result of resolving one enabled entry through the OS DNS / hosts resolver.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct VerifyResult {
    pub host: String,
    pub expected_ip: String,
    pub resolved_ips: Vec<String>,
    pub matched: bool,
    pub error: Option<String>,
}

/// RAII temporary staging file inside `data_dir`, guaranteed to be removed on
/// scope exit so privileged helper scripts never leave temporary files behind.
struct StageFile {
    path: PathBuf,
    sha256: String,
}

impl StageFile {
    fn create(data_dir: &Path, text: &str) -> Result<Self, Error> {
        std::fs::create_dir_all(data_dir)?;
        let path = data_dir.join(format!(".hosts.stage.{}", uuid::Uuid::new_v4()));

        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut file = opts.open(&path)?;
        let bytes = text.as_bytes();
        let stage = Self {
            path,
            sha256: sha256_hex(bytes),
        };
        use std::io::Write;
        file.write_all(bytes)?;
        file.sync_all()?;
        Ok(stage)
    }

    fn path(&self) -> &Path {
        &self.path
    }

    fn sha256(&self) -> &str {
        &self.sha256
    }
}

impl Drop for StageFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Write `text` to `hosts_path` and flush the system DNS cache, requesting
/// administrator privileges at most once (sharing one prompt for both steps).
pub fn write_and_flush(data_dir: &Path, hosts_path: &Path, text: &str) -> Result<(), Error> {
    if !is_supported() {
        return Err(Error::Unsupported(
            "Hosts management is currently supported on macOS and Windows only.".to_string(),
        ));
    }

    // Fast path: if the current process already has write permission to the
    // hosts file (e.g. elevated Windows process or custom permissions), write
    // directly and flush DNS without forcing an unnecessary elevation prompt.
    match store::write_text(hosts_path, text) {
        Ok(()) => {
            if let Err(err) = flush_dns_after_direct_write() {
                tracing::warn!(%err, "hosts written directly but DNS cache flush failed");
            }
            return Ok(());
        }
        Err(Error::NeedsElevation) => {}
        Err(err) => return Err(err),
    }

    elevated_write_and_flush(data_dir, hosts_path, text)
}

/// Flush the operating system's DNS cache without modifying the hosts file.
pub fn flush_dns() -> Result<(), Error> {
    if !is_supported() {
        return Err(Error::Unsupported(
            "DNS cache flushing is currently supported on macOS and Windows only.".to_string(),
        ));
    }

    #[cfg(target_os = "macos")]
    {
        macos_flush_dns()
    }
    #[cfg(target_os = "windows")]
    {
        windows_flush_dns()
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        Err(Error::Unsupported(
            "DNS cache flushing is not supported on this platform.".to_string(),
        ))
    }
}

/// Best-effort DNS flush after a direct (non-elevated) write succeeded.
fn flush_dns_after_direct_write() -> Result<(), Error> {
    #[cfg(target_os = "macos")]
    {
        // Try non-elevated dscacheutil first (works without root); if we happen
        // to be root, also signal mDNSResponder directly without prompting.
        let _ = std::process::Command::new("/usr/bin/dscacheutil")
            .arg("-flushcache")
            .status();
        let _ = std::process::Command::new("/usr/bin/killall")
            .args(["-HUP", "mDNSResponder"])
            .status();
        Ok(())
    }
    #[cfg(target_os = "windows")]
    {
        windows_flush_dns()
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        Ok(())
    }
}

fn elevated_write_and_flush(data_dir: &Path, hosts_path: &Path, text: &str) -> Result<(), Error> {
    let _in_flight = WriteInFlightGuard::try_acquire()?;
    let stage = StageFile::create(data_dir, text)?;

    #[cfg(target_os = "macos")]
    {
        macos_elevated_write_and_flush(stage.path(), hosts_path, stage.sha256())
    }
    #[cfg(target_os = "linux")]
    {
        linux_elevated_write_and_flush(stage.path(), hosts_path, stage.sha256())
    }
    #[cfg(target_os = "windows")]
    {
        windows_elevated_write_and_flush(stage.path(), hosts_path, stage.sha256())
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
    {
        let _ = (stage.path(), stage.sha256(), hosts_path);
        Err(Error::Unsupported(
            "Hosts management is currently supported on macOS and Windows only.".to_string(),
        ))
    }
}

#[cfg(any(target_os = "macos", test))]
fn is_osascript_cancelled(stderr: &str) -> bool {
    let lower = stderr.to_ascii_lowercase();
    lower.contains("(-128)") || lower.contains("user canceled") || lower.contains("user cancelled")
}

#[cfg(any(target_os = "macos", test))]
fn applescript_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 32);
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            _ => out.push(ch),
        }
    }
    out
}

/// Build the POSIX shell body executed inside macOS `osascript ... with administrator privileges`.
/// Expects `STAGE` and `TARGET` to already be assigned via AppleScript's `quoted form of`.
#[cfg(any(target_os = "macos", test))]
fn build_macos_shell_script(expected_sha256: &str) -> Result<String, Error> {
    validate_sha256_hex(expected_sha256)?;
    Ok(format!(
        "set -eu\n\
         if [ -L \"$STAGE\" ]; then echo 'Staged hosts file is a symlink.' >&2; exit 1; fi\n\
         if [ ! -f \"$STAGE\" ]; then echo 'Staged hosts file is missing.' >&2; exit 1; fi\n\
         EXPECTED='{expected_sha256}'\n\
         ACTUAL=$(/usr/bin/shasum -a 256 \"$STAGE\" | /usr/bin/awk '{{print $1}}')\n\
         if [ \"$ACTUAL\" != \"$EXPECTED\" ]; then echo 'Staged hosts file SHA-256 mismatch.' >&2; exit 1; fi\n\
         TARGET_DIR=$(/usr/bin/dirname \"$TARGET\")\n\
         TMP=$(/usr/bin/mktemp \"$TARGET_DIR/.dashbeam-hosts.XXXXXX\")\n\
         cleanup() {{ /bin/rm -f \"$TMP\"; }}\n\
         trap cleanup EXIT HUP INT TERM\n\
         /bin/cp \"$STAGE\" \"$TMP\"\n\
         TMP_HASH=$(/usr/bin/shasum -a 256 \"$TMP\" | /usr/bin/awk '{{print $1}}')\n\
         if [ \"$TMP_HASH\" != \"$EXPECTED\" ]; then echo 'Staged copy SHA-256 mismatch.' >&2; exit 1; fi\n\
         /bin/chmod 0644 \"$TMP\"\n\
         if [ \"$TARGET\" = \"/etc/hosts\" ] || [ \"$TARGET\" = \"/private/etc/hosts\" ]; then /usr/sbin/chown root:wheel \"$TMP\"; fi\n\
         /bin/mv -f \"$TMP\" \"$TARGET\"\n\
         trap - EXIT HUP INT TERM\n\
         /usr/bin/dscacheutil -flushcache\n\
         /usr/bin/killall -HUP mDNSResponder || true"
    ))
}

#[cfg(any(target_os = "macos", test))]
fn build_macos_applescript(expected_sha256: &str) -> Result<String, Error> {
    let shell_body = build_macos_shell_script(expected_sha256)?;
    let escaped_body = applescript_escape(&shell_body);
    Ok(format!(
        "on run argv\n\
         \tset srcPath to item 1 of argv\n\
         \tset dstPath to item 2 of argv\n\
         \tdo shell script \"STAGE=\" & quoted form of srcPath & \"; TARGET=\" & quoted form of dstPath & \"\\n{escaped_body}\" with administrator privileges\n\
         end run"
    ))
}

#[cfg(target_os = "macos")]
fn macos_elevated_write_and_flush(
    stage_path: &Path,
    hosts_path: &Path,
    expected_sha256: &str,
) -> Result<(), Error> {
    // Both paths are passed via `argv` and shell-quoted by AppleScript's
    // `quoted form of`, so arbitrary characters in paths or file contents can
    // never escape into AppleScript or shell syntax.
    let script = build_macos_applescript(expected_sha256)?;

    let output = std::process::Command::new("/usr/bin/osascript")
        .arg("-e")
        .arg(&script)
        .arg("--")
        .arg(stage_path)
        .arg(hosts_path)
        .output()
        .map_err(|e| Error::new(format!("Failed to invoke osascript: {e}")))?;

    if output.status.success() {
        return Ok(());
    }

    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    if is_osascript_cancelled(&stderr) {
        return Err(Error::Cancelled);
    }
    Err(Error::new(if stderr.is_empty() {
        format!(
            "Failed to update hosts file (exit code {:?}).",
            output.status.code()
        )
    } else {
        stderr
    }))
}

/// Build the POSIX shell script executed via `pkexec /bin/sh -c <script> dashbeam-hosts <stage> <target>`.
#[cfg(any(target_os = "linux", test))]
fn build_linux_pkexec_script(expected_sha256: &str) -> Result<String, Error> {
    validate_sha256_hex(expected_sha256)?;
    Ok(format!(
        "set -eu\n\
         STAGE=\"$1\"\n\
         TARGET=\"$2\"\n\
         if [ -L \"$STAGE\" ]; then echo 'Staged hosts file is a symlink.' >&2; exit 1; fi\n\
         if [ ! -f \"$STAGE\" ]; then echo 'Staged hosts file is missing.' >&2; exit 1; fi\n\
         EXPECTED='{expected_sha256}'\n\
         ACTUAL=$(sha256sum \"$STAGE\" | awk '{{print $1}}')\n\
         if [ \"$ACTUAL\" != \"$EXPECTED\" ]; then echo 'Staged hosts file SHA-256 mismatch.' >&2; exit 1; fi\n\
         TARGET_DIR=$(dirname \"$TARGET\")\n\
         TMP=$(mktemp \"$TARGET_DIR/.dashbeam-hosts.XXXXXX\")\n\
         cleanup() {{ rm -f \"$TMP\"; }}\n\
         trap cleanup EXIT HUP INT TERM\n\
         cp \"$STAGE\" \"$TMP\"\n\
         TMP_HASH=$(sha256sum \"$TMP\" | awk '{{print $1}}')\n\
         if [ \"$TMP_HASH\" != \"$EXPECTED\" ]; then echo 'Staged copy SHA-256 mismatch.' >&2; exit 1; fi\n\
         chmod 0644 \"$TMP\"\n\
         if [ \"$TARGET\" = \"/etc/hosts\" ]; then chown root:root \"$TMP\"; fi\n\
         mv -f \"$TMP\" \"$TARGET\"\n\
         trap - EXIT HUP INT TERM"
    ))
}

#[cfg(target_os = "linux")]
fn linux_elevated_write_and_flush(
    stage_path: &Path,
    hosts_path: &Path,
    expected_sha256: &str,
) -> Result<(), Error> {
    let script = build_linux_pkexec_script(expected_sha256)?;
    let output = std::process::Command::new("pkexec")
        .arg("/bin/sh")
        .arg("-c")
        .arg(&script)
        .arg("dashbeam-hosts")
        .arg(stage_path)
        .arg(hosts_path)
        .output()
        .map_err(|e| Error::new(format!("Failed to invoke pkexec: {e}")))?;

    if output.status.success() {
        return Ok(());
    }

    if output.status.code() == Some(126) {
        return Err(Error::Cancelled);
    }

    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    Err(Error::new(if stderr.is_empty() {
        format!(
            "Failed to update hosts file via pkexec (exit code {:?}).",
            output.status.code()
        )
    } else {
        stderr
    }))
}

#[cfg(target_os = "macos")]
fn macos_flush_dns() -> Result<(), Error> {
    const SCRIPT: &str = r#"do shell script "/usr/bin/dscacheutil -flushcache && (/usr/bin/killall -HUP mDNSResponder || true)" with administrator privileges"#;

    let output = std::process::Command::new("/usr/bin/osascript")
        .arg("-e")
        .arg(SCRIPT)
        .output()
        .map_err(|e| Error::new(format!("Failed to invoke osascript: {e}")))?;

    if output.status.success() {
        return Ok(());
    }

    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    if is_osascript_cancelled(&stderr) {
        return Err(Error::Cancelled);
    }
    Err(Error::new(if stderr.is_empty() {
        "Failed to flush DNS cache.".to_string()
    } else {
        stderr
    }))
}

#[cfg(any(target_os = "windows", test))]
fn ps_single_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

#[cfg(any(target_os = "windows", test))]
fn encode_ps_utf16le_base64(script: &str) -> String {
    use base64::Engine as _;
    let mut bytes = Vec::with_capacity(script.len() * 2);
    for unit in script.encode_utf16() {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

#[cfg(any(target_os = "windows", test))]
fn build_windows_elevated_script(
    stage_path: &Path,
    hosts_path: &Path,
    expected_sha256: &str,
) -> Result<String, Error> {
    validate_sha256_hex(expected_sha256)?;
    let stage = ps_single_quote(&stage_path.to_string_lossy());
    let target = ps_single_quote(&hosts_path.to_string_lossy());
    Ok(format!(
        "$ErrorActionPreference = 'Stop'\n\
         $stage = {stage}\n\
         $target = {target}\n\
         $stageItem = Get-Item -LiteralPath $stage -Force\n\
         if (($stageItem.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0) {{\n\
             throw 'Staged hosts file is a symlink or reparse point.'\n\
         }}\n\
         if ($stageItem.PSIsContainer) {{\n\
             throw 'Staged hosts path is a directory.'\n\
         }}\n\
         if (-not ((Get-FileHash -Algorithm SHA256 -LiteralPath $stage).Hash.ToLowerInvariant() -eq '{expected_sha256}')) {{\n\
             throw 'Staged hosts file SHA-256 mismatch.'\n\
         }}\n\
         $targetDir = [System.IO.Path]::GetDirectoryName($target)\n\
         if ([string]::IsNullOrEmpty($targetDir)) {{\n\
             throw 'Target hosts path has no parent directory.'\n\
         }}\n\
         $tmp = [System.IO.Path]::Combine($targetDir, '.dashbeam-hosts.' + [System.Guid]::NewGuid().ToString('N') + '.tmp')\n\
         try {{\n\
             [System.IO.File]::Copy($stage, $tmp, $false)\n\
             if (-not ((Get-FileHash -Algorithm SHA256 -LiteralPath $tmp).Hash.ToLowerInvariant() -eq '{expected_sha256}')) {{\n\
                 throw 'Staged copy SHA-256 mismatch.'\n\
             }}\n\
             if (Test-Path -LiteralPath $target) {{\n\
                 $targetItem = Get-Item -LiteralPath $target -Force\n\
                 if ($targetItem.Attributes -band [System.IO.FileAttributes]::ReadOnly) {{\n\
                     $targetItem.Attributes = $targetItem.Attributes -bxor [System.IO.FileAttributes]::ReadOnly\n\
                 }}\n\
                 [System.IO.File]::Replace($tmp, $target, $null)\n\
             }} else {{\n\
                 Move-Item -LiteralPath $tmp -Destination $target -Force\n\
             }}\n\
             $tmp = $null\n\
         }} finally {{\n\
             if ($null -ne $tmp -and (Test-Path -LiteralPath $tmp)) {{\n\
                 Remove-Item -LiteralPath $tmp -Force -ErrorAction SilentlyContinue\n\
             }}\n\
         }}\n\
         & \"$env:SystemRoot\\System32\\ipconfig.exe\" /flushdns | Out-Null\n"
    ))
}

#[cfg(target_os = "windows")]
fn windows_elevated_write_and_flush(
    stage_path: &Path,
    hosts_path: &Path,
    expected_sha256: &str,
) -> Result<(), Error> {
    use windows::core::{w, HSTRING, PCWSTR};
    use windows::Win32::Foundation::{CloseHandle, ERROR_CANCELLED, WAIT_OBJECT_0};
    use windows::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject};
    use windows::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW};
    use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;

    let script = build_windows_elevated_script(stage_path, hosts_path, expected_sha256)?;

    let encoded = encode_ps_utf16le_base64(&script);
    let ps_exe = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
        .join("System32")
        .join("WindowsPowerShell")
        .join("v1.0")
        .join("powershell.exe");

    let file_h = HSTRING::from(ps_exe.as_os_str());
    let params_h = HSTRING::from(format!(
        "-NoProfile -NonInteractive -WindowStyle Hidden -EncodedCommand {encoded}"
    ));

    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS,
        lpVerb: w!("runas"),
        lpFile: PCWSTR(file_h.as_ptr()),
        lpParameters: PCWSTR(params_h.as_ptr()),
        nShow: SW_HIDE.0,
        ..Default::default()
    };

    if let Err(err) = unsafe { ShellExecuteExW(&mut info) } {
        if err.code() == windows::core::HRESULT::from_win32(ERROR_CANCELLED.0) {
            return Err(Error::Cancelled);
        }
        return Err(Error::new(format!(
            "Failed to request administrator privileges: {err}"
        )));
    }

    if info.hProcess.is_invalid() {
        return Err(Error::new(
            "Elevated helper process did not return a process handle.",
        ));
    }

    let mut exit_code: u32 = 1;
    let wait_result = unsafe {
        let wait = WaitForSingleObject(info.hProcess, 60_000);
        let got_code = GetExitCodeProcess(info.hProcess, &mut exit_code).is_ok();
        let _ = CloseHandle(info.hProcess);
        (wait, got_code)
    };

    if wait_result.0 != WAIT_OBJECT_0 {
        return Err(Error::new(
            "Timed out waiting for the elevated hosts update to finish.",
        ));
    }
    if !wait_result.1 || exit_code != 0 {
        return Err(Error::new(format!(
            "Elevated hosts update failed (exit code {exit_code}). Check if security software locked the hosts file."
        )));
    }

    Ok(())
}

#[cfg(target_os = "windows")]
fn windows_flush_dns() -> Result<(), Error> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let ipconfig = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
        .join("System32")
        .join("ipconfig.exe");

    let output = std::process::Command::new(ipconfig)
        .arg("/flushdns")
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| Error::new(format!("Failed to run ipconfig /flushdns: {e}")))?;

    if output.status.success() {
        return Ok(());
    }

    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let detail = if !stderr.is_empty() { stderr } else { stdout };
    Err(Error::new(if detail.is_empty() {
        "Failed to flush DNS cache.".to_string()
    } else {
        detail
    }))
}

/// Resolve every enabled entry through the OS resolver (`getaddrinfo`),
/// reporting whether the live result matches the configured IP address.
pub async fn verify_entries(entries: Vec<Entry>) -> Vec<VerifyResult> {
    let tasks = entries
        .into_iter()
        .filter(|e| e.enabled)
        .map(|entry| async move {
            let host = entry.host.trim().to_ascii_lowercase();
            let expected_ip = entry.ip.trim().to_string();
            let expected_addr = expected_ip.parse::<IpAddr>().ok();

            let (resolved_ips, matched, error) = {
                let lookup = tokio::time::timeout(
                    Duration::from_secs(3),
                    tokio::net::lookup_host((host.as_str(), 0)),
                )
                .await;

                match lookup {
                    Ok(Ok(addrs)) => {
                        let mut resolved_ips = Vec::new();
                        let mut matched = false;
                        for sock in addrs {
                            let ip = sock.ip();
                            if expected_addr == Some(ip) {
                                matched = true;
                            }
                            let ip_str = ip.to_string();
                            if !resolved_ips.contains(&ip_str) {
                                resolved_ips.push(ip_str);
                            }
                        }
                        (resolved_ips, matched, None)
                    }
                    Ok(Err(err)) => (Vec::new(), false, Some(err.to_string())),
                    Err(_) => (Vec::new(), false, Some("Resolution timed out".to_string())),
                }
            };

            VerifyResult {
                host,
                expected_ip,
                resolved_ips,
                matched,
                error,
            }
        });

    futures::future::join_all(tasks).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stage_file_cleans_up_on_drop() {
        let dir = tempfile::tempdir().unwrap();
        let captured = {
            let stage = StageFile::create(dir.path(), "127.0.0.1  a.example\n").unwrap();
            assert!(stage.path().exists());
            assert_eq!(
                std::fs::read_to_string(stage.path()).unwrap(),
                "127.0.0.1  a.example\n"
            );
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let mode = std::fs::metadata(stage.path())
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777;
                assert_eq!(
                    mode, 0o600,
                    "stage file should be owner-only readable/writable"
                );
            }
            stage.path().to_path_buf()
        };
        assert!(!captured.exists(), "stage file must be removed on drop");
    }

    #[test]
    fn stage_file_creates_unique_paths_when_called_repeatedly() {
        let dir = tempfile::tempdir().unwrap();
        let s1 = StageFile::create(dir.path(), "one\n").unwrap();
        let s2 = StageFile::create(dir.path(), "two\n").unwrap();
        assert_ne!(s1.path(), s2.path());
        assert_eq!(std::fs::read_to_string(s1.path()).unwrap(), "one\n");
        assert_eq!(std::fs::read_to_string(s2.path()).unwrap(), "two\n");
    }

    #[test]
    fn osascript_cancellation_detection_handles_codes_and_variants() {
        assert!(is_osascript_cancelled(
            "execution error: User canceled. (-128)"
        ));
        assert!(is_osascript_cancelled("User cancelled authorization"));
        assert!(is_osascript_cancelled("error (-128)"));
        assert!(is_osascript_cancelled("USER CANCELED"));

        assert!(!is_osascript_cancelled("permission denied"));
        assert!(!is_osascript_cancelled(
            "cat: /etc/hosts: Read-only file system"
        ));
        assert!(!is_osascript_cancelled(""));
    }

    #[test]
    fn windows_powershell_quoting_and_utf16le_base64_round_trip() {
        assert_eq!(
            ps_single_quote(r"C:\Temp\hosts.tmp"),
            r"'C:\Temp\hosts.tmp'"
        );
        assert_eq!(
            ps_single_quote(r"C:\Users\O'Connor\$env\a'b"),
            r"'C:\Users\O''Connor\$env\a''b'"
        );

        let script = "$ErrorActionPreference = 'Stop'\n$dst = 'C:\\测试\\hosts'\n";
        let encoded = encode_ps_utf16le_base64(script);

        use base64::Engine as _;
        let decoded_bytes = base64::engine::general_purpose::STANDARD
            .decode(&encoded)
            .expect("valid base64");
        assert_eq!(
            decoded_bytes.len() % 2,
            0,
            "UTF-16LE must have even byte length"
        );
        let units: Vec<u16> = decoded_bytes
            .chunks_exact(2)
            .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
            .collect();
        let decoded_script = String::from_utf16(&units).expect("valid UTF-16LE");
        assert_eq!(decoded_script, script);
    }

    #[test]
    fn default_hosts_path_and_support_flag_match_target_platform() {
        let path = default_hosts_path();
        #[cfg(target_os = "macos")]
        {
            assert!(is_supported());
            assert_eq!(path, PathBuf::from("/etc/hosts"));
        }
        #[cfg(target_os = "windows")]
        {
            assert!(is_supported());
            assert!(path.ends_with(Path::new("drivers").join("etc").join("hosts")));
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        {
            assert!(!is_supported());
            assert_eq!(path, PathBuf::from("/etc/hosts"));
        }
    }

    #[test]
    fn verify_resolves_localhost_skips_disabled_and_reports_invalid_domain() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async {
            let entries = vec![
                Entry {
                    ip: " 127.0.0.1 ".into(),
                    host: "  LOCALHOST  ".into(),
                    note: String::new(),
                    group: String::new(),
                    enabled: true,
                    imported: false,
                },
                Entry {
                    ip: "10.0.0.9".into(),
                    host: "disabled.invalid".into(),
                    note: String::new(),
                    group: String::new(),
                    enabled: false,
                    imported: false,
                },
                Entry {
                    ip: "10.99.99.99".into(),
                    host: "dashbeam-nonexistent-selfcheck.invalid".into(),
                    note: String::new(),
                    group: String::new(),
                    enabled: true,
                    imported: false,
                },
            ];
            let results = verify_entries(entries).await;
            assert_eq!(results.len(), 2);

            assert_eq!(results[0].host, "localhost");
            assert_eq!(results[0].expected_ip, "127.0.0.1");
            assert!(
                results[0].matched || !results[0].resolved_ips.is_empty(),
                "localhost should resolve on the host OS: {:?}",
                results[0]
            );

            assert_eq!(results[1].host, "dashbeam-nonexistent-selfcheck.invalid");
            assert_eq!(results[1].expected_ip, "10.99.99.99");
            assert!(!results[1].matched);
            assert!(
                results[1].error.is_some() || results[1].resolved_ips.is_empty(),
                "RFC 2606 .invalid domain must not match expected IP: {:?}",
                results[1]
            );
        });
    }

    #[test]
    fn sha256_matches_nist_test_vectors() {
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
        assert_eq!(
            sha256_hex(
                b"abcdefghbcdefghicdefghijdefghijkefghijklfghijklmghijklmnhijklmnoijklmnopjklmnopqklmnopqrlmnopqrsmnopqrstnopqrstu"
            ),
            "cf5b16a778af8380036ce59e7b0492370b249b11e8f07a51afac45037afee9d1"
        );
        assert_eq!(
            sha256_hex(&vec![b'a'; 1_000_000]),
            "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0"
        );
    }

    #[test]
    fn stage_file_uses_uuid_name_and_computes_sha256() {
        let dir = tempfile::tempdir().unwrap();
        let content = "127.0.0.1  localhost\n10.0.0.7  api.local.test\n";
        let stage = StageFile::create(dir.path(), content).unwrap();

        let file_name = stage.path().file_name().unwrap().to_str().unwrap();
        let suffix = file_name
            .strip_prefix(".hosts.stage.")
            .expect("stage file must use .hosts.stage.<uuid> naming");
        assert!(
            uuid::Uuid::parse_str(suffix).is_ok(),
            "stage file suffix must be a valid UUID, got: {suffix}"
        );
        assert_eq!(stage.sha256(), sha256_hex(content.as_bytes()));
        assert_eq!(stage.sha256().len(), 64);

        #[cfg(target_os = "macos")]
        {
            let out = std::process::Command::new("/usr/bin/shasum")
                .args(["-a", "256"])
                .arg(stage.path())
                .output()
                .unwrap();
            assert!(out.status.success());
            let stdout = String::from_utf8_lossy(&out.stdout);
            let sys_hash = stdout.split_whitespace().next().unwrap();
            assert_eq!(stage.sha256(), sys_hash);
        }
    }

    #[test]
    fn macos_elevation_script_verifies_hash_rejects_symlinks_and_moves_atomically() {
        let digest = sha256_hex(b"127.0.0.1 localhost\n10.0.0.8 app.local.test\n");
        let shell = build_macos_shell_script(&digest).unwrap();
        let applescript = build_macos_applescript(&digest).unwrap();

        assert!(shell.contains(&format!("EXPECTED='{digest}'")));
        assert!(shell.contains("[ -L \"$STAGE\" ]"));
        assert!(shell.contains("[ ! -f \"$STAGE\" ]"));
        assert!(shell.contains("/usr/bin/shasum -a 256 \"$STAGE\""));
        assert!(shell.contains("/usr/bin/shasum -a 256 \"$TMP\""));
        assert!(shell.contains("/usr/bin/mktemp \"$TARGET_DIR/.dashbeam-hosts.XXXXXX\""));
        assert!(shell.contains("/bin/cp \"$STAGE\" \"$TMP\""));
        assert!(shell.contains("/bin/chmod 0644 \"$TMP\""));
        assert!(shell.contains("/usr/sbin/chown root:wheel \"$TMP\""));
        assert!(shell.contains("/bin/mv -f \"$TMP\" \"$TARGET\""));
        assert!(shell.contains("trap cleanup EXIT HUP INT TERM"));
        assert!(!shell.contains("cat >"));
        assert!(!shell.contains("/bin/cat"));

        assert!(applescript.contains(&digest));
        assert!(applescript.contains("with administrator privileges"));
        assert!(!applescript.contains("cat >"));
        assert!(!applescript.contains("/bin/cat"));

        // Invalid digests must be rejected to prevent script injection.
        assert!(build_macos_shell_script("not-a-hash").is_err());
        assert!(build_macos_shell_script(&digest.to_uppercase()).is_err());
        assert!(build_macos_shell_script(&format!("{}; rm -rf /", &digest[..50])).is_err());

        #[cfg(target_os = "macos")]
        {
            // Verify POSIX shell syntax and live execution on a TempDir (never /etc/hosts).
            let syntax = std::process::Command::new("/bin/sh")
                .arg("-n")
                .arg("-c")
                .arg(&shell)
                .output()
                .unwrap();
            assert!(
                syntax.status.success(),
                "macOS shell script failed syntax check: {}",
                String::from_utf8_lossy(&syntax.stderr)
            );

            // Execute the file-replacement prefix of the script (excluding DNS flush)
            // against a TempDir target, testing normal write, symlink rejection, and hash mismatch.
            let dir = tempfile::tempdir().unwrap();
            let target = dir.path().join("hosts");
            std::fs::write(&target, "127.0.0.1 localhost\n").unwrap();

            let body = "127.0.0.1 localhost\n10.0.0.8 app.local.test\n";
            let stage = StageFile::create(dir.path(), body).unwrap();
            let replace_only = build_macos_shell_script(stage.sha256())
                .unwrap()
                .lines()
                .filter(|l| !l.contains("dscacheutil") && !l.contains("mDNSResponder"))
                .collect::<Vec<_>>()
                .join("\n");

            let run = std::process::Command::new("/bin/sh")
                .arg("-c")
                .arg(&replace_only)
                .env("STAGE", stage.path())
                .env("TARGET", &target)
                .output()
                .unwrap();
            assert!(
                run.status.success(),
                "atomic replace script failed: {}",
                String::from_utf8_lossy(&run.stderr)
            );
            assert_eq!(std::fs::read_to_string(&target).unwrap(), body);

            // Symlink staged file must be rejected without modifying target.
            let link_path = dir.path().join("stage.symlink");
            std::os::unix::fs::symlink(stage.path(), &link_path).unwrap();
            let sym_run = std::process::Command::new("/bin/sh")
                .arg("-c")
                .arg(&replace_only)
                .env("STAGE", &link_path)
                .env("TARGET", &target)
                .output()
                .unwrap();
            assert!(
                !sym_run.status.success(),
                "symlink stage file must be rejected"
            );

            // Tampered staged file (wrong SHA-256) must be rejected and leave no temp files.
            let tampered = StageFile::create(dir.path(), "tampered content\n").unwrap();
            let bad_run = std::process::Command::new("/bin/sh")
                .arg("-c")
                .arg(&replace_only)
                .env("STAGE", tampered.path())
                .env("TARGET", &target)
                .output()
                .unwrap();
            assert!(
                !bad_run.status.success(),
                "SHA-256 mismatch must be rejected"
            );
            assert_eq!(std::fs::read_to_string(&target).unwrap(), body);

            let leftover_tmps: Vec<_> = std::fs::read_dir(dir.path())
                .unwrap()
                .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .filter(|name| name.starts_with(".dashbeam-hosts."))
                .collect();
            assert!(
                leftover_tmps.is_empty(),
                "no .dashbeam-hosts.* temp files may remain: {leftover_tmps:?}"
            );
        }
    }

    #[test]
    fn linux_pkexec_script_verifies_hash_rejects_symlinks_and_moves_atomically() {
        let digest = sha256_hex(b"127.0.0.1 localhost\n");
        let script = build_linux_pkexec_script(&digest).unwrap();

        assert!(script.contains(&format!("EXPECTED='{digest}'")));
        assert!(script.contains("[ -L \"$STAGE\" ]"));
        assert!(script.contains("[ ! -f \"$STAGE\" ]"));
        assert!(script.contains("sha256sum \"$STAGE\""));
        assert!(script.contains("sha256sum \"$TMP\""));
        assert!(script.contains("mktemp \"$TARGET_DIR/.dashbeam-hosts.XXXXXX\""));
        assert!(script.contains("cp \"$STAGE\" \"$TMP\""));
        assert!(script.contains("chmod 0644 \"$TMP\""));
        assert!(script.contains("chown root:root \"$TMP\""));
        assert!(script.contains("mv -f \"$TMP\" \"$TARGET\""));
        assert!(script.contains("trap cleanup EXIT HUP INT TERM"));
        assert!(!script.contains("cat >"));

        assert!(build_linux_pkexec_script("invalid").is_err());

        #[cfg(unix)]
        {
            let syntax = std::process::Command::new("/bin/sh")
                .arg("-n")
                .arg("-c")
                .arg(&script)
                .output()
                .unwrap();
            assert!(
                syntax.status.success(),
                "Linux pkexec script failed syntax check: {}",
                String::from_utf8_lossy(&syntax.stderr)
            );
        }
    }

    #[test]
    fn windows_elevation_script_verifies_hash_rejects_reparse_points_and_replaces_atomically() {
        let digest = sha256_hex(b"127.0.0.1 localhost\r\n");
        let stage = Path::new(r"C:\Users\O'Connor\AppData\Local\DashBeam\.hosts.stage.1234");
        let target = Path::new(r"C:\Windows\System32\drivers\etc\hosts");
        let script = build_windows_elevated_script(stage, target, &digest).unwrap();

        assert!(script.contains("ReparsePoint"));
        assert!(script.contains(&format!(
            "(Get-FileHash -Algorithm SHA256 -LiteralPath $stage).Hash.ToLowerInvariant() -eq '{digest}'"
        )));
        assert!(script.contains(&format!(
            "(Get-FileHash -Algorithm SHA256 -LiteralPath $tmp).Hash.ToLowerInvariant() -eq '{digest}'"
        )));
        assert!(script.contains("[System.IO.Path]::GetDirectoryName($target)"));
        assert!(script.contains("[System.IO.File]::Copy($stage, $tmp, $false)"));
        assert!(script.contains("[System.IO.File]::Replace($tmp, $target, $null)"));
        assert!(script.contains("Move-Item -LiteralPath $tmp -Destination $target -Force"));
        assert!(script.contains("finally"));
        assert!(script.contains("Remove-Item -LiteralPath $tmp"));
        assert!(script.contains("O''Connor"));
        assert!(!script.contains("WriteAllBytes"));
        assert!(!script.contains("cat >"));

        assert!(build_windows_elevated_script(stage, target, "bad-digest").is_err());
    }

    #[test]
    fn write_in_flight_guard_rejects_overlap_immediately_and_releases_on_drop_and_panic() {
        // Acquire guard: overlapping acquisitions must fail immediately without blocking.
        let guard = WriteInFlightGuard::try_acquire().expect("initial acquire must succeed");

        let same_thread_err = WriteInFlightGuard::try_acquire()
            .err()
            .expect("overlapping acquire on same thread must fail");
        assert!(
            same_thread_err.to_string().contains("already in progress"),
            "unexpected error: {same_thread_err}"
        );

        let other_thread_err = std::thread::spawn(|| {
            WriteInFlightGuard::try_acquire()
                .err()
                .expect("overlapping acquire on another thread must fail immediately")
        })
        .join()
        .unwrap();
        assert!(
            other_thread_err.to_string().contains("already in progress"),
            "unexpected error: {other_thread_err}"
        );

        // Dropping the guard releases it cleanly.
        drop(guard);
        let guard2 = WriteInFlightGuard::try_acquire().expect("re-acquire after drop must succeed");
        drop(guard2);

        // A panic while holding the guard must still reset the flag during unwind.
        let panicked = std::thread::spawn(|| {
            let _held = WriteInFlightGuard::try_acquire().unwrap();
            panic!("simulated panic while elevated write is in flight");
        })
        .join();
        assert!(panicked.is_err());

        let guard3 =
            WriteInFlightGuard::try_acquire().expect("acquire after panic unwind must succeed");
        drop(guard3);
    }
}
