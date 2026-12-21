//! Editing of the system `hosts` file.
//!
//! DashBeam owns one marked block inside the file:
//!
//! ```text
//! # >>> DashBeam hosts >>>
//! 127.0.0.1  app.local.test   # local frontend
//! # 10.0.0.9  old.example
//! # <<< DashBeam hosts <<<
//! ```
//!
//! Everything outside the block is left exactly as it was found. The first time
//! the feature is used, entries that were already in the file can be moved into
//! the block so each hostname is defined in one place only.
//!
//! The parsing and rendering in this file work on plain text and have no idea
//! where the real file lives, so they are tested against temporary files.
//! [`store`] handles disk persistence and backups; [`system`] handles OS paths,
//! privileged writes, DNS cache flushing, and live resolution checks.

pub mod commands;
pub mod store;
pub mod system;

use std::collections::{HashMap, HashSet};
use std::net::{IpAddr, Ipv6Addr};

/// First line of the block DashBeam owns.
pub const BLOCK_BEGIN: &str = "# >>> DashBeam hosts >>>";
/// Last line of the block DashBeam owns.
pub const BLOCK_END: &str = "# <<< DashBeam hosts <<<";

/// One mapping from a hostname to an address.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Entry {
    pub ip: String,
    pub host: String,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub group: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub imported: bool,
}

fn default_true() -> bool {
    true
}

/// A single parsed mapping extracted from a `hosts` line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockEntry {
    pub ip: String,
    pub host: String,
    pub enabled: bool,
    pub note: String,
}

/// The parsed contents of a `hosts` file.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct HostsFile {
    /// Lines before the block, unchanged (stripped of trailing `\r`).
    pub before: Vec<String>,
    /// Lines inside the block, including the markers. Empty when there is no block.
    pub block: Vec<String>,
    /// Lines after the block, unchanged (stripped of trailing `\r`).
    pub after: Vec<String>,
    /// Whether the original file used CRLF (`\r\n`) line endings.
    pub crlf: bool,
}

impl HostsFile {
    /// Whether the file already contains a DashBeam block.
    pub fn has_block(&self) -> bool {
        !self.block.is_empty()
    }

    /// Active (uncommented) hostnames defined outside the block, canonicalized
    /// (lower case, no trailing dot) and deduplicated in order of appearance.
    ///
    /// Commented-out lines outside the block do not resolve, so they do not
    /// block adding a hostname inside the managed block.
    pub fn hosts_outside_block(&self) -> Vec<String> {
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for line in self.before.iter().chain(self.after.iter()) {
            for m in parse_mappings(line) {
                if !m.enabled {
                    continue;
                }
                let canonical = canonical_host(&m.host);
                if seen.insert(canonical.clone()) {
                    out.push(canonical);
                }
            }
        }
        out
    }

    /// Non-system active hostnames defined outside the block, canonicalized.
    pub fn user_hosts_outside_block(&self) -> Vec<String> {
        self.hosts_outside_block()
            .into_iter()
            .filter(|h| !is_system_default(h))
            .collect()
    }

    /// Rebuild the file with `entries` in the block.
    ///
    /// Lines outside the block keep their original order, text, and line ending
    /// style. When the file has no block yet, the block is appended at the end
    /// with a trailing newline.
    pub fn render(&self, entries: &[Entry]) -> String {
        let sep = if self.crlf { "\r\n" } else { "\n" };
        let mut lines: Vec<String> = Vec::new();

        if self.has_block() {
            lines.extend(self.before.iter().cloned());
            lines.extend(render_block(entries));
            lines.extend(self.after.iter().cloned());
            return lines.join(sep);
        }

        let is_empty_file =
            self.before.is_empty() || (self.before.len() == 1 && self.before[0].is_empty());
        if !is_empty_file {
            lines.extend(self.before.iter().cloned());
            // Keep a blank line before the appended block when the file does not
            // already end with a newline / blank line.
            if self.before.last().is_some_and(|l| !l.trim().is_empty()) {
                lines.push(String::new());
            }
        }
        lines.extend(render_block(entries));
        // Always terminate an appended block with a trailing newline.
        lines.push(String::new());
        lines.join(sep)
    }
}

