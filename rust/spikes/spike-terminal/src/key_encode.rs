//! Keyboard and paste encoding from Rune [`KeyEvent`] into xterm VT byte sequences.

use alacritty_terminal::term::TermMode;
use rune::{Key, KeyEvent, Mods};

/// Encodes a Rune [`KeyEvent`] for transmission to an SSH PTY.
///
/// Returns `None` for keys that produce no terminal input (bare modifier presses, media keys, etc.).
pub fn encode_key(event: &KeyEvent, mode: TermMode) -> Option<Vec<u8>> {
    let app_cursor = mode.contains(TermMode::APP_CURSOR);
    let mods = event.mods;
    // Physical Ctrl on every OS (note: off macOS, Rune sets both `mods.cmd` and `mods.ctrl`).
    let ctrl = mods.ctrl;
    let alt = mods.alt;
    let shift = mods.shift;
    let mod_param = xterm_mod_param(shift, alt, ctrl);

    match &event.key {
        Key::Text(s) => {
            if s.is_empty() {
                return None;
            }
            let mut out = Vec::with_capacity(s.len() + 1);
            if ctrl && !alt && s.len() == 1 {
                let b = s.as_bytes()[0];
                if let Some(c) = ctrl_byte(b) {
                    out.push(c);
                    return Some(out);
                }
            }
            if alt && !ctrl {
                out.push(0x1b);
            }
            out.extend_from_slice(s.as_bytes());
            Some(out)
        }
        // Rune turns Ctrl+<ch> (and Cmd+<ch> on macOS) into Key::Command(ch).
        Key::Command(ch) => {
            if !ctrl && mods.cmd {
                // Pure macOS Command chord — let app shortcuts handle it, don't inject into PTY.
                return None;
            }
            let c = ch.to_ascii_lowercase();
            let b = c as u8;
            let code = ctrl_byte(b)?;
            let mut out = Vec::with_capacity(2);
            if alt {
                out.push(0x1b);
            }
            out.push(code);
            Some(out)
        }
        Key::Enter => {
            let mut out = Vec::with_capacity(2);
            if alt {
                out.push(0x1b);
            }
            out.push(b'\r');
            Some(out)
        }
        Key::Backspace => {
            let mut out = Vec::with_capacity(2);
            if alt {
                out.push(0x1b);
            }
            out.push(if ctrl { 0x08 } else { 0x7f });
            Some(out)
        }
        Key::Tab => {
            if shift {
                Some(b"\x1b[Z".to_vec())
            } else {
                Some(b"\t".to_vec())
            }
        }
        Key::Escape => Some(vec![0x1b]),
        Key::Up => Some(arrow_seq(b'A', app_cursor, mod_param)),
        Key::Down => Some(arrow_seq(b'B', app_cursor, mod_param)),
        Key::Right => Some(arrow_seq(b'C', app_cursor, mod_param)),
        Key::Left => Some(arrow_seq(b'D', app_cursor, mod_param)),
        Key::Home => Some(home_end_seq(b'H', app_cursor, mod_param)),
        Key::End => Some(home_end_seq(b'F', app_cursor, mod_param)),
        Key::Insert => Some(tilde_seq(2, mod_param)),
        Key::Delete => Some(tilde_seq(3, mod_param)),
        Key::PageUp => Some(tilde_seq(5, mod_param)),
        Key::PageDown => Some(tilde_seq(6, mod_param)),
        Key::Function(n) => function_seq(*n, mod_param),
        _ => None,
    }
}

/// Encodes pasted text safely, wrapping in bracketed paste markers when the remote enabled
/// `TermMode::BRACKETED_PASTE` and stripping any injected `\x1b[201~` terminator.
pub fn encode_paste(text: &str, mode: TermMode) -> Vec<u8> {
    let normalised = text.replace("\r\n", "\r").replace('\n', "\r");
    if mode.contains(TermMode::BRACKETED_PASTE) {
        let safe = normalised.replace("\x1b[201~", "");
        let mut out = Vec::with_capacity(safe.len() + 12);
        out.extend_from_slice(b"\x1b[200~");
        out.extend_from_slice(safe.as_bytes());
        out.extend_from_slice(b"\x1b[201~");
        out
    } else {
        normalised.into_bytes()
    }
}

