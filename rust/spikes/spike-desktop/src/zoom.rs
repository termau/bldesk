//! Bounded 80–150% UI zoom controller matching BLDesk's `src/main/zoom.ts`.
//!
//! Uses Rune's `#[doc(hidden)] Cx::zoom(f32)` (browser-style zoom-for-DSF scaling). Because Rune
//! clamps internally to `0.1..=10.0`, BLDesk enforces its tighter `0.80..=1.50` band here.

use bldesk_core::{ZOOM_DEFAULT, ZOOM_MAX, ZOOM_MIN};
use rune::{Key, KeyEvent};

pub const ZOOM_STEPS: &[f32] = &[0.80, 0.90, 1.00, 1.10, 1.25, 1.50];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ZoomAction {
    In,
    Out,
    Reset,
}

pub fn clamp_zoom(factor: f32) -> f32 {
    if factor.is_finite() {
        factor.clamp(ZOOM_MIN, ZOOM_MAX)
    } else {
        ZOOM_DEFAULT
    }
}

pub fn step_zoom(current: f32, action: ZoomAction) -> f32 {
    let cur = clamp_zoom(current);
    let next = match action {
        ZoomAction::Reset => ZOOM_DEFAULT,
        ZoomAction::In => ZOOM_STEPS
            .iter()
            .copied()
            .find(|&f| f > cur + 0.001)
            .unwrap_or(ZOOM_MAX),
        ZoomAction::Out => ZOOM_STEPS
            .iter()
            .rev()
            .copied()
            .find(|&f| f < cur - 0.001)
            .unwrap_or(ZOOM_MIN),
    };
    clamp_zoom(next)
}

/// Maps `Ctrl+`/`Ctrl=`/`Ctrl-`/`Ctrl+0` (and macOS `Cmd`) to [`ZoomAction`], ignoring `Alt`.
pub fn zoom_action_for_key(ev: &KeyEvent) -> Option<ZoomAction> {
    if ev.mods.alt {
        return None;
    }
    match ev.key {
        Key::Command('+') | Key::Command('=') => Some(ZoomAction::In),
        Key::Command('-') => Some(ZoomAction::Out),
        Key::Command('0') => Some(ZoomAction::Reset),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::Mods;

    #[test]
    fn clamps_and_steps_strictly_within_80_to_150_percent() {
        assert_eq!(clamp_zoom(0.20), 0.80);
        assert_eq!(clamp_zoom(3.00), 1.50);
        assert_eq!(clamp_zoom(f32::NAN), 1.00);

        let mut z = 1.00;
        z = step_zoom(z, ZoomAction::In);
        assert_eq!(z, 1.10);
        z = step_zoom(z, ZoomAction::In);
        assert_eq!(z, 1.25);
        z = step_zoom(z, ZoomAction::In);
        assert_eq!(z, 1.50);
        // Upper bound sticks.
        z = step_zoom(z, ZoomAction::In);
        assert_eq!(z, 1.50);

        z = step_zoom(z, ZoomAction::Reset);
        assert_eq!(z, 1.00);

        z = step_zoom(z, ZoomAction::Out);
        assert_eq!(z, 0.90);
        z = step_zoom(z, ZoomAction::Out);
        assert_eq!(z, 0.80);
        // Lower bound sticks.
        z = step_zoom(z, ZoomAction::Out);
        assert_eq!(z, 0.80);
    }

    #[test]
    fn maps_ctrl_zoom_shortcuts_and_ignores_alt() {
        let mk = |key, alt| KeyEvent {
            key,
            mods: Mods {
                cmd: true,
                alt,
                ..Mods::default()
            },
        };
        assert_eq!(
            zoom_action_for_key(&mk(Key::Command('+'), false)),
            Some(ZoomAction::In)
        );
        assert_eq!(
            zoom_action_for_key(&mk(Key::Command('='), false)),
            Some(ZoomAction::In)
        );
        assert_eq!(
            zoom_action_for_key(&mk(Key::Command('-'), false)),
            Some(ZoomAction::Out)
        );
        assert_eq!(
            zoom_action_for_key(&mk(Key::Command('0'), false)),
            Some(ZoomAction::Reset)
        );
        assert_eq!(zoom_action_for_key(&mk(Key::Command('+'), true)), None);
    }
}