/// Split a `hosts` file into the parts around the DashBeam block.
///
/// A missing or malformed end marker is treated as "no block" so a damaged file
/// is never mistaken for a complete one; the caller then sees the stray marker as
/// an ordinary line and leaves it alone.
pub fn parse(text: &str) -> HostsFile {
    let crlf = text.contains("\r\n");
    let lines: Vec<String> = text
        .split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l).to_string())
        .collect();
    let Some(begin) = lines
        .iter()
        .position(|l| l.trim_start_matches('\u{feff}').trim_end() == BLOCK_BEGIN)
    else {
        return HostsFile {
            before: lines,
            crlf,
            ..Default::default()
        };
    };
    let Some(offset) = lines[begin + 1..]
        .iter()
        .position(|l| l.trim_end() == BLOCK_END)
    else {
        return HostsFile {
            before: lines,
            crlf,
            ..Default::default()
        };
    };
    let end = begin + 1 + offset;
    HostsFile {
        before: lines[..begin].to_vec(),
        block: lines[begin..=end].to_vec(),
        after: lines[end + 1..].to_vec(),
        crlf,
    }
}

/// Normalize a hostname for case-insensitive and trailing-dot-insensitive comparison.
pub fn canonical_host(host: &str) -> String {
    let h = host.trim().to_ascii_lowercase();
    h.strip_suffix('.').unwrap_or(&h).to_string()
}

/// Sanitize a single-line comment note so it can never inject extra `hosts` lines.
pub fn sanitize_note(note: &str) -> String {
    note.chars()
        .map(|c| {
            if c == '\r' || c == '\n' || c.is_control() {
                ' '
            } else {
                c
            }
        })
        .collect::<String>()
        .trim()
        .to_string()
}

/// Sanitize a group name for storage.
pub fn sanitize_group(group: &str) -> String {
    sanitize_note(group)
}

/// Normalize user-submitted entries prior to validation and persistence.
pub fn normalize_entries(entries: &[Entry]) -> Vec<Entry> {
    entries
        .iter()
        .map(|e| Entry {
            ip: e.ip.trim().to_string(),
            host: canonical_host(&e.host),
            note: sanitize_note(&e.note),
            group: sanitize_group(&e.group),
            enabled: e.enabled,
            imported: e.imported,
        })
        .collect()
}

/// Read all `address hostname [hostname…]` mappings on a single `hosts` line.
///
/// Returns an empty vector for blank lines, plain comments, and prose comments
/// that happen to begin with an IP address (e.g. `# 127.0.0.1 is loopback`).
///
/// A single-`#` comment whose tokens are `<ip> <host>... [# note]` where every
/// host token is a valid hostname or known system default is treated as a
/// disabled mapping, matching how DashBeam stores disabled entries.
fn parse_mappings(line: &str) -> Vec<BlockEntry> {
    let trimmed = line.trim_start_matches('\u{feff}').trim();
    if trimmed.is_empty() {
        return Vec::new();
    }

    let (enabled, content) = if let Some(rest) = trimmed.strip_prefix('#') {
        // Double comments (`## ...`) are always treated as plain comments.
        if rest.starts_with('#') {
            return Vec::new();
        }
        (false, rest.trim())
    } else {
        (true, trimmed)
    };

    let (body, note) = match content.split_once('#') {
        Some((b, n)) => (b.trim(), sanitize_note(n)),
        None => (content.trim(), String::new()),
    };

    let mut parts = body.split_whitespace();
    let Some(ip) = parts.next() else {
        return Vec::new();
    };
    if !is_ip_in_hosts(ip) {
        return Vec::new();
    }

    let hosts: Vec<String> = parts.map(|h| h.to_ascii_lowercase()).collect();
    if hosts.is_empty() {
        return Vec::new();
    }

    // For commented lines, require every host token to look like a real hostname
    // or system default so comments like `# 127.0.0.1 is the local loopback` are
    // never misread as disabled entries.
    if !enabled && !hosts.iter().all(|h| is_hostname(h) || is_system_default(h)) {
        return Vec::new();
    }

    hosts
        .into_iter()
        .map(|host| BlockEntry {
            ip: ip.to_string(),
            host,
            enabled,
            note: note.clone(),
        })
        .collect()
}

