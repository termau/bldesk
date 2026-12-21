//! SSH target validation and argv construction — faithful Rust port of BLDesk's
//! `src/shared/ssh.ts`.
//!
//! Security invariant: the PTY owner ONLY ever spawns `ssh` with the argv slice returned by
//! [`ssh_argv`]. Never interpolate into a shell string, never spawn a local interactive shell,
//! and pass broadcast commands through `remote_command` (OpenSSH's post-auth remote-command
//! argument), never as interactive keystrokes.

/// Connection options for an embedded SSH session (mirrors BLDesk's `TerminalLaunchOptions`).
#[derive(Clone, Debug, PartialEq, Eq)]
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
///
/// Validates both `target` and optional `remote_command` before returning.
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

/// Resolves an executable name on `PATH`, matching BLDesk's `findOnPath('ssh')`.
pub fn find_on_path(name: &str) -> Option<std::path::PathBuf> {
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
