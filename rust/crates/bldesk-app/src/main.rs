//! BLDesk (Rune) desktop application entry point (owned by `@app-shell`).

#![forbid(unsafe_code)]

pub mod async_io;
pub mod shell;
pub mod state;
pub mod theme;
pub mod views;
pub mod zoom;

use async_io::CliConfig;
use bldesk_core::{APP_ID, APP_NAME};
use rune::{App, AppSpec};
use state::AppState;

fn default_state() -> AppState {
    AppState::new(
        bldesk_core::api::DEFAULT_BASE_URL.to_owned(),
        None,
        true,
        rune::is_headless(),
    )
}

fn build_app(cfg: CliConfig) -> App<AppState> {
    rune::set_app_id(APP_ID);
    let headless = rune::is_headless();
    let api_base = cfg.api_base_url;
    let token = cfg.token;
    App::new(AppSpec::<AppState> {
        scenes: &[
            ("dark", |s| {
                s.dark = true;
                s.load_demo_fixture();
            }),
            ("light", |s| {
                s.dark = false;
                s.load_demo_fixture();
            }),
        ],
        ..AppSpec::new(APP_NAME, (1280.0, 840.0), default_state, shell::view)
    })
    .init(move || AppState::new(api_base.clone(), token.clone(), true, headless))
    .strict_keys(true)
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let cfg = CliConfig::from_env_and_args(&args);
    build_app(cfg).run();
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::Env;

    #[test]
    fn headless_runtime_renders_shell_scaffold() {
        let cfg = CliConfig {
            api_base_url: bldesk_core::api::DEFAULT_BASE_URL.to_owned(),
            token: None,
        };
        let mut rt = build_app(cfg).headless_runtime((1024.0, 680.0), Env::new(true, 1.0));
        rt.frame(0.0);
        assert!(rt.duplicate_keys().is_empty());
    }
}