/// Entries currently stored in the block, or `None` when the block contains a
/// non-blank line that cannot be read back as a mapping.
pub fn entries_in_block(block: &[String]) -> Option<Vec<BlockEntry>> {
    if block.len() < 2 {
        return Some(Vec::new());
    }
    let mut out = Vec::new();
    for line in block.iter().skip(1).take(block.len().saturating_sub(2)) {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let mappings = parse_mappings(trimmed);
        if mappings.is_empty() {
            return None;
        }
        out.extend(mappings);
    }
    Some(out)
}

/// Best-effort recovery of entries from a block (ignoring unparseable lines),
/// used when another program edited the block externally and the user chooses
/// to adopt what is currently in the file.
pub fn entries_in_block_lossy(block: &[String]) -> Vec<BlockEntry> {
    if block.len() < 2 {
        return Vec::new();
    }
    let mut out = Vec::new();
    for line in block.iter().skip(1).take(block.len().saturating_sub(2)) {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        out.extend(parse_mappings(trimmed));
    }
    out
}

/// Text of the block for `entries`. Disabled entries are kept as comments so
/// they survive in the file and can be switched back on.
pub fn render_block(entries: &[Entry]) -> Vec<String> {
    let width = entries
        .iter()
        .map(|e| e.ip.trim().chars().count())
        .max()
        .unwrap_or(0)
        + 2;
    let mut lines = vec![BLOCK_BEGIN.to_string()];
    for e in entries.iter().filter(|e| e.enabled) {
        lines.push(format_line(e.ip.trim(), e.host.trim(), width, &e.note));
    }
    for e in entries.iter().filter(|e| !e.enabled) {
        // The leading "#" takes the place of one character of padding.
        let commented = format!("# {}", e.ip.trim());
        lines.push(format_line(&commented, e.host.trim(), width + 1, &e.note));
    }
    lines.push(BLOCK_END.to_string());
    lines
}

fn format_line(ip: &str, host: &str, width: usize, note: &str) -> String {
    let mut line = format!("{ip:<width$}{host}");
    let clean_note = sanitize_note(note);
    if !clean_note.is_empty() {
        line.push_str("   # ");
        line.push_str(&clean_note);
    }
    line
}

/// Result of scanning outside-the-block lines for one-time import.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ImportPlan {
    pub entries: Vec<Entry>,
    pub before_indices: Vec<usize>,
    pub after_indices: Vec<usize>,
}

impl ImportPlan {
    /// Remove the planned lines from `file` so they are not duplicated after
    /// moving them into the DashBeam block.
    pub fn strip_from(&self, file: &HostsFile) -> HostsFile {
        let before_drop: HashSet<usize> = self.before_indices.iter().copied().collect();
        let after_drop: HashSet<usize> = self.after_indices.iter().copied().collect();
        HostsFile {
            before: file
                .before
                .iter()
                .enumerate()
                .filter(|(i, _)| !before_drop.contains(i))
                .map(|(_, l)| l.clone())
                .collect(),
            block: file.block.clone(),
            after: file
                .after
                .iter()
                .enumerate()
                .filter(|(i, _)| !after_drop.contains(i))
                .map(|(_, l)| l.clone())
                .collect(),
            crlf: file.crlf,
        }
    }
}

