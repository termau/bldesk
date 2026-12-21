//! SSH target validation, argv construction, shell quoting, native terminal launcher
//! builders, and SSH key-path metadata/associations (port of BLDesk's `src/shared/ssh.ts`,
//! `src/main/terminal.ts`, `src/shared/sshKeyNames.ts`, `src/main/sshKeyFiles.ts`,
//! `src/renderer/src/lib/sshKeyAssociations.ts`, and proven Spike 1 `ssh.rs`).
//!
//! Security invariants:
//! - Only ever builds `ssh` argv vectors via [`ssh_argv`] — never interpolates into a shell.
//! - Broadcast commands are passed as OpenSSH's post-auth `remote_command` argument, never keystrokes.
//! - Never opens or reads private key contents; stores paths and metadata only.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use base64::Engine as _;
use serde::{Deserialize, Serialize};

/// Target shell quoting flavour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShellFlavour {
    Posix,
    Win32,
}

/// Connection options for an embedded or native SSH session.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SshTarget {
    pub host: String,
    pub username: Option<String>,
    pub port: Option<u16>,
    pub private_key_path: Option<String>,
}

impl SshTarget {
    pub fn new(host: impl Into<String>) -> Self {
        Self {
            host: host.into(),
            username: None,
            port: None,
            private_key_path: None,
        }
    }

    pub fn user(mut self, username: impl Into<String>) -> Self {
        self.username = Some(username.into());
        self
    }

    pub fn port(mut self, port: u16) -> Self {
        self.port = Some(port);
        self
    }

    pub fn key(mut self, path: impl Into<String>) -> Self {
        self.private_key_path = Some(path.into());
        self
    }
}

/// Metadata-only representation of a local SSH key (never stores private key contents).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalSshKeyMeta {
    pub name: String,
    pub private_key_path: String,
    pub public_key: String,
}

/// Non-sensitive session metadata permitted in persisted tab-restore storage.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RememberedSession {
    pub server_id: Option<i64>,
    pub server_name: String,
    pub host: String,
    pub username: String,
}

impl RememberedSession {
    pub fn sanitize_list(items: Vec<Self>) -> Vec<Self> {
        items
            .into_iter()
            .take(32)
            .filter(|s| {
                validate_ssh_target(&SshTarget {
                    host: s.host.clone(),
                    username: Some(s.username.clone()),
                    port: None,
                    private_key_path: None,
                })
                .is_ok()
            })
            .collect()
    }
}

/// Built native terminal command ready for execution or inspection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalCommand {
    pub terminal_name: String,
    pub program: String,
    pub args: Vec<String>,
}

fn is_label_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn is_label_inner_char(b: u8) -> bool {
    is_label_char(b) || b == b'-'
}

/// RFC 1123 hostname labels plus `_` (common on LANs, accepted by OpenSSH).
pub fn is_valid_hostname(host: &str) -> bool {
    if host.is_empty() || host.len() > 253 {
        return false;
    }
    let trimmed = host.strip_suffix('.').unwrap_or(host);
    if trimmed.is_empty() {
        return false;
    }
    trimmed.split('.').all(|label| {
        let bytes = label.as_bytes();
        if bytes.is_empty() || bytes.len() > 63 {
            return false;
        }
        is_label_char(bytes[0])
            && is_label_char(bytes[bytes.len() - 1])
            && bytes.iter().all(|&b| is_label_inner_char(b))
    })
}

pub fn is_valid_ipv4(host: &str) -> bool {
    let mut parts = host.split('.');
    let mut count = 0;
    for part in parts.by_ref() {
        if part.is_empty() || part.len() > 3 || !part.bytes().all(|b| b.is_ascii_digit()) {
            return false;
        }
        let Ok(n) = part.parse::<u16>() else {
            return false;
        };
        if n > 255 {
            return false;
        }
        count += 1;
    }
    count == 4
}

fn is_hex_group(g: &str) -> bool {
    !g.is_empty() && g.len() <= 4 && g.bytes().all(|b| b.is_ascii_hexdigit())
}

