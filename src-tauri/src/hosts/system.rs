//! OS-specific hosts file path resolution, single-prompt privileged writes with
//! DNS cache flushing, standalone DNS flushing, and live OS resolution checks.
//!
//! Currently supports macOS and Windows. Linux desktop builds compile cleanly
//! and report `is_supported() == false`.

use super::store::{self, Error};
use super::Entry;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

static STAGE_SEQ: AtomicU64 = AtomicU64::new(1);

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
}

impl StageFile {
    fn create(data_dir: &Path, text: &str) -> Result<Self, Error> {
        std::fs::create_dir_all(data_dir)?;
        let seq = STAGE_SEQ.fetch_add(1, Ordering::Relaxed);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let path = data_dir.join(format!(
            ".hosts-stage-{}-{}-{}.tmp",
            std::process::id(),
            nanos,
            seq
        ));

        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut file = opts.open(&path)?;
        use std::io::Write;
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        Ok(Self { path })
    }

    fn path(&self) -> &Path {
        &self.path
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
    let stage = StageFile::create(data_dir, text)?;

    #[cfg(target_os = "macos")]
    {
        macos_elevated_write_and_flush(stage.path(), hosts_path)
    }
    #[cfg(target_os = "windows")]
    {
        windows_elevated_write_and_flush(stage.path(), hosts_path)
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let _ = (stage, hosts_path);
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

#[cfg(target_os = "macos")]
fn macos_elevated_write_and_flush(stage_path: &Path, hosts_path: &Path) -> Result<(), Error> {
    // Both paths are passed via `argv` and shell-quoted by AppleScript's
    // `quoted form of`, so arbitrary characters in paths or file contents can
    // never escape into AppleScript or shell syntax.
    const SCRIPT: &str = r#"on run argv
    set srcPath to item 1 of argv
    set dstPath to item 2 of argv
    do shell script "/bin/cat " & quoted form of srcPath & " > " & quoted form of dstPath & " && /usr/bin/dscacheutil -flushcache && (/usr/bin/killall -HUP mDNSResponder || true)" with administrator privileges
end run"#;

    let output = std::process::Command::new("/usr/bin/osascript")
        .arg("-e")
        .arg(SCRIPT)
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

#[cfg(target_os = "windows")]
fn windows_elevated_write_and_flush(stage_path: &Path, hosts_path: &Path) -> Result<(), Error> {
    use windows::core::{w, HSTRING, PCWSTR};
    use windows::Win32::Foundation::{CloseHandle, ERROR_CANCELLED, WAIT_OBJECT_0};
    use windows::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject};
    use windows::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW};
    use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;

    let src = ps_single_quote(&stage_path.to_string_lossy());
    let dst = ps_single_quote(&hosts_path.to_string_lossy());
    let script = format!(
        "$ErrorActionPreference = 'Stop'\n\
         $src = {src}\n\
         $dst = {dst}\n\
         $bytes = [System.IO.File]::ReadAllBytes($src)\n\
         if (Test-Path -LiteralPath $dst) {{\n\
             $item = Get-Item -LiteralPath $dst -Force\n\
             if ($item.Attributes -band [System.IO.FileAttributes]::ReadOnly) {{\n\
                 $item.Attributes = $item.Attributes -bxor [System.IO.FileAttributes]::ReadOnly\n\
             }}\n\
         }}\n\
         [System.IO.File]::WriteAllBytes($dst, $bytes)\n\
         & \"$env:SystemRoot\\System32\\ipconfig.exe\" /flushdns | Out-Null\n"
    );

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
}