/// Inspect the lines outside the DashBeam block and plan which user entries can
/// be safely moved into the block.
///
/// Guarantees that every entry in the returned plan satisfies [`validate`]:
/// - OS defaults (`localhost`, `broadcasthost`, `ip6-*`, etc.) are never moved.
/// - Lines containing invalid IPs (or zone-scoped link-local IPv6), invalid /
///   single-label hostnames, or mixed system+user hostnames stay untouched.
/// - Multi-hostname lines (`1.2.3.4 a.test b.test`) expand into one `Entry` per
///   hostname so no alias is lost.
/// - Hostnames that already appear more than once actively outside the block or
///   collide with `existing_managed` are skipped so moving never creates an
///   inconsistent or duplicate state.
pub fn plan_import(file: &HostsFile, existing_managed: &[Entry]) -> ImportPlan {
    let mut active_counts: HashMap<String, usize> = HashMap::new();
    for line in file.before.iter().chain(file.after.iter()) {
        for m in parse_mappings(line) {
            if m.enabled {
                *active_counts.entry(canonical_host(&m.host)).or_insert(0) += 1;
            }
        }
    }

    let mut seen: HashSet<String> = existing_managed
        .iter()
        .map(|e| canonical_host(&e.host))
        .collect();

    let mut plan = ImportPlan::default();

    let mut consider = |line: &str, idx: usize, is_before: bool| {
        let mappings = parse_mappings(line);
        if mappings.is_empty() {
            return;
        }
        let mut line_hosts = HashSet::new();
        for m in &mappings {
            let canonical = canonical_host(&m.host);
            if !is_ip(&m.ip)
                || is_system_default(&canonical)
                || !is_hostname(&m.host)
                || seen.contains(&canonical)
                || !line_hosts.insert(canonical.clone())
            {
                return;
            }
            if m.enabled && active_counts.get(&canonical).copied().unwrap_or(0) > 1 {
                return;
            }
            // If an uncommented line elsewhere already defines this hostname, do
            // not import a commented-out duplicate of it into the managed block.
            if !m.enabled && active_counts.get(&canonical).copied().unwrap_or(0) > 0 {
                return;
            }
        }

        for h in line_hosts {
            seen.insert(h);
        }
        if is_before {
            plan.before_indices.push(idx);
        } else {
            plan.after_indices.push(idx);
        }
        for m in mappings {
            plan.entries.push(Entry {
                ip: m.ip,
                host: m.host,
                note: m.note,
                group: String::new(),
                enabled: m.enabled,
                imported: true,
            });
        }
    };

    for (idx, line) in file.before.iter().enumerate() {
        consider(line, idx, true);
    }
    for (idx, line) in file.after.iter().enumerate() {
        consider(line, idx, false);
    }

    plan
}

/// Whether a hostname belongs to the operating system's own default setup and
/// must never be moved or edited.
pub fn is_system_default(host: &str) -> bool {
    let h = canonical_host(host);
    matches!(
        h.as_str(),
        "localhost"
            | "localhost.localdomain"
            | "localhost4"
            | "localhost4.localdomain4"
            | "localhost6"
            | "localhost6.localdomain6"
            | "broadcasthost"
            | "ip6-localhost"
            | "ip6-loopback"
            | "ip6-localnet"
            | "ip6-mcastprefix"
            | "ip6-allnodes"
            | "ip6-allrouters"
            | "ip6-allhosts"
            | "0.0.0.0"
    ) || h.ends_with(".localhost")
}

/// Result of validating a list of entries before it is written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ValidationError {
    InvalidAddress(String),
    ReservedHostname(String),
    InvalidHostname(String),
    DuplicateInList(String),
    /// The hostname is defined outside the DashBeam block, so writing it would
    /// create a second definition.
    DefinedOutsideBlock(String),
}

/// Check `entries` against themselves and the rest of the file.
pub fn validate(entries: &[Entry], file: &HostsFile) -> Result<(), ValidationError> {
    let outside: HashSet<String> = file.hosts_outside_block().into_iter().collect();
    let mut seen: HashSet<String> = HashSet::new();
    for e in entries {
        let ip = e.ip.trim();
        let host = e.host.trim().to_ascii_lowercase();
        let canonical = canonical_host(&host);
        if !is_ip(ip) {
            return Err(ValidationError::InvalidAddress(e.ip.clone()));
        }
        if is_system_default(&canonical) {
            return Err(ValidationError::ReservedHostname(canonical));
        }
        if !is_hostname(&host) {
            return Err(ValidationError::InvalidHostname(e.host.clone()));
        }
        if !seen.insert(canonical.clone()) {
            return Err(ValidationError::DuplicateInList(canonical));
        }
        if outside.contains(&canonical) {
            return Err(ValidationError::DefinedOutsideBlock(canonical));
        }
    }
    Ok(())
}

/// Strict IPv4 or IPv6 address accepted in DashBeam entries.
pub fn is_ip(s: &str) -> bool {
    s.parse::<IpAddr>().is_ok()
}

/// IP address syntax tolerated when reading arbitrary lines from the system
/// `hosts` file (includes link-local IPv6 zone suffixes like `fe80::1%lo0`).
fn is_ip_in_hosts(s: &str) -> bool {
    if is_ip(s) {
        return true;
    }
    if let Some((addr, zone)) = s.split_once('%') {
        return !zone.is_empty() && addr.parse::<Ipv6Addr>().is_ok();
    }
    false
}

