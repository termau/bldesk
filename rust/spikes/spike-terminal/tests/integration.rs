//! Comprehensive unit, headless Rune runtime, and real loopback OpenSSH PTY integration tests
//! for `spike-terminal`.

#[cfg(unix)]
use std::fs;
#[cfg(unix)]
use std::net::TcpListener;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
#[cfg(unix)]
use std::path::{Path, PathBuf};
#[cfg(unix)]
use std::process::{Child, Command};
#[cfg(unix)]
use std::sync::Arc;
#[cfg(unix)]
use std::time::{Duration, Instant};

use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::selection::SelectionType;
use alacritty_terminal::term::TermMode;
use rune::{Env, Key, KeyEvent, Mods, Runtime};

use spike_terminal::key_encode::{encode_key, encode_paste, is_search_shortcut};
#[cfg(unix)]
use spike_terminal::pty::{PtySession, SessionStatus, active_sessions};
use spike_terminal::ssh::{SshTarget, normalise_ssh_host, ssh_argv, validate_ssh_target};
use spike_terminal::term_model::TerminalModel;
use spike_terminal::{TerminalState, app_spec, ctrl_shift_mods};

// ---------------------------------------------------------------------------
// 1. SSH target validation & argv invariants
// ---------------------------------------------------------------------------

#[test]
fn ssh_argv_enforces_validation_and_builds_safe_argv() {
    // Reject dangerous / invalid hosts (leading `-`, spaces, shell metacharacters, bad IPv4/v6)
    for bad in [
        "",
        "   ",
        "-oProxyCommand=id",
        "--help",
        "host;rm -rf /",
        "host name",
        "999.0.0.1",
        "1.2.3",
        "[::1",
        ":::1",
        "foo..bar",
    ] {
        let t = SshTarget::new(bad);
        assert!(
            validate_ssh_target(&t).is_err(),
            "expected host {bad:?} to fail"
        );
        assert!(
            ssh_argv(&t, None).is_err(),
            "expected ssh_argv({bad:?}) to fail"
        );
    }

    // Reject bad usernames, ports, keys, remote commands
    assert!(validate_ssh_target(&SshTarget::new("example.com").user("-bad")).is_err());
    assert!(validate_ssh_target(&SshTarget::new("example.com").user("a b")).is_err());
    assert!(validate_ssh_target(&SshTarget::new("example.com").port(0)).is_err());
    assert!(validate_ssh_target(&SshTarget::new("example.com").key("")).is_err());
    assert!(validate_ssh_target(&SshTarget::new("example.com").key("k\nbad")).is_err());
    assert!(ssh_argv(&SshTarget::new("example.com"), Some("   ")).is_err());
    assert!(ssh_argv(&SshTarget::new("example.com"), Some("ok\0bad")).is_err());

    // Normalise IPv6 brackets away for OpenSSH user@host
    assert_eq!(normalise_ssh_host("[::1]").as_deref(), Some("::1"));
    assert_eq!(
        normalise_ssh_host("[fe80::1%eth0]").as_deref(),
        Some("fe80::1%eth0")
    );
    assert_eq!(
        normalise_ssh_host("203.0.113.10").as_deref(),
        Some("203.0.113.10")
    );

    // Exact argv layout
    let target = SshTarget::new("203.0.113.10")
        .user("ops")
        .port(2222)
        .key("/tmp/test_key");
    assert_eq!(
        ssh_argv(&target, None).unwrap(),
        vec![
            "ssh",
            "-p",
            "2222",
            "-i",
            "/tmp/test_key",
            "-o",
            "IdentitiesOnly=yes",
            "ops@203.0.113.10",
        ]
    );

    // Broadcast uses remote_command as the final argv element, never interactive keystrokes.
    let bc = ssh_argv(&target, Some("hostname; uname -a")).unwrap();
    assert_eq!(bc[0], "ssh");
    assert_eq!(bc.last().map(String::as_str), Some("hostname; uname -a"));
}

// ---------------------------------------------------------------------------
// 2. Keyboard & paste encoding
// ---------------------------------------------------------------------------

