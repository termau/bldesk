//! Sole PTY owner for BLDesk Rune (ported from Spike 1 `pty.rs` and BLDesk `src/main/pty.ts`).
//!
//! Security invariants:
//! - ONLY ever spawns the `ssh` executable resolved from `PATH`, using argv built by
//!   [`crate::ssh::ssh_argv`]. Never spawns a local interactive shell.
//! - Broadcast commands are passed via SSH's post-authentication `remote_command` argument,
//!   never written as interactive keystrokes.
//! - Concurrent sessions are capped at [`MAX_SESSIONS`] (32).
//! - PTY writes are bounded to [`MAX_INPUT_BYTES`] (64 KiB).
//! - Never logs remote terminal output.

use std::io::{Read, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use portable_pty::{ChildKiller, CommandBuilder, MasterPty, PtySize, native_pty_system};

use crate::ssh::{SshTarget, find_on_path, ssh_argv, validate_dimensions};

/// Maximum concurrent embedded SSH PTY sessions.
pub const MAX_SESSIONS: usize = 32;

/// Maximum bytes accepted in a single PTY write (64 KiB).
pub const MAX_INPUT_BYTES: usize = 64 * 1024;

const WAKE_BATCH_MS: u64 = 16;

static ACTIVE_COUNT: AtomicUsize = AtomicUsize::new(0);
static NEXT_ID: AtomicUsize = AtomicUsize::new(1);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SessionStatus {
    Live,
    Exited { code: u32, signal: Option<String> },
}

/// Optional test-only environment override (e.g. pointing `HOME` to a temp dir
/// holding an ephemeral loopback `known_hosts` file so real `ssh_argv` runs unmodified).
#[derive(Clone, Debug, Default)]
pub struct SpawnEnv {
    pub home_override: Option<std::path::PathBuf>,
}

/// Live PTY session running `ssh` (and nothing else).
pub struct PtySession {
    id: usize,
    is_broadcast: bool,
    master: Mutex<Box<dyn MasterPty + Send>>,
    writer: Mutex<Box<dyn Write + Send>>,
    killer: Mutex<Box<dyn ChildKiller + Send + Sync>>,
    closed: AtomicBool,
    output_buf: Arc<Mutex<Vec<u8>>>,
    status: Arc<Mutex<SessionStatus>>,
    _reader: thread::JoinHandle<()>,
    _waiter: thread::JoinHandle<()>,
}

impl PtySession {
    /// Spawns `ssh` via [`ssh_argv`] inside a real OS PTY.
    ///
    /// Returns `Err` if validation fails, `ssh` is not on `PATH`, or [`MAX_SESSIONS`] is reached.
    pub fn open(
        target: &SshTarget,
        remote_command: Option<&str>,
        cols: u16,
        rows: u16,
        env_override: Option<&SpawnEnv>,
        on_wake: Option<Arc<dyn Fn() + Send + Sync>>,
    ) -> Result<Self, String> {
        validate_dimensions(cols, rows)?;
        let argv = ssh_argv(target, remote_command)?;

        let ssh_path = find_on_path("ssh").ok_or_else(|| "OpenSSH client not found".to_owned())?;

        let prev = ACTIVE_COUNT.fetch_add(1, Ordering::AcqRel);
        if prev >= MAX_SESSIONS {
            ACTIVE_COUNT.fetch_sub(1, Ordering::AcqRel);
            return Err(
                "At most 32 SSH sessions can run at once. Close a session first.".to_owned(),
            );
        }

        let res = (|| -> Result<Self, String> {
            let pty_system = native_pty_system();
            let pair = pty_system
                .openpty(PtySize {
                    rows,
                    cols,
                    pixel_width: 0,
                    pixel_height: 0,
                })
                .map_err(|e| format!("openpty failed: {e}"))?;

            // Build CommandBuilder from the resolved `ssh` executable and validated argv[1..].
            let mut cmd = CommandBuilder::new(ssh_path);
            for arg in &argv[1..] {
                cmd.arg(arg);
            }
            cmd.env("TERM", "xterm-256color");
            if let Some(ov) = env_override
                && let Some(home) = &ov.home_override
            {
                cmd.env("HOME", home);
            }

            let mut child = pair
                .slave
                .spawn_command(cmd)
                .map_err(|e| format!("failed to spawn ssh: {e}"))?;
            // Drop slave handle immediately so EOF propagates when ssh exits.
            drop(pair.slave);

            let killer = child.clone_killer();
            let mut reader = pair
                .master
                .try_clone_reader()
                .map_err(|e| format!("PTY reader clone failed: {e}"))?;
            let writer = pair
                .master
                .take_writer()
                .map_err(|e| format!("PTY writer open failed: {e}"))?;

            let output_buf = Arc::new(Mutex::new(Vec::with_capacity(8192)));
            let status = Arc::new(Mutex::new(SessionStatus::Live));

            let r_buf = output_buf.clone();
            let r_wake = on_wake.clone();
            let reader_handle = thread::spawn(move || {
                let mut tmp = [0u8; 8192];
                let mut last_wake = Instant::now() - Duration::from_millis(WAKE_BATCH_MS);
                loop {
                    match reader.read(&mut tmp) {
                        Ok(0) => break,
                        Ok(n) => {
                            {
                                let mut buf = r_buf.lock();
                                buf.extend_from_slice(&tmp[..n]);
                            }
                            if let Some(wake) = &r_wake
                                && last_wake.elapsed() >= Duration::from_millis(WAKE_BATCH_MS)
                            {
                                last_wake = Instant::now();
                                wake();
                            }
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                        Err(_) => break,
                    }
                }
                if let Some(wake) = &r_wake {
                    wake();
                }
            });

            let w_status = status.clone();
            let w_wake = on_wake;
            let waiter_handle = thread::spawn(move || {
                let exit = child.wait();
                {
                    let mut st = w_status.lock();
                    *st = match exit {
                        Ok(es) => SessionStatus::Exited {
                            code: es.exit_code(),
                            signal: es.signal().map(str::to_owned),
                        },
                        Err(e) => SessionStatus::Exited {
                            code: 255,
                            signal: Some(e.to_string()),
                        },
                    };
                }
                ACTIVE_COUNT.fetch_sub(1, Ordering::AcqRel);
                if let Some(wake) = &w_wake {
                    wake();
                }
            });

            Ok(Self {
                id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
                is_broadcast: remote_command.is_some(),
                master: Mutex::new(pair.master),
                writer: Mutex::new(writer),
                killer: Mutex::new(killer),
                closed: AtomicBool::new(false),
                output_buf,
                status,
                _reader: reader_handle,
                _waiter: waiter_handle,
            })
        })();

        if res.is_err() {
            ACTIVE_COUNT.fetch_sub(1, Ordering::AcqRel);
        }
        res
    }

    pub fn id(&self) -> usize {
        self.id
    }

    pub fn is_broadcast(&self) -> bool {
        self.is_broadcast
    }

    /// Drains pending PTY output bytes received since the last call.
    pub fn drain_output(&self) -> Vec<u8> {
        let mut buf = self.output_buf.lock();
        if buf.is_empty() {
            Vec::new()
        } else {
            std::mem::take(&mut *buf)
        }
    }

    pub fn status(&self) -> SessionStatus {
        self.status.lock().clone()
    }

    /// Writes interactive input bytes to the PTY (max 64 KiB).
    pub fn write(&self, data: &[u8]) -> Result<(), String> {
        validate_write_size(data.len())?;
        let mut w = self.writer.lock();
        w.write_all(data)
            .map_err(|e| format!("PTY write failed: {e}"))?;
        w.flush().map_err(|e| format!("PTY flush failed: {e}"))
    }

    /// Resizes the PTY and triggers `SIGWINCH` in the child process.
    pub fn resize(&self, cols: u16, rows: u16) -> Result<(), String> {
        validate_dimensions(cols, rows)?;
        let m = self.master.lock();
        m.resize(PtySize {
            rows,
            cols,
            pixel_width: 0,
            pixel_height: 0,
        })
        .map_err(|e| format!("PTY resize failed: {e}"))
    }

    /// Terminates the SSH process cleanly.
    pub fn close(&self) {
        if !self.closed.swap(true, Ordering::AcqRel) {
            let _ = self.killer.lock().kill();
        }
    }
}

impl Drop for PtySession {
    fn drop(&mut self) {
        self.close();
    }
}

/// Returns how many `PtySession` processes are currently running.
pub fn active_sessions() -> usize {
    ACTIVE_COUNT.load(Ordering::Acquire)
}

/// Enforces the 64 KiB per-write cap.
pub fn validate_write_size(len: usize) -> Result<(), String> {
    if len > MAX_INPUT_BYTES {
        return Err("Terminal input is too large (64 KiB maximum).".to_owned());
    }
    Ok(())
}

/// Checks whether a new session may be opened without exceeding [`MAX_SESSIONS`].
pub fn check_session_cap(current: usize) -> Result<(), String> {
    if current >= MAX_SESSIONS {
        return Err("At most 32 SSH sessions can run at once. Close a session first.".to_owned());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enforces_write_cap_session_cap_and_dimensions() {
        assert!(validate_write_size(MAX_INPUT_BYTES).is_ok());
        assert!(validate_write_size(MAX_INPUT_BYTES + 1).is_err());
        assert!(check_session_cap(MAX_SESSIONS - 1).is_ok());
        assert!(check_session_cap(MAX_SESSIONS).is_err());
        assert!(validate_dimensions(1, 24).is_err());
        assert!(validate_dimensions(80, 0).is_err());
        assert!(validate_dimensions(1001, 24).is_err());
        assert!(validate_dimensions(80, 24).is_ok());
    }

    #[test]
    fn rejects_invalid_target_and_nul_broadcast_before_spawn() {
        assert!(
            PtySession::open(
                &SshTarget::new("-oProxyCommand=bad"),
                None,
                80,
                24,
                None,
                None
            )
            .is_err()
        );
        assert!(
            PtySession::open(
                &SshTarget::new("localhost"),
                Some("echo\0bad"),
                80,
                24,
                None,
                None
            )
            .is_err()
        );
        assert!(PtySession::open(&SshTarget::new("localhost"), None, 0, 24, None, None).is_err());
    }
}
