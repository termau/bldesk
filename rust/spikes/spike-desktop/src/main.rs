//! Phase 1 Spike 3: Desktop Integration on Linux in Rune (stub).

#![forbid(unsafe_code)]

use rune::tok::{self, type_};
use rune::{AppSpec, Cx, El, col, text};

#[derive(Default)]
struct State;

fn view(_: &State, cx: &mut Cx<State>) -> El {
    let t = tok::theme(cx.system_dark());
    col()
        .w_full()
        .h_full()
        .center()
        .fill(t.bg)
        .child(text("spike-desktop (stub)").font(type_::TITLE).color(t.text))
}

fn main() {
    rune::run(AppSpec::new(
        "BLDesk Spike: Desktop",
        (1024.0, 680.0),
        State::default,
        view,
    ));
}