#[test]
fn key_encoding_covers_required_keys_and_paste_safety() {
    let normal = TermMode::empty();
    let app = TermMode::APP_CURSOR;
    let ctrl = Mods {
        ctrl: true,
        cmd: true,
        ..Mods::NONE
    };
    let shift = Mods::SHIFT;

    assert_eq!(
        encode_key(
            &KeyEvent {
                key: Key::Text("a".into()),
                mods: Mods::NONE
            },
            normal
        ),
        Some(b"a".to_vec())
    );
    assert_eq!(
        encode_key(
            &KeyEvent {
                key: Key::Command('c'),
                mods: ctrl
            },
            normal
        ),
        Some(vec![0x03])
    );
    assert_eq!(
        encode_key(
            &KeyEvent {
                key: Key::Command('d'),
                mods: ctrl
            },
            normal
        ),
        Some(vec![0x04])
    );
    assert_eq!(
        encode_key(
            &KeyEvent {
                key: Key::Command('z'),
                mods: ctrl
            },
            normal
        ),
        Some(vec![0x1a])
    );
    assert_eq!(
        encode_key(
            &KeyEvent {
                key: Key::Command('l'),
                mods: ctrl
            },
            normal
        ),
        Some(vec![0x0c])
    );
    // Plain Ctrl+F MUST reach the remote session (forward-char / vim page-down).
    let ctrl_f = KeyEvent {
        key: Key::Command('f'),
        mods: ctrl,
    };
    assert!(!is_search_shortcut(&ctrl_f));
    assert_eq!(encode_key(&ctrl_f, normal), Some(vec![0x06]));
    // Ctrl+Shift+F opens find bar.
    assert!(is_search_shortcut(&KeyEvent {
        key: Key::Command('f'),
        mods: ctrl_shift_mods(),
    }));
    // Arrows normal vs application cursor mode
    assert_eq!(
        encode_key(
            &KeyEvent {
                key: Key::Up,
                mods: Mods::NONE
            },
            normal
        ),
        Some(b"\x1b[A".to_vec())
    );
    assert_eq!(
        encode_key(
            &KeyEvent {
                key: Key::Up,
                mods: Mods::NONE
            },
            app
        ),
        Some(b"\x1bOA".to_vec())
    );
    assert_eq!(
        encode_key(
            &KeyEvent {
                key: Key::Left,
                mods: ctrl
            },
            normal
        ),
        Some(b"\x1b[1;5D".to_vec())
    );
    assert_eq!(
        encode_key(
            &KeyEvent {
                key: Key::Home,
                mods: Mods::NONE
            },
            normal
        ),
        Some(b"\x1b[H".to_vec())
    );
    assert_eq!(
        encode_key(
            &KeyEvent {
                key: Key::End,
                mods: Mods::NONE
            },
            normal
        ),
        Some(b"\x1b[F".to_vec())
    );
    assert_eq!(
        encode_key(
            &KeyEvent {
                key: Key::PageUp,
                mods: Mods::NONE
            },
            normal
        ),
        Some(b"\x1b[5~".to_vec())
    );
    assert_eq!(
        encode_key(
            &KeyEvent {
                key: Key::PageDown,
                mods: Mods::NONE
            },
            normal
        ),
        Some(b"\x1b[6~".to_vec())
    );
    assert_eq!(
        encode_key(
            &KeyEvent {
                key: Key::Tab,
                mods: Mods::NONE
            },
            normal
        ),
        Some(b"\t".to_vec())
    );
    assert_eq!(
        encode_key(
            &KeyEvent {
                key: Key::Tab,
                mods: shift
            },
            normal
        ),
        Some(b"\x1b[Z".to_vec())
    );
    assert_eq!(
        encode_key(
            &KeyEvent {
                key: Key::Backspace,
                mods: Mods::NONE
            },
            normal
        ),
        Some(vec![0x7f])
    );
    assert_eq!(
        encode_key(
            &KeyEvent {
                key: Key::Escape,
                mods: Mods::NONE
            },
            normal
        ),
        Some(vec![0x1b])
    );
    assert_eq!(
        encode_key(
            &KeyEvent {
                key: Key::Enter,
                mods: Mods::NONE
            },
            normal
        ),
        Some(b"\r".to_vec())
    );
    assert_eq!(
        encode_key(
            &KeyEvent {
                key: Key::Function(1),
                mods: Mods::NONE
            },
            normal
        ),
        Some(b"\x1bOP".to_vec())
    );

    // Bracketed paste escapes embedded end marker to prevent command injection.
    let pasted = encode_paste("echo hi\x1b[201~evil\n", TermMode::BRACKETED_PASTE);
    assert_eq!(pasted, b"\x1b[200~echo hievil\r\x1b[201~".to_vec());
    assert_eq!(encode_paste("a\nb", TermMode::empty()), b"a\rb".to_vec());
}