fn is_valid_zone(zone: &str) -> bool {
    !zone.is_empty()
        && zone.len() <= 32
        && zone
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// Bare IPv6, optionally with a `%zone` suffix; embedded IPv4 allowed only last.
pub fn is_valid_ipv6(host: &str) -> bool {
    let addr = if let Some((base, zone)) = host.split_once('%') {
        if !is_valid_zone(zone) {
            return false;
        }
        base
    } else {
        host
    };
    if !addr
        .bytes()
        .all(|b| b.is_ascii_hexdigit() || b == b':' || b == b'.')
    {
        return false;
    }
    let double_colons = addr.matches("::").count();
    if double_colons > 1 {
        return false;
    }
    let (head, tail) = if let Some((h, t)) = addr.split_once("::") {
        (h, Some(t))
    } else {
        (addr, None)
    };
    let parse_groups = |s: &str, ipv4_allowed_last: bool| -> Option<usize> {
        if s.is_empty() {
            return Some(0);
        }
        let groups: Vec<&str> = s.split(':').collect();
        let mut count = 0;
        for (i, g) in groups.iter().enumerate() {
            if g.contains('.') {
                if !ipv4_allowed_last || i + 1 != groups.len() || !is_valid_ipv4(g) {
                    return None;
                }
                count += 2;
            } else if is_hex_group(g) {
                count += 1;
            } else {
                return None;
            }
        }
        Some(count)
    };
    let Some(head_count) = parse_groups(head, tail.is_none()) else {
        return false;
    };
    match tail {
        None => head_count == 8,
        Some(t) => parse_groups(t, true).is_some_and(|tail_count| head_count + tail_count <= 7),
    }
}

/// Returns the canonical bare host for OpenSSH `user@host` argv, or `None` if invalid.
/// IPv6 comes back without brackets (OpenSSH rejects `user@[::1]`).
pub fn normalise_ssh_host(raw: &str) -> Option<String> {
    let host = raw.trim();
    if host.starts_with('[') || host.ends_with(']') {
        let inner = host.strip_prefix('[')?.strip_suffix(']')?;
        return is_valid_ipv6(inner).then(|| inner.to_owned());
    }
    if host.contains(':') {
        return is_valid_ipv6(host).then(|| host.to_owned());
    }
    if !host.is_empty() && host.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        return is_valid_ipv4(host).then(|| host.to_owned());
    }
    is_valid_hostname(host).then(|| host.to_owned())
}

/// Host formatted for an `ssh://` URI: IPv6 bracketed, zone delimiter percent-encoded (RFC 6874).
pub fn ssh_uri_host(raw: &str) -> Option<String> {
    let host = normalise_ssh_host(raw)?;
    if host.contains(':') {
        Some(format!("[{}]", host.replace('%', "%25")))
    } else {
        Some(host)
    }
}

