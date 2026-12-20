//! Minimal compiling Rune smoke-test shell for the BLDesk rewrite workspace.
//!
//! Run headless:
//!   cargo run -p bldesk-app -- --snap out.png --size 1024x680
//!   cargo run -p bldesk-app -- --tree tree.json --settle

#![forbid(unsafe_code)]

use bldesk_core::{APP_ID, APP_NAME, CONFIG_DIR, URL_SCHEME};
use rune::tok::{self, radius, type_};
use rune::{App, AppSpec, Cx, El, col, el, row, text};

#[derive(Default)]
struct State {
    dark: bool,
}

fn view(s: &State, cx: &mut Cx<State>) -> El {
    let dark = s.dark || cx.system_dark();
    let t = tok::theme(dark);

    let badge = el()
        .key("status-badge")
        .role("status")
        .px(10.0)
        .py(4.0)
        .radius(radius::SM)
        .fill(tok::accent(0, dark).alpha(0.18))
        .child(
            text("Phase 1 scaffold OK")
                .font(type_::LABEL)
                .color(tok::accent(0, dark)),
        );

    let info = col()
        .key("identity-card")
        .w_full()
        .max_w(520.0)
        .gap(8.0)
        .padding(20.0)
        .radius(radius::LG)
        .fill(t.card)
        .border(1.0, t.card_border)
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .child(
                    text(APP_NAME)
                        .key("app-title")
                        .role("heading")
                        .level(1)
                        .font(type_::TITLE)
                        .color(t.text),
                )
                .child(badge),
        )
        .child(
            text(format!("App ID: {APP_ID}"))
                .font(type_::BODY)
                .color(t.text_secondary),
        )
        .child(
            text(format!("Config dir: {CONFIG_DIR}  ·  Scheme: {URL_SCHEME}://"))
                .font(type_::BODY)
                .color(t.text_secondary),
        );

    col()
        .key("root")
        .w_full()
        .h_full()
        .center()
        .padding(24.0)
        .fill(t.bg)
        .child(info)
}

fn build_app() -> App<State> {
    rune::set_app_id(APP_ID);
    App::new(AppSpec::<State> {
        scenes: &[("dark", |s| s.dark = true), ("light", |s| s.dark = false)],
        ..AppSpec::new(APP_NAME, (1024.0, 680.0), State::default, view)
    })
    .strict_keys(true)
}

fn main() {
    build_app().run();
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::Env;
    use rune::rune_json::Value;

    #[test]
    fn headless_runtime_renders_identity_card() {
        let mut rt = build_app().headless_runtime((1024.0, 680.0), Env::new(true, 1.0));
        rt.frame(0.0);
        let tree = rt.accessibility_json();
        let has_key = |node: &Value, key: &str| -> bool {
            fn walk(n: &Value, key: &str) -> bool {
                if n.get("key").and_then(Value::as_str) == Some(key) {
                    return true;
                }
                n.get("children")
                    .and_then(Value::as_array)
                    .is_some_and(|arr| arr.iter().any(|c| walk(c, key)))
            }
            walk(&node, key)
        };
        assert!(has_key(&tree, "app-title"));
        assert!(has_key(&tree, "status-badge"));
        assert!(rt.duplicate_keys().is_empty());
    }
}