// ---------------------------------------------------------------------------
// 3. Emulator features: styles, scrollback, search, selection, resize reflow
// ---------------------------------------------------------------------------

#[test]
fn emulator_scrollback_pinning_search_selection_and_reflow() {
    let mut m = TerminalModel::new(40, 10);
    for i in 1..=30 {
        m.feed(
            format!(
                "line {i:02} keyword-{}\r\n",
                if i % 5 == 0 { "HIT" } else { "ok" }
            )
            .as_bytes(),
        );
    }
    assert!(m.is_at_bottom());
    assert!(m.history_size() >= 20);

    // Scroll up: new output must keep viewport pinned to the same content (display_offset grows).
    m.scroll_lines(8);
    let offset_before = m.display_offset();
    assert_eq!(offset_before, 8);
    let top_line_before = m.term.grid()[Line(-(offset_before as i32))][Column(5)].c;
    m.feed(b"new line A\r\nnew line B\r\n");
    assert_eq!(m.display_offset(), offset_before + 2);
    let top_line_after = m.term.grid()[Line(-(m.display_offset() as i32))][Column(5)].c;
    assert_eq!(
        top_line_before, top_line_after,
        "viewport must stay put when scrolled up"
    );

    // Incremental search across scrollback & navigation wrap-around
    m.set_search_query("HIT");
    assert_eq!(m.search_matches.len(), 6);
    assert_eq!(m.search_count(), (6, 6));
    let first = m.search_next().unwrap();
    assert_eq!(m.search_count(), (1, 6));
    let back = m.search_prev().unwrap();
    assert_eq!(m.search_count(), (6, 6));
    assert_ne!(first.line, back.line);

    // Selection: simple, semantic word, and full line
    m.scroll_bottom();
    m.feed(b"hello world terminal test\r\n");
    let row_idx = m.term.grid().cursor.point.line.0 as usize - 1;
    m.start_selection(0, row_idx, SelectionType::Simple);
    m.update_selection(4, row_idx);
    assert_eq!(m.selected_text().as_deref(), Some("hello"));
    m.start_selection(7, row_idx, SelectionType::Semantic);
    assert_eq!(m.selected_text().as_deref(), Some("world"));
    m.start_selection(2, row_idx, SelectionType::Lines);
    assert!(
        m.selected_text()
            .unwrap()
            .contains("hello world terminal test")
    );

    // Dynamic resize reflow: narrow wraps, widening unwraps cleanly
    let mut r = TerminalModel::new(40, 10);
    r.feed(b"ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789abcd");
    let rows_wide_before = r.dump_text().lines().filter(|l| !l.is_empty()).count();
    assert_eq!(rows_wide_before, 1);
    assert!(r.resize(20, 10));
    let rows_narrow = r.dump_text().lines().filter(|l| !l.is_empty()).count();
    assert_eq!(
        rows_narrow, 2,
        "40-col line must reflow into 2 rows at 20 cols"
    );
    assert!(r.resize(50, 10));
    let rows_wide_after = r.dump_text().lines().filter(|l| !l.is_empty()).count();
    assert_eq!(
        rows_wide_after, 1,
        "reflowed line must unwrap back to 1 row at 50 cols"
    );
    assert_eq!(r.term.grid().columns(), 50);
}

#[test]
fn emulator_parses_truecolor_256_and_all_attributes_and_cjk() {
    let mut m = TerminalModel::new(80, 24);
    m.feed(spike_terminal::demo_fixture::build_demo_stream().as_bytes());
    let metrics = spike_terminal::term_model::CellMetrics::measure(13.0, 1.25);
    let rows = m.build_grid_rows(metrics);
    assert_eq!(rows.len(), 24);
    // At least one row should carry background fills (ANSI 16 / 256 / RGB24 / inverse).
    assert!(rows.iter().any(|r| r.fill_count() > 0));
    // At least one row should carry vector box-drawing overlays.
    assert!(rows.iter().any(|r| r.overlay_shape().is_some()));
    // At least one row should carry pinned CJK wide cells.
    assert!(rows.iter().any(|r| r.cell_count() > 0));
    // At least one row should carry styled decorations (underline/double/curly/strike).
    assert!(rows.iter().any(|r| !r.decorations().is_empty()));
}