fn is_valid_username(user: &str) -> bool {
    let bytes = user.as_bytes();
    if bytes.is_empty() || bytes.len() > 64 {
        return false;
    }
    let first = bytes[0];
    let first_ok = first.is_ascii_alphanumeric() || first == b'.' || first == b'_';
    first_ok
        && bytes
            .iter()
            .all(|&b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

fn has_control_chars(s: &str) -> bool {
    s.bytes().any(|b| b < 0x20 || b == 0x7f)
}

/// Validates an [`SshTarget`], returning `Err(reason)` if it cannot safely become an `ssh` argv.
pub fn validate_ssh_target(target: &SshTarget) -> Result<(), String> {
    let raw = target.host.trim();
    if raw.is_empty() {
        return Err("No host given.".to_owned());
    }
    if normalise_ssh_host(raw).is_none() {
        return Err(format!("\"{raw}\" is not a valid hostname or IP address."));
    }
    let user = target.username.as_deref().unwrap_or("root");
    if !is_valid_username(user) {
        return Err(format!("\"{user}\" is not a valid SSH username."));
    }
    if let Some(port) = target.port
        && port == 0
    {
        return Err("Port 0 is out of range.".to_owned());
    }
    if let Some(key) = &target.private_key_path {
        if key.trim().is_empty() {
            return Err("The private key path is empty.".to_owned());
        }
        if has_control_chars(key) {
            return Err("The private key path contains control characters.".to_owned());
        }
    }
    Ok(())
}

/// Validates a broadcast remote command (matches BLDesk `src/main/pty.ts`).
pub fn validate_remote_command(cmd: &str) -> Result<(), String> {
    if cmd.trim().is_empty() || cmd.len() > 32_768 || cmd.contains('\0') {
        return Err("Broadcast command must contain 1–32768 characters and no NUL.".to_owned());
    }
    Ok(())
}

/// Validates terminal grid dimensions (matches BLDesk `src/main/pty.ts`).
pub fn validate_dimensions(cols: u16, rows: u16) -> Result<(), String> {
    if !(2..=1000).contains(&cols) || !(1..=1000).contains(&rows) {
        return Err(
            "Terminal dimensions must be whole numbers: 2–1000 columns, 1–1000 rows.".to_owned(),
        );
    }
    Ok(())
}

/// Builds `["ssh", "-p", port, "-i", key, "-o", "IdentitiesOnly=yes", "user@host", remote_cmd?]`
/// as an explicit argv vector — never a shell string.
pub fn ssh_argv(target: &SshTarget, remote_command: Option<&str>) -> Result<Vec<String>, String> {
    validate_ssh_target(target)?;
    if let Some(cmd) = remote_command {
        validate_remote_command(cmd)?;
    }
    let user = target.username.as_deref().unwrap_or("root");
    let host = normalise_ssh_host(&target.host)
        .ok_or_else(|| "Invalid SSH host after validation.".to_owned())?;
    let mut argv = vec!["ssh".to_owned()];
    if let Some(port) = target.port {
        argv.push("-p".to_owned());
        argv.push(port.to_string());
    }
    if let Some(key) = &target.private_key_path {
        argv.push("-i".to_owned());
        argv.push(key.clone());
        argv.push("-o".to_owned());
        argv.push("IdentitiesOnly=yes".to_owned());
    }
    argv.push(format!("{user}@{host}"));
    if let Some(cmd) = remote_command {
        argv.push(cmd.to_owned());
    }
    Ok(argv)
}

/// POSIX single-quote a word so it survives `sh -c`.
pub fn sh_quote(word: &str) -> String {
    format!("'{}'", word.replace('\'', "'\\''"))
}

/// PowerShell single-quote a word (doubling ASCII and typographic single quotes).
pub fn ps_quote(word: &str) -> String {
    let mut out = String::with_capacity(word.len() + 2);
    out.push('\'');
    for ch in word.chars() {
        out.push(ch);
        if matches!(ch, '\'' | '\u{2018}' | '\u{2019}' | '\u{201A}' | '\u{201B}') {
            out.push(ch);
        }
    }
    out.push('\'');
    out
}

/// `sh -c` body that runs `argv`, then execs the user's shell so the window stays open.
pub fn keep_open_script(argv: &[String]) -> String {
    let ssh = argv
        .iter()
        .map(|w| sh_quote(w))
        .collect::<Vec<_>>()
        .join(" ");
    format!("{ssh}; s=\"${{SHELL:-sh}}\"; case \"$s\" in /*) ;; */*) s=sh ;; esac; exec \"$s\"")
}

/// AppleScript that opens `argv` in iTerm2 (new tab if window exists, else new window).
pub fn iterm2_script(argv: &[String]) -> String {
    let command = format!("sh -c {}", sh_quote(&keep_open_script(argv)));
    let escaped = command.replace('\\', "\\\\").replace('"', "\\\"");
    let literal = format!("\"{escaped}\"");
    format!(
        "tell application \"iTerm\"\n  activate\n  try\n    tell current window to create tab with default profile command {literal}\n  on error\n    create window with default profile command {literal}\n  end try\nend tell"
    )
}

fn is_posix_safe(word: &str) -> bool {
    !word.is_empty()
        && word.bytes().all(|b| {
            b.is_ascii_alphanumeric()
                || matches!(
                    b,
                    b'@' | b'%' | b'+' | b'=' | b':' | b',' | b'.' | b'/' | b'_' | b'-'
                )
        })
}

fn is_ps_safe(word: &str) -> bool {
    !word.is_empty()
        && word
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// Human-readable command line quoted for the target shell.
pub fn format_ssh_command(target: &SshTarget, flavour: ShellFlavour) -> Result<String, String> {
    let argv = ssh_argv(target, None)?;
    Ok(argv
        .into_iter()
        .map(|w| match flavour {
            ShellFlavour::Win32 => {
                if is_ps_safe(&w) {
                    w
                } else {
                    ps_quote(&w)
                }
            }
            ShellFlavour::Posix => {
                if is_posix_safe(&w) {
                    w
                } else {
                    sh_quote(&w)
                }
            }
        })
        .collect::<Vec<_>>()
        .join(" "))
}

/// Builds candidate Linux terminal launcher commands in BLDesk's preference order.
pub fn linux_terminal_commands(target: &SshTarget) -> Result<Vec<TerminalCommand>, String> {
    let argv = ssh_argv(target, None)?;
    let script = keep_open_script(&argv);
    let inner = ["sh".to_owned(), "-c".to_owned(), script];

    let specs: &[(&str, &[&str])] = &[
        ("konsole", &["-e"]),
        ("kitty", &[]),
        ("alacritty", &["-e"]),
        ("wezterm", &["start", "--"]),
        ("ghostty", &["-e"]),
        ("foot", &[]),
        ("gnome-terminal", &["--"]),
        ("xfce4-terminal", &["-x"]),
        ("x-terminal-emulator", &["-e"]),
        ("xterm", &["-e"]),
    ];

    Ok(specs
        .iter()
        .map(|(name, prefix)| {
            let mut args: Vec<String> = prefix.iter().map(|s| (*s).to_owned()).collect();
            args.extend(inner.iter().cloned());
            TerminalCommand {
                terminal_name: (*name).to_owned(),
                program: (*name).to_owned(),
                args,
            }
        })
        .collect())
}

/// Builds a macOS native terminal launcher command for a named terminal app.
pub fn mac_terminal_command(name: &str, target: &SshTarget) -> Result<TerminalCommand, String> {
    let argv = ssh_argv(target, None)?;
    let script = keep_open_script(&argv);
    match name.to_ascii_lowercase().as_str() {
        "ghostty" => Ok(TerminalCommand {
            terminal_name: "Ghostty".to_owned(),
            program: "open".to_owned(),
            args: vec![
                "-na".into(),
                "Ghostty.app".into(),
                "--args".into(),
                "-e".into(),
                "sh".into(),
                "-c".into(),
                script,
            ],
        }),
        "iterm2" | "iterm" => Ok(TerminalCommand {
            terminal_name: "iTerm2".to_owned(),
            program: "osascript".to_owned(),
            args: vec!["-e".into(), iterm2_script(&argv)],
        }),
        "warp" => {
            let ssh = argv
                .iter()
                .map(|w| sh_quote(w))
                .collect::<Vec<_>>()
                .join(" ");
            let encoded = percent_encode_component(&ssh);
            Ok(TerminalCommand {
                terminal_name: "Warp".to_owned(),
                program: "open".to_owned(),
                args: vec![format!("warp://action/new_tab?path=~&command={encoded}")],
            })
        }
        "kitty" => Ok(TerminalCommand {
            terminal_name: "kitty".to_owned(),
            program: "open".to_owned(),
            args: vec![
                "-na".into(),
                "kitty.app".into(),
                "--args".into(),
                "sh".into(),
                "-c".into(),
                script,
            ],
        }),
        "alacritty" => Ok(TerminalCommand {
            terminal_name: "Alacritty".to_owned(),
            program: "open".to_owned(),
            args: vec![
                "-na".into(),
                "Alacritty.app".into(),
                "--args".into(),
                "-e".into(),
                "sh".into(),
                "-c".into(),
                script,
            ],
        }),
        "wezterm" => Ok(TerminalCommand {
            terminal_name: "WezTerm".to_owned(),
            program: "open".to_owned(),
            args: vec![
                "-na".into(),
                "WezTerm.app".into(),
                "--args".into(),
                "start".into(),
                "--".into(),
                "sh".into(),
                "-c".into(),
                script,
            ],
        }),
        _ => {
            let escaped = script.replace('\\', "\\\\").replace('"', "\\\"");
            let applescript = format!(
                "tell application \"Terminal\"\n  activate\n  do script \"{escaped}\"\nend tell"
            );
            Ok(TerminalCommand {
                terminal_name: "Terminal.app".to_owned(),
                program: "osascript".to_owned(),
                args: vec!["-e".into(), applescript],
            })
        }
    }
}

/// Builds a Windows Terminal (`wt.exe new-tab`) launcher command escaping `;` as `\;`.
pub fn windows_terminal_command(target: &SshTarget) -> Result<TerminalCommand, String> {
    let argv = ssh_argv(target, None)?;
    let mut args = vec!["new-tab".to_owned()];
    args.extend(argv.into_iter().map(|a| a.replace(';', "\\;")));
    Ok(TerminalCommand {
        terminal_name: "Windows Terminal".to_owned(),
        program: "wt.exe".to_owned(),
        args,
    })
}

/// Builds a PowerShell fallback launcher command using UTF-16LE base64 `-EncodedCommand`.
pub fn windows_powershell_command(
    powershell_exe: &str,
    target: &SshTarget,
) -> Result<TerminalCommand, String> {
    let argv = ssh_argv(target, None)?;
    let script = format!(
        "& {}",
        argv.iter()
            .map(|w| ps_quote(w))
            .collect::<Vec<_>>()
            .join(" ")
    );
    let mut utf16le = Vec::with_capacity(script.len() * 2);
    for unit in script.encode_utf16() {
        utf16le.extend_from_slice(&unit.to_le_bytes());
    }
    let encoded = base64::engine::general_purpose::STANDARD.encode(utf16le);
    Ok(TerminalCommand {
        terminal_name: "PowerShell".to_owned(),
        program: "cmd.exe".to_owned(),
        args: vec![
            "/c".into(),
            "start".into(),
            String::new(),
            powershell_exe.to_owned(),
            "-NoLogo".into(),
            "-NoExit".into(),
            "-EncodedCommand".into(),
            encoded,
        ],
    })
}

/// Resolves an executable name on `PATH`.
pub fn find_on_path(name: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
        #[cfg(windows)]
        {
            let exe = dir.join(format!("{name}.exe"));
            if exe.is_file() {
                return Some(exe);
            }
        }
    }
    None
}

// ---------------------------------------------------------------------------
// SSH key names & metadata (never reads private key contents)
// ---------------------------------------------------------------------------

const RESERVED_SSH_FILES: &[&str] = &[
    "config",
    "known_hosts",
    "known_hosts.old",
    "authorized_keys",
    "authorized_keys2",
    "environment",
    "rc",
];

/// Validates a generated SSH key pair name (port of `src/shared/sshKeyNames.ts`).
pub fn validate_key_name(name: &str) -> Result<(), String> {
    if name.is_empty() {
        return Ok(());
    }
    let bytes = name.as_bytes();
    let ok = bytes.len() <= 100
        && bytes[0].is_ascii_alphanumeric()
        && bytes
            .iter()
            .all(|&b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'));
    if !ok {
        return Err(
            "Use letters, numbers, dots, dashes and underscores only, starting with a letter or number."
                .to_owned(),
        );
    }
    let lower = name.to_ascii_lowercase();
    if name.ends_with(".pub") || RESERVED_SSH_FILES.contains(&lower.as_str()) {
        return Err(format!(
            "\"{name}\" is a file OpenSSH uses. Choose another name."
        ));
    }
    Ok(())
}

/// Derives the key name from its `.pub` file name, stripping only the final `.pub` suffix.
pub fn key_name_from_public_file(file: &str) -> Option<&str> {
    let stem = file.strip_suffix(".pub")?;
    (!stem.is_empty()).then_some(stem)
}

/// Checks explicit key file paths using metadata (`stat`) ONLY — never reads private key contents.
pub fn existing_key_files(paths: &[String]) -> Result<Vec<LocalSshKeyMeta>, String> {
    if paths.len() > 10_000 {
        return Err("Invalid SSH key paths.".to_owned());
    }
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for path in paths {
        if path.len() > 32_768 || has_control_chars(path) || !Path::new(path).is_absolute() {
            return Err("Invalid SSH key paths.".to_owned());
        }
        if !seen.insert(path.as_str()) {
            continue;
        }
        if let Ok(meta) = std::fs::metadata(path)
            && meta.is_file()
        {
            let name = Path::new(path)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(path.as_str())
                .to_owned();
            out.push(LocalSshKeyMeta {
                name,
                private_key_path: path.clone(),
                public_key: String::new(),
            });
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// Per-profile SSH key & connect-address associations (paths only, never key bytes)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum KeyAssociationSource {
    Manual,
    Learned,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ConnectMode {
    #[default]
    Public,
    Name,
    Custom,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectAddress {
    pub mode: ConnectMode,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileKeyAssociations {
    #[serde(default)]
    pub associations: HashMap<i64, String>,
    #[serde(default)]
    pub sources: HashMap<i64, KeyAssociationSource>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_working: Option<String>,
    #[serde(default)]
    pub default_connect: ConnectMode,
    #[serde(default)]
    pub server_connect: HashMap<i64, ConnectAddress>,
}

impl ProfileKeyAssociations {
    /// Associates or clears a private key **path** for `server_id`.
    /// When `available_keys` is provided, stale paths no longer present are pruned.
    pub fn set_key(
        &mut self,
        server_id: i64,
        mut path: Option<String>,
        source: KeyAssociationSource,
        available_keys: Option<&[LocalSshKeyMeta]>,
    ) {
        if server_id <= 0 {
            return;
        }
        if let Some(local) = available_keys {
            let valid: HashSet<&str> = local
                .iter()
                .map(|k| k.private_key_path.as_str())
                .filter(|p| !p.is_empty())
                .collect();
            self.associations.retain(|id, p| {
                let keep = valid.contains(p.as_str());
                if !keep {
                    self.sources.remove(id);
                }
                keep
            });
            if self
                .last_working
                .as_deref()
                .is_some_and(|p| !valid.contains(p))
            {
                self.last_working = None;
            }
            if path.as_deref().is_some_and(|p| !valid.contains(p)) {
                path = None;
            }
        }
        match path {
            Some(p) if !p.trim().is_empty() => {
                if source == KeyAssociationSource::Learned {
                    self.last_working = Some(p.clone());
                }
                self.associations.insert(server_id, p);
                self.sources.insert(server_id, source);
            }
            _ => {
                self.associations.remove(&server_id);
                self.sources.remove(&server_id);
            }
        }
    }

    /// Resolves the best available key path for `server_id` (associated, else last working).
    pub fn resolve_key_for(
        &self,
        server_id: Option<i64>,
        local_keys: &[LocalSshKeyMeta],
    ) -> Option<String> {
        let valid: HashSet<&str> = local_keys
            .iter()
            .map(|k| k.private_key_path.as_str())
            .filter(|p| !p.is_empty())
            .collect();
        if let Some(id) = server_id
            && let Some(p) = self.associations.get(&id)
            && valid.contains(p.as_str())
        {
            return Some(p.clone());
        }
        if let Some(last) = &self.last_working
            && valid.contains(last.as_str())
        {
            return Some(last.clone());
        }
        None
    }

    pub fn set_server_connect(&mut self, server_id: i64, connect: Option<ConnectAddress>) {
        if server_id <= 0 {
            return;
        }
        match connect {
            Some(addr) => {
                self.server_connect.insert(server_id, addr);
            }
            None => {
                self.server_connect.remove(&server_id);
            }
        }
    }
}

pub(crate) fn percent_encode_component(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for b in input.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ssh_argv_and_target_validation() {
        let target = SshTarget::new("127.0.0.1")
            .user("root")
            .port(2222)
            .key("/tmp/key with spaces");
        let cmd = "printf \"%s\\n\" \"$(hostname)\"; exit 7";
        assert_eq!(
            ssh_argv(&target, Some(cmd)).unwrap(),
            vec![
                "ssh",
                "-p",
                "2222",
                "-i",
                "/tmp/key with spaces",
                "-o",
                "IdentitiesOnly=yes",
                "root@127.0.0.1",
                cmd,
            ]
        );
        assert_eq!(
            ssh_argv(&SshTarget::new("localhost"), None).unwrap(),
            vec!["ssh", "root@localhost"]
        );
        assert!(validate_ssh_target(&SshTarget::new("-oProxyCommand=bad")).is_err());
        assert_eq!(
            ssh_uri_host("fe80::1%eth0"),
            Some("[fe80::1%25eth0]".into())
        );
        assert_eq!(normalise_ssh_host("[::1]"), Some("::1".into()));
    }

    #[test]
    fn key_name_rules_match_bldesk() {
        assert_eq!(
            key_name_from_public_file("id_ed25519.pub"),
            Some("id_ed25519")
        );
        assert_eq!(
            key_name_from_public_file("my.pubkey.pub"),
            Some("my.pubkey")
        );
        assert_eq!(key_name_from_public_file("work.pub.pub"), Some("work.pub"));
        assert_eq!(
            key_name_from_public_file("a.pub-backup.pub"),
            Some("a.pub-backup")
        );
        assert_eq!(key_name_from_public_file("id_ed25519"), None);
        assert_eq!(key_name_from_public_file(".pub"), None);
        assert_eq!(key_name_from_public_file("known_hosts"), None);
        assert!(validate_key_name("known_hosts").is_err());
        assert!(validate_key_name("mykey.pub").is_err());
        assert!(validate_key_name("prod_ed25519").is_ok());
    }

    #[test]
    fn shell_quoting_and_native_launchers() {
        let awkward = [
            "a b",
            "it's",
            "q\"uote",
            "$HOME",
            "back\\slash",
            "semi;colon",
            "`tick`",
        ];
        let mut argv = vec!["printf".to_owned(), "[%s]".to_owned()];
        argv.extend(awkward.iter().map(|s| (*s).to_owned()));
        let script = iterm2_script(&argv);
        let matches: Vec<&str> = script
            .lines()
            .filter_map(|l| l.split("command \"").nth(1)?.strip_suffix('"'))
            .collect();
        assert_eq!(matches.len(), 2);
        assert_eq!(matches[0], matches[1]);

        let t = SshTarget::new("203.0.113.9").key("/tmp/a;b");
        let wt = windows_terminal_command(&t).unwrap();
        assert_eq!(wt.program, "wt.exe");
        assert!(wt.args.contains(&"/tmp/a\\;b".to_owned()));
        let ps = windows_powershell_command("powershell.exe", &t).unwrap();
        assert_eq!(ps.program, "cmd.exe");
        assert!(ps.args.contains(&"-EncodedCommand".to_owned()));
        assert_eq!(ps_quote("it’s"), "'it’’s'");

        let linux = linux_terminal_commands(&SshTarget::new("203.0.113.9")).unwrap();
        assert_eq!(linux.len(), 10);
        assert_eq!(linux[0].terminal_name, "konsole");
        assert_eq!(linux.last().unwrap().terminal_name, "xterm");
    }

    #[test]
    fn key_associations_store_paths_only_and_prune_stale() {
        let keys = vec![
            LocalSshKeyMeta {
                name: "a".into(),
                private_key_path: "/tmp/a".into(),
                public_key: String::new(),
            },
            LocalSshKeyMeta {
                name: "b".into(),
                private_key_path: "/tmp/b".into(),
                public_key: String::new(),
            },
        ];
        let mut store = ProfileKeyAssociations::default();
        assert_eq!(store.resolve_key_for(Some(1), &keys), None);
        store.set_key(
            1,
            Some("/tmp/a".into()),
            KeyAssociationSource::Learned,
            Some(&keys),
        );
        store.set_key(
            2,
            Some("/tmp/b".into()),
            KeyAssociationSource::Manual,
            Some(&keys),
        );
        assert_eq!(store.resolve_key_for(Some(2), &keys), Some("/tmp/b".into()));
        assert_eq!(store.resolve_key_for(Some(3), &keys), Some("/tmp/a".into()));
        store.set_key(
            3,
            Some("/tmp/a".into()),
            KeyAssociationSource::Manual,
            Some(&keys[..1]),
        );
        assert!(!store.associations.contains_key(&2));
    }

    #[test]
    fn existing_key_files_rejects_relative_and_control_chars() {
        assert!(existing_key_files(&["relative-key".into()]).is_err());
        let bad_ctrl = std::env::temp_dir()
            .join("bad\nkey")
            .to_string_lossy()
            .into_owned();
        assert!(existing_key_files(&[bad_ctrl]).is_err());
        let missing_abs = std::env::temp_dir()
            .join("bldesk-definitely-missing-key")
            .to_string_lossy()
            .into_owned();
        assert_eq!(existing_key_files(&[missing_abs]).unwrap(), vec![]);
    }

    #[test]
    fn remembered_sessions_drop_invalid_hosts() {
        let clean = RememberedSession::sanitize_list(vec![
            RememberedSession {
                server_id: Some(1),
                server_name: "ok".into(),
                host: "203.0.113.5".into(),
                username: "root".into(),
            },
            RememberedSession {
                server_id: Some(2),
                server_name: "bad".into(),
                host: "-oProxyCommand=evil".into(),
                username: "root".into(),
            },
        ]);
        assert_eq!(clean.len(), 1);
        assert_eq!(clean[0].server_id, Some(1));
    }
}