/// Returns `true` when `event` is the BLDesk terminal search shortcut: `Ctrl+Shift+F` or
/// macOS `Cmd+F` (plain `Ctrl+F` MUST go to the shell / vim / less as `\x06`).
pub fn is_search_shortcut(event: &KeyEvent) -> bool {
    match &event.key {
        Key::Command('f') => {
            (event.mods.cmd && !event.mods.ctrl) || (event.mods.ctrl && event.mods.shift)
        }
        Key::Text(t) if t.eq_ignore_ascii_case("f") => {
            (event.mods.cmd && !event.mods.ctrl) || (event.mods.ctrl && event.mods.shift)
        }
        _ => false,
    }
}

/// Returns `true` when `event` is the terminal copy shortcut (`Ctrl+Shift+C` or macOS `Cmd+C`).
pub fn is_copy_shortcut(event: &KeyEvent) -> bool {
    match &event.key {
        Key::Command('c') => {
            (event.mods.cmd && !event.mods.ctrl) || (event.mods.ctrl && event.mods.shift)
        }
        Key::Text(t) if t.eq_ignore_ascii_case("c") => {
            (event.mods.cmd && !event.mods.ctrl) || (event.mods.ctrl && event.mods.shift)
        }
        _ => false,
    }
}

/// Returns `true` when `event` is the terminal paste shortcut (`Ctrl+Shift+V` or macOS `Cmd+V`).
pub fn is_paste_shortcut(event: &KeyEvent) -> bool {
    match &event.key {
        Key::Command('v') => {
            (event.mods.cmd && !event.mods.ctrl) || (event.mods.ctrl && event.mods.shift)
        }
        Key::Text(t) if t.eq_ignore_ascii_case("v") => {
            (event.mods.cmd && !event.mods.ctrl) || (event.mods.ctrl && event.mods.shift)
        }
        _ => false,
    }
}

/// Convenience helper for testing `Mods` in unit tests.
#[allow(dead_code)]
pub fn ctrl_mods() -> Mods {
    Mods {
        ctrl: true,
        cmd: true,
        ..Mods::NONE
    }
}

fn ctrl_byte(b: u8) -> Option<u8> {
    match b {
        b'a'..=b'z' => Some(b - b'a' + 1),
        b'A'..=b'Z' => Some(b - b'A' + 1),
        b' ' | b'@' | b'2' => Some(0x00),
        b'[' | b'3' => Some(0x1b),
        b'\\' | b'4' => Some(0x1c),
        b']' | b'5' => Some(0x1d),
        b'^' | b'6' => Some(0x1e),
        b'_' | b'/' | b'7' => Some(0x1f),
        b'?' | b'8' => Some(0x7f),
        _ => None,
    }
}

fn xterm_mod_param(shift: bool, alt: bool, ctrl: bool) -> u8 {
    1 + u8::from(shift) + 2 * u8::from(alt) + 4 * u8::from(ctrl)
}

fn arrow_seq(final_byte: u8, app_cursor: bool, mod_param: u8) -> Vec<u8> {
    if mod_param > 1 {
        format!("\x1b[1;{mod_param}{}", final_byte as char).into_bytes()
    } else if app_cursor {
        vec![0x1b, b'O', final_byte]
    } else {
        vec![0x1b, b'[', final_byte]
    }
}

fn home_end_seq(final_byte: u8, app_cursor: bool, mod_param: u8) -> Vec<u8> {
    arrow_seq(final_byte, app_cursor, mod_param)
}

fn tilde_seq(code: u8, mod_param: u8) -> Vec<u8> {
    if mod_param > 1 {
        format!("\x1b[{code};{mod_param}~").into_bytes()
    } else {
        format!("\x1b[{code}~").into_bytes()
    }
}

fn function_seq(n: u8, mod_param: u8) -> Option<Vec<u8>> {
    match n {
        1..=4 => {
            let letter = (b'P' + (n - 1)) as char;
            if mod_param > 1 {
                Some(format!("\x1b[1;{mod_param}{letter}").into_bytes())
            } else {
                Some(format!("\x1bO{letter}").into_bytes())
            }
        }
        5 => Some(tilde_seq(15, mod_param)),
        6 => Some(tilde_seq(17, mod_param)),
        7 => Some(tilde_seq(18, mod_param)),
        8 => Some(tilde_seq(19, mod_param)),
        9 => Some(tilde_seq(20, mod_param)),
        10 => Some(tilde_seq(21, mod_param)),
        11 => Some(tilde_seq(23, mod_param)),
        12 => Some(tilde_seq(24, mod_param)),
        _ => None,
    }
}