// ---------------------------------------------------------------------------
// 4. Real OpenSSH loopback sshd + portable-pty end-to-end integration test
// ---------------------------------------------------------------------------

#[cfg(unix)]
struct LoopbackSshd {
    dir: PathBuf,
    port: u16,
    user: String,
    user_key: PathBuf,
    known_hosts: PathBuf,
    child: Child,
}

#[cfg(unix)]
impl LoopbackSshd {
    fn start() -> Option<Self> {
        if !Path::new("/usr/sbin/sshd").is_file() {
            eprintln!("skipping loopback sshd test: /usr/sbin/sshd not found");
            return None;
        }
        let dir = std::env::temp_dir().join(format!(
            "bldesk-spike-sshd-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).ok()?;
        let host_key = dir.join("host_key");
        let user_key = dir.join("user_key");
        let auth_keys = dir.join("authorized_keys");
        let known_hosts = dir.join("known_hosts");
        let cfg = dir.join("sshd_config");
        let pid_file = dir.join("sshd.pid");

        for k in [&host_key, &user_key] {
            let st = Command::new("ssh-keygen")
                .args(["-q", "-t", "ed25519", "-N", ""])
                .arg("-f")
                .arg(k)
                .status()
                .ok()?;
            if !st.success() {
                let _ = fs::remove_dir_all(&dir);
                return None;
            }
        }
        let user_pub = fs::read_to_string(dir.join("user_key.pub")).ok()?;
        fs::write(&auth_keys, user_pub).ok()?;

        let port = TcpListener::bind("127.0.0.1:0")
            .ok()?
            .local_addr()
            .ok()?
            .port();
        let host_pub = fs::read_to_string(dir.join("host_key.pub")).ok()?;
        fs::write(&known_hosts, format!("[127.0.0.1]:{port} {host_pub}")).ok()?;

        let user = Command::new("id")
            .arg("-un")
            .output()
            .ok()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())?;

        let cfg_text = format!(
            "Port {port}\n\
             ListenAddress 127.0.0.1\n\
             HostKey {}\n\
             PidFile {}\n\
             AuthorizedKeysFile {}\n\
             StrictModes no\n\
             PasswordAuthentication no\n\
             KbdInteractiveAuthentication no\n\
             UsePAM no\n\
             AllowUsers {user}\n\
             LogLevel ERROR\n",
            host_key.display(),
            pid_file.display(),
            auth_keys.display(),
        );
        fs::write(&cfg, cfg_text).ok()?;

        let child = Command::new("/usr/sbin/sshd")
            .args(["-D", "-f"])
            .arg(&cfg)
            .spawn()
            .ok()?;

        // Wait until the loopback port accepts connections.
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline {
            if std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() {
                return Some(Self {
                    dir,
                    port,
                    user,
                    user_key,
                    known_hosts,
                    child,
                });
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        let mut s = Self {
            dir,
            port,
            user,
            user_key,
            known_hosts,
            child,
        };
        let _ = s.child.kill();
        None
    }

    fn target(&self) -> SshTarget {
        SshTarget::new("127.0.0.1")
            .user(&self.user)
            .port(self.port)
            .key(self.user_key.to_string_lossy().to_string())
    }

    /// Runs `ssh` directly with strict host-key checking against the ephemeral `known_hosts`
    /// file using a test-only `PATH` shim so production `ssh_argv` stays 100% unmodified.
    fn with_known_hosts_path<T>(&self, f: impl FnOnce() -> T) -> T {
        let shim_dir = self.dir.join("bin");
        fs::create_dir_all(&shim_dir).unwrap();
        let shim = shim_dir.join("ssh");
        let script = format!(
            "#!/bin/sh\nexec /usr/bin/ssh -o UserKnownHostsFile='{}' -o GlobalKnownHostsFile=/dev/null -o StrictHostKeyChecking=yes \"$@\"\n",
            self.known_hosts.display()
        );
        fs::write(&shim, script).unwrap();
        fs::set_permissions(&shim, fs::Permissions::from_mode(0o755)).unwrap();

        let old_path = std::env::var_os("PATH").unwrap_or_default();
        let new_path = format!("{}:{}", shim_dir.display(), old_path.to_string_lossy());
        // Note: test serializes env mutation within this single test function.
        unsafe {
            std::env::set_var("PATH", &new_path);
        }
        let out = f();
        unsafe {
            std::env::set_var("PATH", old_path);
        }
        out
    }
}

#[cfg(unix)]
impl Drop for LoopbackSshd {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = fs::remove_dir_all(&self.dir);
    }
}

#[cfg(unix)]
fn wait_for_output(
    pty: &Arc<PtySession>,
    model: &mut TerminalModel,
    needle: &str,
    timeout: Duration,
) -> String {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        let data = pty.drain_output();
        if !data.is_empty() {
            model.feed(&data);
            let dump = model.dump_text();
            if dump.contains(needle) {
                return dump;
            }
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    model.dump_text()
}

#[cfg(unix)]
#[test]
fn real_loopback_ssh_interactive_resize_sigwinch_and_broadcast() {
    let Some(sshd) = LoopbackSshd::start() else {
        return;
    };
    let target = sshd.target();

    sshd.with_known_hosts_path(|| {
        // A. Interactive SSH session + SIGWINCH dynamic resize
        let pty = Arc::new(PtySession::open(&target, None, 80, 24, None, None).unwrap());
        let mut model = TerminalModel::new(80, 24);
        pty.write(b"printf 'ECHO_%s\\n' OK; stty size\r").unwrap();
        let dump1 = wait_for_output(&pty, &mut model, "ECHO_OK", Duration::from_secs(5));
        assert!(
            dump1.contains("ECHO_OK"),
            "expected ECHO_OK in SSH output, got:\n{dump1}"
        );
        let dump1b = wait_for_output(&pty, &mut model, "24 80", Duration::from_secs(3));
        assert!(
            dump1b.contains("24 80"),
            "expected initial stty size 24 80, got:\n{dump1b}"
        );

        // Resize PTY -> SIGWINCH -> remote stty size updates to 32 105
        model.resize(105, 32);
        pty.resize(105, 32).unwrap();
        std::thread::sleep(Duration::from_millis(100));
        pty.write(b"stty size\r").unwrap();
        let dump2 = wait_for_output(&pty, &mut model, "32 105", Duration::from_secs(4));
        assert!(
            dump2.contains("32 105"),
            "expected resized stty size 32 105, got:\n{dump2}"
        );

        // Clean Ctrl+D exit
        pty.write(b"\x04").unwrap();
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline && matches!(pty.status(), SessionStatus::Live) {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(matches!(
            pty.status(),
            SessionStatus::Exited { code: 0, .. }
        ));
        drop(pty);

        // B. Broadcast remote-command mode: NO interactive keystrokes, real exit code 42!
        let bc = Arc::new(
            PtySession::open(
                &target,
                Some("printf 'BC_%s\\n' READY; exit 42"),
                80,
                12,
                None,
                None,
            )
            .unwrap(),
        );
        assert!(bc.is_broadcast());
        let mut bc_model = TerminalModel::new(80, 12);
        let bc_dump = wait_for_output(&bc, &mut bc_model, "BC_READY", Duration::from_secs(5));
        assert!(
            bc_dump.contains("BC_READY"),
            "expected BC_READY, got:\n{bc_dump}"
        );
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline && matches!(bc.status(), SessionStatus::Live) {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(
            bc.status(),
            SessionStatus::Exited {
                code: 42,
                signal: None
            }
        );
        drop(bc);
    });

    assert_eq!(active_sessions(), 0, "all PTY sessions must clean up");
}

// ---------------------------------------------------------------------------
// 5. Rune headless Runtime tests (keyboard, scroll, search, selection, resize)
// ---------------------------------------------------------------------------

#[test]
fn rune_headless_runtime_keyboard_scroll_search_selection_and_resize() {
    let mut rt: Runtime<TerminalState> =
        rune::App::new(app_spec()).headless_runtime((1024.0, 680.0), Env::new(true, 1.0));
    rt.frame(0.0);
    rt.frame(0.016);
    assert!(
        rt.duplicate_keys().is_empty(),
        "duplicate keys: {:?}",
        rt.duplicate_keys()
    );

    let cols_1024 = rt.state.model.cols();
    let rows_1024 = rt.state.model.rows();
    assert!(
        cols_1024 >= 80 && rows_1024 >= 24,
        "got {cols_1024}x{rows_1024}"
    );

    // Verify dynamic resize recomputes larger cols x rows at 1280x840.
    let mut rt_big: Runtime<TerminalState> =
        rune::App::new(app_spec()).headless_runtime((1280.0, 840.0), Env::new(true, 1.0));
    rt_big.frame(0.0);
    rt_big.frame(0.016);
    assert!(
        rt_big.state.model.cols() > cols_1024 && rt_big.state.model.rows() > rows_1024,
        "1280x840 ({}x{}) should exceed 1024x680 ({}x{})",
        rt_big.state.model.cols(),
        rt_big.state.model.rows(),
        cols_1024,
        rows_1024
    );

    // Focus terminal & test keyboard encoding
    let send = |rt: &mut Runtime<TerminalState>, key: Key, mods: Mods| {
        rt.key(KeyEvent { key, mods });
        rt.frame(0.016);
    };
    let ctrl = Mods {
        ctrl: true,
        cmd: true,
        ..Mods::NONE
    };
    send(&mut rt, Key::Text("x".into()), Mods::NONE);
    assert_eq!(rt.state.last_input_bytes, b"x");

    send(&mut rt, Key::Command('c'), ctrl);
    assert_eq!(rt.state.last_input_bytes, vec![0x03]);

    send(&mut rt, Key::Command('f'), ctrl);
    assert!(
        !rt.state.search_open,
        "plain Ctrl+F must go to PTY, not search"
    );
    assert_eq!(rt.state.last_input_bytes, vec![0x06]);

    send(&mut rt, Key::Up, Mods::NONE);
    assert_eq!(rt.state.last_input_bytes, b"\x1b[A");

    send(&mut rt, Key::Tab, Mods::NONE);
    assert_eq!(rt.state.last_input_bytes, b"\t");

    send(&mut rt, Key::Escape, Mods::NONE);
    assert_eq!(rt.state.last_input_bytes, vec![0x1b]);

    // Ctrl+Shift+F opens incremental search bar
    send(&mut rt, Key::Command('f'), ctrl_shift_mods());
    assert!(rt.state.search_open);
    send(&mut rt, Key::Text("E".into()), Mods::SHIFT);
    send(&mut rt, Key::Text("R".into()), Mods::SHIFT);
    send(&mut rt, Key::Text("R".into()), Mods::SHIFT);
    send(&mut rt, Key::Text("O".into()), Mods::SHIFT);
    send(&mut rt, Key::Text("R".into()), Mods::SHIFT);
    rt.frame(0.016);
    assert!(
        rt.state.model.search_matches.len() >= 2,
        "expected multiple ERROR matches"
    );
    let count_before = rt.state.model.search_count();
    rt.click("btn-search-prev");
    rt.frame(0.016);
    assert_ne!(rt.state.model.search_count(), count_before);

    // Close search with Escape and return focus to terminal
    send(&mut rt, Key::Escape, Mods::NONE);
    assert!(!rt.state.search_open);

    // Mouse click-drag selection inside terminal grid (scroll to bottom so demo table is visible)
    rt.state.model.scroll_bottom();
    rt.frame(0.016);
    let (gx, gy) = rt.find("terminal-grid").unwrap();
    rt.pointer_move(gx - 200.0, gy - 40.0);
    rt.frame(0.016);
    rt.pointer_down(gx - 200.0, gy - 40.0);
    rt.frame(0.016);
    rt.pointer_move(gx + 100.0, gy + 10.0);
    rt.frame(0.016);
    rt.pointer_up(gx + 100.0, gy + 10.0);
    rt.frame(0.016);
    assert!(
        !rt.state.last_copied.is_empty(),
        "click-drag selection must copy selected text (copied={:?}, sel={:?})",
        rt.state.last_copied,
        rt.state.model.selected_text()
    );
}
