//! Deterministic VT/ANSI fixture data for headless visual inspection and unit tests.
//!
//! Uses documentation-range IP `203.0.113.10` (RFC 5737) and fictitious hostnames/metrics.
//! Never spawns a local shell or contacts any live server.

use std::fmt::Write as _;

/// Generates rich scrollback + styled current screen covering every required rendering feature:
/// 16-color ANSI, 256-color ramp, 24-bit truecolor gradient, bold/italic/dim/underline/double/
/// undercurl/strikethrough/inverse, seamless UTF-8 box-drawing table, block progress bars,
/// wide CJK alignment, and searchable scrollback keywords (`sshd`, `ERROR`, `firewall`).
pub fn build_demo_stream() -> String {
    let mut out = String::with_capacity(16_384);

    // Push 100 lines into scrollback history so scrollback & search have rich content.
    for i in 1..=100 {
        let level = if i % 19 == 0 {
            "\x1b[1;31mERROR\x1b[0m"
        } else if i % 7 == 0 {
            "\x1b[33mWARN \x1b[0m"
        } else {
            "\x1b[32mINFO \x1b[0m"
        };
        let msg = match i % 5 {
            0 => "sshd[1402]: Accepted publickey for ops from 198.51.100.42 port 51234 ssh2",
            1 => "systemd[1]: Started firewall sync check on interface eth0",
            2 => "kernel: [  412.88] tcp_v4 listening on 203.0.113.10:22 (backlog 128)",
            3 => "nginx[981]: upstream healthcheck 200 OK (1.8ms)",
            _ => "journald: rotated runtime log segment cleanly",
        };
        let _ = write!(
            out,
            "\x1b[90m2026-12-21T09:{:02}:{:02}Z\x1b[0m {level} {msg}\r\n",
            i / 60,
            i % 60
        );
    }

    // Current visible screen content:
    out.push_str("\x1b[1;38;2;241;202;0mBLDesk Embedded Terminal Spike\x1b[0m  \x1b[90m│ Fixture stream (no local shell spawned)\x1b[0m\r\n");
    out.push_str("\x1b[90mTarget: ops@203.0.113.10:22  │  Emulator: alacritty_terminal 0.26  │  Grid: Rune GridRow\x1b[0m\r\n");
    out.push_str("\r\n");

    // 1. ANSI 16-color palette
    out.push_str("\x1b[1mANSI 16:\x1b[0m ");
    for c in 0..8 {
        let _ = write!(out, "\x1b[4{c}m  \x1b[0m");
    }
    out.push(' ');
    for c in 0..8 {
        let _ = write!(out, "\x1b[10{c}m  \x1b[0m");
    }
    out.push_str("\r\n");

    // 2. 256-color swatch strip (xterm 16..255 sampled cleanly to fit 80 cols)
    out.push_str("\x1b[1m256-col:\x1b[0m ");
    for c in (16..232).step_by(4) {
        let _ = write!(out, "\x1b[48;5;{c}m \x1b[0m");
    }
    out.push(' ');
    for c in (232..256).step_by(2) {
        let _ = write!(out, "\x1b[48;5;{c}m \x1b[0m");
    }
    out.push_str("\r\n");

    // 3. 24-bit Truecolor RGB gradient bar
    out.push_str("\x1b[1mRGB24:  \x1b[0m ");
    for i in 0..64 {
        let t = i as f32 / 63.0;
        let r = ((1.0 - t) * 255.0) as u8;
        let g = (220.0 * (1.0 - (2.0 * t - 1.0).abs())) as u8;
        let b = (t * 255.0) as u8;
        let _ = write!(out, "\x1b[48;2;{r};{g};{b}m \x1b[0m");
    }
    out.push_str("\r\n\r\n");

    // 4. Text attributes
    out.push_str("\x1b[1mAttrs:  \x1b[0m ");
    out.push_str("\x1b[1mBold\x1b[0m ");
    out.push_str("\x1b[2mDim\x1b[0m ");
    out.push_str("\x1b[3mItalic\x1b[0m ");
    out.push_str("\x1b[4mUnderline\x1b[0m ");
    out.push_str("\x1b[4:2mDouble\x1b[0m ");
    out.push_str("\x1b[4:3;58;2;255;90;90mCurly\x1b[0m ");
    out.push_str("\x1b[9mStrike\x1b[0m ");
    out.push_str("\x1b[7mInverse\x1b[0m");
    out.push_str("\r\n\r\n");

    // 5. Box-drawing table with block elements and exact column alignment
    out.push_str("┌──────────────────┬─────────┬────────────┬──────────────────────┐\r\n");
    out.push_str("│ \x1b[1mHost (RFC 5737)\x1b[0m  │ \x1b[1mStatus\x1b[0m  │ \x1b[1mLatency\x1b[0m    │ \x1b[1mCPU Load\x1b[0m             │\r\n");
    out.push_str("├──────────────────┼─────────┼────────────┼──────────────────────┤\r\n");
    out.push_str("│ web-01 (203.0.1) │ \x1b[32mlive\x1b[0m    │   4.2 ms   │ \x1b[32m████████\x1b[90m░░░░\x1b[0m  66%    │\r\n");
    out.push_str("│ db-01  (198.51.) │ \x1b[33mhigh\x1b[0m    │  18.7 ms   │ \x1b[33m██████████\x1b[90m░░\x1b[0m  83%    │\r\n");
    out.push_str("│ edge-1 (192.0.2) │ \x1b[31mERROR\x1b[0m   │ timeout    │ \x1b[31m▓▒░\x1b[90m░░░░░░░░░\x1b[0m  --     │\r\n");
    out.push_str("└──────────────────┴─────────┴────────────┴──────────────────────┘\r\n\r\n");

    // 6. Double-line box + wide CJK alignment test
    out.push_str("╔══════════════╦══════════════════════════════╗\r\n");
    out.push_str("║ \x1b[1mUTF-8 / CJK\x1b[0m  ║ 日本語 テスト  │  aligned!   ║\r\n");
    out.push_str("║ \x1b[1mGrid Check\x1b[0m   ║ 0123456789ABCD │  col 46     ║\r\n");
    out.push_str("╚══════════════╩══════════════════════════════╝\r\n\r\n");

    // 7. Simulated shell output + prompt
    out.push_str("\x1b[1;32mops@web-01\x1b[0m:\x1b[1;34m~/bldesk\x1b[0m$ systemctl status sshd --no-pager\r\n");
    out.push_str("● sshd.service - OpenBSD Secure Shell server (firewall port 22 allowed)\r\n");
    out.push_str(
        "     Active: \x1b[1;32mactive (running)\x1b[0m since Mon 2026-12-21 08:12:04 UTC\r\n",
    );
    out.push_str("     Memory: 6.4M  │  Status: listening on 203.0.113.10:22\r\n");
    out.push_str("\x1b[1;32mops@web-01\x1b[0m:\x1b[1;34m~/bldesk\x1b[0m$ ");

    out
}