/// Hostnames as they may appear in a `hosts` file: letters, digits, hyphens and
/// underscores, separated by dots, at least two labels, and a final label of at
/// least two letters. A single trailing dot is accepted.
pub fn is_hostname(s: &str) -> bool {
    let s = s.strip_suffix('.').unwrap_or(s);
    if s.is_empty() || s.len() > 253 {
        return false;
    }
    let labels: Vec<&str> = s.split('.').collect();
    if labels.len() < 2 {
        return false;
    }
    let valid_label = |l: &str| {
        !l.is_empty()
            && l.len() <= 63
            && !l.starts_with('-')
            && !l.ends_with('-')
            && l.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    };
    labels.iter().all(|l| valid_label(l))
        && labels[labels.len() - 1]
            .bytes()
            .all(|b| b.is_ascii_alphabetic())
        && labels[labels.len() - 1].len() >= 2
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(ip: &str, host: &str) -> Entry {
        Entry {
            ip: ip.to_string(),
            host: host.to_string(),
            note: String::new(),
            group: String::new(),
            enabled: true,
            imported: false,
        }
    }

    const SYSTEM: &str = "127.0.0.1\tlocalhost\n255.255.255.255\tbroadcasthost\n::1\tlocalhost\n";
    const SYSTEM_LINES: [&str; 4] = [
        "127.0.0.1\tlocalhost",
        "255.255.255.255\tbroadcasthost",
        "::1\tlocalhost",
        "",
    ];

    #[test]
    fn parses_a_file_without_a_block() {
        let f = parse(SYSTEM);
        assert!(!f.has_block());
        assert_eq!(f.before, SYSTEM_LINES);
        assert!(f.after.is_empty());
    }

    #[test]
    fn parses_a_file_with_a_block_and_keeps_either_side() {
        let text = format!(
            "{SYSTEM}\n# a comment\n{BLOCK_BEGIN}\n10.0.0.9  old.example\n{BLOCK_END}\n# trailing\n"
        );
        let f = parse(&text);
        assert!(f.has_block());
        assert_eq!(
            f.before,
            vec![
                "127.0.0.1\tlocalhost",
                "255.255.255.255\tbroadcasthost",
                "::1\tlocalhost",
                "",
                "# a comment"
            ]
        );
        assert_eq!(
            f.block,
            vec![BLOCK_BEGIN, "10.0.0.9  old.example", BLOCK_END]
        );
        assert_eq!(f.after, vec!["# trailing", ""]);
    }

    #[test]
    fn preserves_crlf_line_endings() {
        let original = format!(
            "127.0.0.1\tlocalhost\r\n\r\n{BLOCK_BEGIN}\r\n10.0.0.9  old.example\r\n{BLOCK_END}\r\n"
        );
        let f = parse(&original);
        assert!(f.crlf);
        assert_eq!(f.render(&[entry("10.0.0.9", "old.example")]), original);
    }

    #[test]
    fn a_damaged_block_is_treated_as_no_block() {
        let f = parse(&format!("{SYSTEM}{BLOCK_END}\n"));
        assert!(!f.has_block());
        let f = parse(&format!("{SYSTEM}{BLOCK_BEGIN}\n10.0.0.9  a.example\n"));
        assert!(!f.has_block());
        assert_eq!(f.before.len(), 6);
    }

    #[test]
    fn render_leaves_everything_outside_the_block_untouched() {
        let original = format!(
            "# Header\n{SYSTEM}# a comment\n\n{BLOCK_BEGIN}\n10.0.0.9  old.example\n{BLOCK_END}\n\n# tail\n"
        );
        let f = parse(&original);
        let out = f.render(&[entry("10.0.0.9", "old.example")]);
        assert_eq!(
            out, original,
            "rewriting unchanged entries must give the same text"
        );
    }

    #[test]
    fn render_appends_a_block_when_there_is_none() {
        let f = parse(SYSTEM);
        let out = f.render(&[entry("127.0.0.1", "app.local.test")]);
        assert!(out.starts_with(SYSTEM));
        assert!(out.contains(BLOCK_BEGIN));
        assert!(out.ends_with(&format!("{BLOCK_END}\n")));
        assert_eq!(parse(&out).before, parse(SYSTEM).before);
        // Re-rendering must be idempotent.
        assert_eq!(
            parse(&out).render(&[entry("127.0.0.1", "app.local.test")]),
            out
        );
    }

    #[test]
    fn disabled_entries_are_written_as_comments_and_read_back() {
        let mut e = entry("10.0.0.9", "old.example");
        e.enabled = false;
        let block = render_block(&[entry("127.0.0.1", "a.example"), e]);
        assert_eq!(block[1], "127.0.0.1  a.example");
        assert_eq!(block[2], "# 10.0.0.9  old.example");
        assert_eq!(
            entries_in_block(&block).unwrap(),
            vec![
                BlockEntry {
                    ip: "127.0.0.1".to_string(),
                    host: "a.example".to_string(),
                    enabled: true,
                    note: String::new(),
                },
                BlockEntry {
                    ip: "10.0.0.9".to_string(),
                    host: "old.example".to_string(),
                    enabled: false,
                    note: String::new(),
                }
            ]
        );
    }

    #[test]
    fn notes_are_written_as_a_trailing_comment_and_sanitized() {
        let mut e = entry("127.0.0.1", "app.local.test");
        e.note = "local frontend\n0.0.0.0 evil.example".to_string();
        assert_eq!(
            render_block(&[e])[1],
            "127.0.0.1  app.local.test   # local frontend 0.0.0.0 evil.example"
        );
    }

    #[test]
    fn import_moves_user_entries_including_multi_host_and_skips_system_and_invalid() {
        let text = format!(
            "{SYSTEM}\
            fe80::1%lo0\tlocalhost\n\
            fe00::0\tip6-localnet\n\
            ff00::0\tip6-mcastprefix\n\
            ff02::1\tip6-allnodes\n\
            ff02::2\tip6-allrouters\n\
            ff02::3\tip6-allhosts\n\
            127.0.1.1\tmy-workstation\n\
            # 127.0.0.1 is the local loopback\n\
            10.0.0.5  build.corp.example  # intranet\n\
            \n\
            # 10.0.0.6  retired.example\n\
            1.2.3.4  two.example  alias.example\n"
        );
        let f = parse(&text);
        let plan = plan_import(&f, &[]);
        let hosts: Vec<&str> = plan.entries.iter().map(|e| e.host.as_str()).collect();
        assert_eq!(
            hosts,
            vec![
                "build.corp.example",
                "retired.example",
                "two.example",
                "alias.example"
            ]
        );
        assert_eq!(plan.entries[0].note, "intranet");
        assert!(plan.entries.iter().all(|e| e.imported));
        assert!(!plan.entries[1].enabled);
        assert_eq!(plan.before_indices.len(), 3);

        // Every imported entry must pass validation against the stripped file.
        let rest = plan.strip_from(&f);
        assert_eq!(validate(&plan.entries, &rest), Ok(()));
    }

    #[test]
    fn commented_line_outside_block_does_not_trigger_defined_outside() {
        let text = format!("{SYSTEM}# 10.0.0.5  commented.example\n{BLOCK_BEGIN}\n{BLOCK_END}\n");
        let f = parse(&text);
        assert_eq!(
            validate(&[entry("127.0.0.1", "commented.example")], &f),
            Ok(())
        );
    }

    #[test]
    fn validation_rejects_each_kind_of_problem() {
        let text = format!("{SYSTEM}10.0.0.5  outside.example  outside-alias.example\n{BLOCK_BEGIN}\n{BLOCK_END}\n");
        let f = parse(&text);
        assert_eq!(
            validate(&[entry("999.1.1.1", "a.example")], &f),
            Err(ValidationError::InvalidAddress("999.1.1.1".into()))
        );
        assert_eq!(
            validate(&[entry("01.2.3.4", "a.example")], &f),
            Err(ValidationError::InvalidAddress("01.2.3.4".into()))
        );
        assert_eq!(
            validate(&[entry("127.0.0.1", "not a host")], &f),
            Err(ValidationError::InvalidHostname("not a host".into()))
        );
        assert_eq!(
            validate(
                &[
                    entry("127.0.0.1", "a.example"),
                    entry("10.0.0.1", "A.example.")
                ],
                &f
            ),
            Err(ValidationError::DuplicateInList("a.example".into()))
        );
        assert_eq!(
            validate(&[entry("127.0.0.1", "outside.example")], &f),
            Err(ValidationError::DefinedOutsideBlock(
                "outside.example".into()
            ))
        );
        assert_eq!(
            validate(&[entry("127.0.0.1", "outside-alias.example")], &f),
            Err(ValidationError::DefinedOutsideBlock(
                "outside-alias.example".into()
            ))
        );
        assert_eq!(
            validate(&[entry("127.0.0.1", "localhost")], &f),
            Err(ValidationError::ReservedHostname("localhost".into()))
        );
        assert_eq!(
            validate(&[entry("127.0.0.1", "app.localhost")], &f),
            Err(ValidationError::ReservedHostname("app.localhost".into()))
        );
        assert_eq!(validate(&[entry("::1", "ipv6.local.test")], &f), Ok(()));
    }

    #[test]
    fn hostnames_are_validated_like_a_hosts_file() {
        for good in [
            "app.local.test",
            "my-site.example",
            "a_b.example",
            "example.com",
            "xn--bcher-kva.example",
            "shop.admin.test.",
        ] {
            assert!(is_hostname(good), "{good} should be accepted");
        }
        for bad in [
            "",
            "localhost",
            "a.b",
            "-lead.example",
            "bad..example",
            "under_score",
            "trailing-.example",
            "example.123",
        ] {
            assert!(!is_hostname(bad), "{bad} should be rejected");
        }
    }

    #[test]
    fn shared_parity_vectors_match_frontend_rules() {
        let raw = include_str!("../../frontend/src/lib/hosts-parity-vectors.json");
        let v: serde_json::Value = serde_json::from_str(raw).unwrap();

        for case in v["ip"].as_array().unwrap() {
            let input = case["input"].as_str().unwrap();
            let valid = case["valid"].as_bool().unwrap();
            assert_eq!(is_ip(input), valid, "is_ip parity mismatch for {input:?}");
        }

        for case in v["reservedHostname"].as_array().unwrap() {
            let input = case["input"].as_str().unwrap();
            let reserved = case["reserved"].as_bool().unwrap();
            assert_eq!(
                is_system_default(input),
                reserved,
                "is_system_default parity mismatch for {input:?}"
            );
        }

        for case in v["hostname"].as_array().unwrap() {
            let input = case["input"].as_str().unwrap();
            let valid = case["valid"].as_bool().unwrap();
            assert_eq!(
                is_hostname(input),
                valid,
                "is_hostname parity mismatch for {input:?}"
            );
        }

        for case in v["canonicalHost"].as_array().unwrap() {
            let input = case["input"].as_str().unwrap();
            let expected = case["expected"].as_str().unwrap();
            assert_eq!(
                canonical_host(input),
                expected,
                "canonical_host parity mismatch for {input:?}"
            );
        }

        for case in v["sanitizeNote"].as_array().unwrap() {
            let input = case["input"].as_str().unwrap();
            let expected = case["expected"].as_str().unwrap();
            assert_eq!(
                sanitize_note(input),
                expected,
                "sanitize_note parity mismatch for {input:?}"
            );
        }
    }

    #[test]
    fn handles_utf8_bom_on_mapping_and_block_begin() {
        // BOM on first user mapping line (common on Windows Notepad hosts files).
        let bom_mapping = "\u{feff}10.0.0.5  win.corp.example\n127.0.0.1\tlocalhost\n";
        let f = parse(bom_mapping);
        assert_eq!(f.user_hosts_outside_block(), vec!["win.corp.example"]);
        let plan = plan_import(&f, &[]);
        assert_eq!(plan.entries.len(), 1);
        assert_eq!(plan.entries[0].host, "win.corp.example");

        // BOM directly ahead of BLOCK_BEGIN.
        let bom_block = format!("\u{feff}{BLOCK_BEGIN}\n127.0.0.1  a.example\n{BLOCK_END}\n");
        let f = parse(&bom_block);
        assert!(f.has_block());
        let parsed = entries_in_block(&f.block).unwrap();
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].host, "a.example");
    }

    #[test]
    fn normalize_entries_strips_trailing_dot_and_sanitizes_fields() {
        let mut raw = entry("  127.0.0.1  ", "  App.Local.Test.  ");
        raw.note = "first\r\nsecond\tthird".into();
        raw.group = "  Dev\nGroup  ".into();
        let normalized = normalize_entries(&[raw]);
        assert_eq!(normalized.len(), 1);
        assert_eq!(normalized[0].ip, "127.0.0.1");
        assert_eq!(normalized[0].host, "app.local.test");
        assert_eq!(normalized[0].note, "first  second third");
        assert_eq!(normalized[0].group, "Dev Group");
    }

    #[test]
    fn import_plan_handles_after_block_duplicates_and_safety_filters() {
        let text = format!(
            "{SYSTEM}\
            10.0.0.1  dup.example\n\
            10.0.0.2  dup.example\n\
            10.0.0.3  active.example\n\
            # 10.0.0.4  active.example\n\
            10.0.0.5  already.example\n\
            10.0.0.6  localhost  mixed.example\n\
            ## 10.0.0.7  double-comment.example\n\
            # 10.0.0.8  paused-a.example  paused-b.example  # paused pair\n\
            {BLOCK_BEGIN}\n\
            127.0.0.1  already.example\n\
            {BLOCK_END}\n\
            10.0.0.9  after-block.example  # trailing # hash\n"
        );
        let f = parse(&text);
        let plan = plan_import(&f, &[entry("127.0.0.1", "already.example")]);

        let hosts: Vec<(&str, bool, &str)> = plan
            .entries
            .iter()
            .map(|e| (e.host.as_str(), e.enabled, e.note.as_str()))
            .collect();
        assert_eq!(
            hosts,
            vec![
                ("active.example", true, ""),
                ("paused-a.example", false, "paused pair"),
                ("paused-b.example", false, "paused pair"),
                ("after-block.example", true, "trailing # hash"),
            ]
        );
        assert_eq!(plan.before_indices.len(), 2);
        assert_eq!(plan.after_indices.len(), 1);

        // Stripping planned lines leaves ambiguous / unsafe / double-comment lines intact.
        let stripped = plan.strip_from(&f);
        let rendered = stripped.render(&plan.entries);
        assert!(rendered.contains("10.0.0.1  dup.example"));
        assert!(rendered.contains("10.0.0.2  dup.example"));
        assert!(rendered.contains("# 10.0.0.4  active.example"));
        assert!(rendered.contains("10.0.0.6  localhost  mixed.example"));
        assert!(rendered.contains("## 10.0.0.7  double-comment.example"));
        assert_eq!(rendered.matches("after-block.example").count(), 1);
        assert_eq!(validate(&plan.entries, &stripped), Ok(()));
    }

    #[test]
    fn entries_in_block_and_lossy_handle_manual_comments_and_multi_host_lines() {
        let block = vec![
            BLOCK_BEGIN.to_string(),
            String::new(),
            "# manual note added by another tool".to_string(),
            "127.0.0.1  one.example  two.example  # pair".to_string(),
            "# 10.0.0.2  off.example".to_string(),
            BLOCK_END.to_string(),
        ];
        // Strict parser rejects the manual comment line inside the block.
        assert!(entries_in_block(&block).is_none());

        // Lossy parser recovers every mapping without losing aliases or disabled items.
        let recovered = entries_in_block_lossy(&block);
        assert_eq!(recovered.len(), 3);
        assert_eq!(recovered[0].host, "one.example");
        assert_eq!(recovered[0].note, "pair");
        assert_eq!(recovered[1].host, "two.example");
        assert_eq!(recovered[1].note, "pair");
        assert_eq!(recovered[2].host, "off.example");
        assert!(!recovered[2].enabled);
    }

    #[test]
    fn render_empty_entries_keeps_clean_empty_block_and_round_trips() {
        let f = parse(SYSTEM);
        let with_empty = f.render(&[]);
        assert!(with_empty.starts_with(SYSTEM));
        assert!(with_empty.contains(&format!("{BLOCK_BEGIN}\n{BLOCK_END}\n")));

        let parsed = parse(&with_empty);
        assert!(parsed.has_block());
        assert_eq!(entries_in_block(&parsed.block), Some(Vec::new()));
        assert_eq!(parsed.render(&[]), with_empty);
    }

    #[test]
    fn render_appends_cleanly_to_file_without_trailing_newline() {
        let no_newline = "127.0.0.1\tlocalhost";
        let f = parse(no_newline);
        let out = f.render(&[entry("127.0.0.1", "app.local.test")]);
        assert!(out.starts_with("127.0.0.1\tlocalhost\n\n"));
        assert!(out.ends_with(&format!("{BLOCK_END}\n")));
        assert_eq!(
            parse(&out).render(&[entry("127.0.0.1", "app.local.test")]),
            out
        );
    }
}
