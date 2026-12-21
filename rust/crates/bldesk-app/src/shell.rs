//! Desktop shell, navigation, shared Modal/ConfirmDialog, ActionTracker, and intent router
//! (owned by `@app-shell`).

use crate::state::AppState;
use crate::theme::ThemePalette;
use rune::{Cx, El, col, text};

#[derive(Default)]
pub struct ShellState;

pub fn view(s: &AppState, cx: &mut Cx<AppState>) -> El {
    let dark = s.dark || cx.system_dark();
    let p = ThemePalette::for_mode(dark);
    col()
        .key("root")
        .w_full()
        .h_full()
        .center()
        .fill(p.bg)
        .child(
            text("BLDesk (Rune) — Phase 4 shell scaffold")
                .key("app-title")
                .color(p.text),
        )
}
