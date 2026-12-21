//! Bounded 80–150% UI zoom controller (single isolated owner of `#[doc(hidden)] Cx::zoom`).
//!
//! Matches BLDesk's `src/main/zoom.ts`. Rune clamps `Cx::zoom` internally to `0.1..=10.0`;
//! this module enforces the tighter `0.80..=1.50` band.

use bldesk_core::{ZOOM_DEFAULT, ZOOM_MAX, ZOOM_MIN};
use rune::{Cx, Key, KeyEvent};

pub const ZOOM_STEPS: &[f32] = &[0.80, 0.90, 1.00, 1.10, 1.25, 1.50];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ZoomAction {
    In,
    Out,
    Reset,
}

/// Clamps any zoom factor into `[ZOOM_MIN, ZOOM_MAX]`, falling back to `1.0` for NaN/infinity.
pub fn clamp_zoom(factor: f32) -> f32 {
    if factor.is_finite() {
        factor.clamp(ZOOM_MIN, ZOOM_MAX)
    } else {
        ZOOM_DEFAULT
    }
}

/// Steps zoom strictly within `[0.80, 1.50]`.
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

/// Applies a bounded zoom factor to the current Rune view context.
pub fn apply_zoom<S>(cx: &mut Cx<S>, factor: f32) -> f32 {
    let clamped = clamp_zoom(factor);
    cx.zoom(clamped);
    clamped
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamps_and_steps_strictly_within_80_to_150_percent() {
        assert_eq!(clamp_zoom(0.10), 0.80);
        assert_eq!(clamp_zoom(2.50), 1.50);
        assert_eq!(clamp_zoom(f32::NAN), 1.00);

        let mut z = 1.00;
        z = step_zoom(z, ZoomAction::In);
        assert_eq!(z, 1.10);
        z = step_zoom(z, ZoomAction::In);
        assert_eq!(z, 1.25);
        z = step_zoom(z, ZoomAction::In);
        assert_eq!(z, 1.50);
        assert_eq!(step_zoom(z, ZoomAction::In), 1.50);

        z = step_zoom(z, ZoomAction::Reset);
        assert_eq!(z, 1.00);
        z = step_zoom(z, ZoomAction::Out);
        assert_eq!(z, 0.90);
        z = step_zoom(z, ZoomAction::Out);
        assert_eq!(z, 0.80);
        assert_eq!(step_zoom(z, ZoomAction::Out), 0.80);
    }
}
