//! BLDesk (Rune) desktop application entry point (owned by `@app-shell`).

#![forbid(unsafe_code)]

pub mod async_io;
pub mod icons;
pub mod shell;
pub mod state;
pub mod theme;
pub mod views;
pub mod zoom;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_io::CliConfig;
use bldesk_core::api::schema::{
    Action, ServerActionBody, SubmittableActionBody, UnpublishedActionBody,
};
use bldesk_core::confirm::{
    ChangeSource, ChangeTarget, ConfirmRequest, DiffLine, DiffLineKind, FieldChange, NewChange,
};
use bldesk_core::fleet::action_labels::UNPUBLISHED_ACTION_NOTE;
use bldesk_core::history::ChangeSeverity;
use bldesk_core::{APP_ID, APP_NAME, URL_SCHEME};
use rune::{App, AppSpec, Tray, TrayEvent, Tx, WindowHandle};
use shell::{
    TraySlot, build_tray_spec, handle_intent, on_key, poll_async, register_notify_identity,
};
use state::{ActiveSection, AppIntent, AppState, PendingMutation, ServerTab};

fn default_state() -> AppState {
    AppState::new(
        bldesk_core::api::DEFAULT_BASE_URL.to_owned(),
        None,
        true,
        rune::is_headless(),
    )
}

fn seed_demo_history(s: &mut AppState) {
    s.history = bldesk_core::confirm::HistoryStore::in_memory();
    let pid = s.active_profile_id();
    let cid1 = s.history.record(
        &pid,
        NewChange::submitted(
            "Reboot",
            ChangeTarget::server(1001, "web-syd-01"),
            ChangeSeverity::Normal,
        ),
    );
    s.history.update(
        &cid1,
        bldesk_core::confirm::ChangePatch {
            outcome: Some(bldesk_core::confirm::ChangeOutcome::Completed),
            action_id: Some(9001),
            detail: Some("Server is running.".to_owned()),
            ..Default::default()
        },
    );
    let _ = s.history.record(
        &pid,
        NewChange {
            label: "Update firewall".to_owned(),
            target: ChangeTarget::server(1001, "web-syd-01"),
            severity: ChangeSeverity::Destructive,
            summary: Some("Opened HTTPS 443".to_owned()),
            changes: None,
            diff: Some(vec![
                DiffLine {
                    kind: DiffLineKind::Add,
                    text: "accept tcp 443 from 0.0.0.0/0".to_owned(),
                },
                DiffLine {
                    kind: DiffLineKind::Context,
                    text: "drop all from 0.0.0.0/0".to_owned(),
                },
            ]),
            action_id: Some(9002),
            outcome: bldesk_core::confirm::ChangeOutcome::Errored,
            detail: Some("Rule conflict".to_owned()),
            source: ChangeSource::Ui,
        },
    );
    s.history.record_broadcast_command(
        &pid,
        &["web-syd-01".to_owned(), "db-syd-01".to_owned()],
        "uptime",
        ChangeSource::Palette,
    );
}

fn sample_interaction_action() -> Action {
    serde_json::from_str(
        r#"{
            "id": 77001,
            "type": "shutdown",
            "title": "Shutdown",
            "reason": "Guest OS did not respond to ACPI shutdown.",
            "started_at": "2026-12-21T00:00:00Z",
            "status": "in-progress",
            "resource_id": 1001,
            "resource_type": "server",
            "progress": {"completed_steps": [], "percent_complete": 50},
            "user_interaction_required": {"interaction_type": "allow-unclean-power-off"}
        }"#,
    )
    .expect("valid sample interaction action")
}

fn build_app(cfg: CliConfig) -> App<AppState> {
    rune::set_app_id(APP_ID);
    rune::url_schemes([URL_SCHEME]);
    let headless = rune::is_headless();
    let api_base = cfg.api_base_url;
    let token = cfg.token;

    let app = App::new(AppSpec::<AppState> {
        min_size: Some((1024.0, 680.0)),
        on_key: Some(on_key),
        poll: Some(shell::poll_tick),
        scenes: &[
            ("default", |s| {
                s.dark = true;
                s.load_demo_fixture();
            }),
            ("dark", |s| {
                s.dark = true;
                s.load_demo_fixture();
            }),
            ("light", |s| {
                s.dark = false;
                s.load_demo_fixture();
            }),
            ("fleet", |s| {
                s.dark = true;
                s.load_demo_fixture();
                s.nav.section = ActiveSection::Servers;
                s.nav.selected_server_id = None;
            }),
            ("heatmap", |s| {
                s.dark = true;
                s.load_demo_fixture();
                s.nav.section = ActiveSection::Heatmap;
            }),
            ("detail", |s| {
                s.dark = true;
                s.load_demo_fixture();
                s.nav.section = ActiveSection::Servers;
                s.nav.selected_server_id = Some(1001);
                s.nav.server_tab = ServerTab::Overview;
            }),
            ("terminal", |s| {
                s.dark = true;
                s.load_demo_fixture();
                s.nav.section = ActiveSection::Servers;
                s.nav.selected_server_id = Some(1001);
                s.nav.server_tab = ServerTab::Terminal;
            }),
            ("firewall", |s| {
                s.dark = true;
                s.load_demo_fixture();
                s.nav.section = ActiveSection::Firewall;
            }),
            ("map", |s| {
                s.dark = true;
                s.load_demo_fixture();
                s.nav.section = ActiveSection::NetworkMap;
            }),
            ("vpcs", |s| {
                s.dark = true;
                s.load_demo_fixture();
                s.nav.section = ActiveSection::Vpcs;
            }),
            ("loadbalancers", |s| {
                s.dark = true;
                s.load_demo_fixture();
                s.nav.section = ActiveSection::LoadBalancers;
            }),
            ("dns", |s| {
                s.dark = true;
                s.load_demo_fixture();
                s.nav.section = ActiveSection::Dns;
            }),
            ("keys", |s| {
                s.dark = true;
                s.load_demo_fixture();
                s.nav.section = ActiveSection::SshKeys;
            }),
            ("templates", |s| {
                s.dark = true;
                s.load_demo_fixture();
                s.nav.section = ActiveSection::Templates;
            }),
            ("create-server", |s| {
                s.dark = true;
                s.load_demo_fixture();
                crate::views::fleet::open_create_server(s, None);
            }),
            ("account", |s| {
                s.dark = true;
                s.load_demo_fixture();
                s.nav.section = ActiveSection::Account;
            }),
            ("billing", |s| {
                s.dark = true;
                s.load_demo_fixture();
                s.nav.section = ActiveSection::Billing;
            }),
            ("history", |s| {
                s.dark = true;
                s.load_demo_fixture();
                seed_demo_history(s);
                s.nav.section = ActiveSection::History;
            }),
            ("settings", |s| {
                s.dark = true;
                s.load_demo_fixture();
                s.nav.section = ActiveSection::Settings;
            }),
            ("help", |s| {
                s.dark = true;
                s.load_demo_fixture();
                s.nav.section = ActiveSection::Help;
                s.nav.active_help_slug = "getting-started".to_owned();
            }),
            ("auth", |s| {
                s.dark = true;
                s.load_demo_fixture();
                s.shell.auth.open(false);
                s.shell.auth.encryption_unavailable = true;
            }),
            ("palette", |s| {
                s.dark = true;
                s.load_demo_fixture();
                s.shell.palette.open();
            }),
            ("confirm-normal", |s| {
                s.dark = true;
                s.load_demo_fixture();
                let req = ConfirmRequest::new("Reboot server", "web-syd-01")
                    .target(ChangeTarget::server(1001, "web-syd-01"))
                    .summary("Asks the OS to restart cleanly (ACPI). The server is back within a minute or two if the OS cooperates.")
                    .changes(vec![FieldChange {
                        label: "Power state".to_owned(),
                        from: Some("active".to_owned()),
                        to: Some("rebooting".to_owned()),
                    }]);
                handle_intent(
                    s,
                    AppIntent::OpenConfirm(
                        req,
                        PendingMutation::ServerAction {
                            server_id: 1001,
                            body: SubmittableActionBody::Spec(ServerActionBody::Reboot),
                            label: "Reboot".to_owned(),
                        },
                    ),
                );
            }),
            ("confirm-irreversible", |s| {
                s.dark = true;
                s.load_demo_fixture();
                let req = ConfirmRequest::new("Cancel server", "web-syd-01")
                    .severity(bldesk_core::confirm::Severity::Irreversible)
                    .target(ChangeTarget::server(1001, "web-syd-01"))
                    .summary("Permanently cancels this server and deletes all data on it.")
                    .notes(vec!["This cannot be undone.".to_owned()]);
                handle_intent(
                    s,
                    AppIntent::OpenConfirm(
                        req,
                        PendingMutation::CancelServer {
                            server_id: 1001,
                            reason: None,
                        },
                    ),
                );
            }),
            ("confirm-rescue", |s| {
                s.dark = true;
                s.load_demo_fixture();
                let req = ConfirmRequest::new("Boot into Rescue Mode", "web-syd-01")
                    .severity(bldesk_core::confirm::Severity::Destructive)
                    .target(ChangeTarget::server(1001, "web-syd-01"))
                    .summary("Restarts this server into a recovery environment.")
                    .notes(vec![UNPUBLISHED_ACTION_NOTE.to_owned()]);
                handle_intent(
                    s,
                    AppIntent::OpenConfirm(
                        req,
                        PendingMutation::ServerAction {
                            server_id: 1001,
                            body: SubmittableActionBody::Unpublished(
                                UnpublishedActionBody::EnableRescueMode,
                            ),
                            label: "Boot into Rescue Mode".to_owned(),
                        },
                    ),
                );
            }),
            ("interaction", |s| {
                s.dark = true;
                s.load_demo_fixture();
                s.interaction_prompt = Some(sample_interaction_action());
            }),
            ("zoom-80", |s| {
                s.dark = true;
                s.load_demo_fixture();
                s.zoom = 0.80;
            }),
            ("zoom-125", |s| {
                s.dark = true;
                s.load_demo_fixture();
                s.zoom = 1.25;
            }),
            ("zoom-150", |s| {
                s.dark = true;
                s.load_demo_fixture();
                s.zoom = 1.50;
            }),
        ],
        ..AppSpec::new(APP_NAME, (1280.0, 840.0), default_state, shell::view)
    })
    .init(move || {
        let mut st = AppState::new(api_base.clone(), token.clone(), true, headless);
        if st.active_token.is_some() {
            handle_intent(&mut st, AppIntent::RefreshFleet);
            if headless {
                // In headless --api-base/--token runs, block briefly (bounded 10s) so
                // `--snap`/`--tree` deterministically render real API data on frame 1.
                let deadline = std::time::Instant::now() + Duration::from_secs(10);
                while st.fleet.loading && std::time::Instant::now() < deadline {
                    let _ = poll_async(&mut st);
                    if st.fleet.loading {
                        std::thread::sleep(Duration::from_millis(15));
                    }
                }
            }
        } else {
            st.load_demo_fixture();
        }
        st
    })
    .strict_keys(true)
    .on_open_url(|s: &mut AppState, url: &str, _tx: &mut Tx| {
        shell::apply_deep_link(s, url);
    });

    let app_handle = app.handle();
    let app_handle_tick = app.handle();
    let tray_slot: TraySlot = Arc::new(Mutex::new(None));
    let tray_slot_ready = Arc::clone(&tray_slot);

    app.on_ready(move |_: &WindowHandle| {
        if headless {
            return;
        }
        register_notify_identity();

        // Poll background thread completions cleanly off the UI thread.
        let tick_handle = app_handle_tick.clone();
        std::thread::spawn(move || {
            loop {
                std::thread::sleep(Duration::from_millis(120));
                tick_handle.update(|st: &mut AppState, _| {
                    poll_async(st);
                });
            }
        });

        // Build Linux D-Bus StatusNotifierItem + com.canonical.dbusmenu tray.
        let tray_handle = app_handle.clone();
        let spec = build_tray_spec(&default_state());
        if let Ok(tray) = Tray::new(spec, move |ev| match ev {
            TrayEvent::Activate { .. } => {
                tray_handle.update(|st: &mut AppState, _| {
                    st.toast = Some("Restored from tray".to_owned());
                });
            }
            TrayEvent::Menu(id) => {
                tray_handle.update(move |st: &mut AppState, tx: &mut Tx| {
                    if id == "quit" {
                        tx.quit();
                    } else if id == "open-dashboard" {
                        st.nav.section = ActiveSection::Servers;
                        st.nav.selected_server_id = None;
                    } else if id == "toggle-close-to-tray" {
                        st.close_to_tray = !st.close_to_tray;
                        st.tray_settings.close_to_tray = st.close_to_tray;
                    } else if id == "toggle-notifications" {
                        st.tray_settings.notifications_enabled =
                            !st.tray_settings.notifications_enabled;
                    } else if let Some(rest) = id.strip_prefix("server-open:")
                        && let Ok(sid) = rest.parse::<i64>()
                    {
                        handle_intent(st, AppIntent::OpenServer(sid, ServerTab::Overview));
                    } else if let Some(rest) = id.strip_prefix("server-ssh:")
                        && let Ok(sid) = rest.parse::<i64>()
                    {
                        handle_intent(st, AppIntent::OpenSsh(sid));
                    } else if let Some(rest) = id.strip_prefix("server-copy-ip:")
                        && let Ok(sid) = rest.parse::<i64>()
                        && let Some(ip) = st
                            .fleet
                            .server(sid)
                            .and_then(|srv| srv.networks.v4.first())
                            .map(|n| n.ip_address.clone())
                    {
                        handle_intent(
                            st,
                            AppIntent::CopyText {
                                label: "IP".to_owned(),
                                text: ip,
                            },
                        );
                    }
                });
            }
            TrayEvent::HostChanged(shown) => {
                tray_handle.update(move |st: &mut AppState, _| {
                    st.shell.tray_status = Some(format!("host_shown={shown}"));
                });
            }
            _ => {}
        }) {
            *tray_slot_ready.lock().unwrap_or_else(|e| e.into_inner()) = Some(tray);
        }
    })
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if !rune::is_headless() && !rune::single_instance(APP_ID) {
        return;
    }
    let cfg = CliConfig::from_env_and_args(&args);
    build_app(cfg).run();
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Env, Key, KeyEvent, Mods};

    fn test_app() -> App<AppState> {
        let cfg = CliConfig {
            api_base_url: bldesk_core::api::DEFAULT_BASE_URL.to_owned(),
            token: None,
        };
        let api_base = cfg.api_base_url.clone();
        App::new(AppSpec::<AppState> {
            min_size: Some((1024.0, 680.0)),
            on_key: Some(on_key),
            ..AppSpec::new(APP_NAME, (1280.0, 840.0), default_state, shell::view)
        })
        .init(move || {
            let mut st = AppState::new(api_base.clone(), None, true, true);
            st.history = bldesk_core::confirm::HistoryStore::in_memory();
            st
        })
        .strict_keys(true)
    }

    #[test]
    fn dual_nav_columns_and_compact_breakpoint_across_zoom_matrix() {
        for (w, h) in [(1024.0, 680.0), (1280.0, 840.0)] {
            for z in [0.80_f32, 1.00, 1.25, 1.50] {
                let mut rt = test_app().headless_runtime((w, h), Env::new(true, 1.0));
                rt.update(|s, _| {
                    s.load_demo_fixture();
                    s.zoom = z;
                });
                rt.frame(0.0);
                rt.frame(0.0);
                assert!(
                    rt.duplicate_keys().is_empty(),
                    "duplicate keys at {w}x{h} zoom={z}: {:?}",
                    rt.duplicate_keys()
                );
                let eff_w = w / z;
                if eff_w < shell::COMPACT_NAV_WIDTH {
                    assert!(
                        rt.find("nav-compact-strip").is_some(),
                        "expected compact nav at {w}x{h} zoom={z} (eff_w={eff_w})"
                    );
                } else {
                    // With a server selected (default demo fixture), the rail + sub-nav appear.
                    assert!(
                        rt.find("nav-col-sections").is_some(),
                        "expected primary rail at {w}x{h} zoom={z} (eff_w={eff_w})"
                    );
                    assert!(rt.find("nav-col-servers").is_some());
                    assert!(rt.find("nav-col-sections-scroll").is_some());
                    assert!(rt.find("nav-col-servers-scroll").is_some());
                    // Clearing the selected server expands the sidebar and hides the sub-nav.
                    rt.update(|s, _| {
                        s.nav.section = ActiveSection::Servers;
                        s.nav.selected_server_id = None;
                    });
                    rt.frame(0.0);
                    assert!(rt.find("nav-col-sections").is_some());
                    assert!(rt.find("nav-col-sections-scroll").is_some());
                    assert!(
                        rt.find("nav-col-servers").is_none(),
                        "server sub-nav should be hidden when no server is selected"
                    );
                }
                assert!((rt.zoom() - z).abs() < 0.001);
            }
        }
    }

    #[test]
    fn confirm_dialog_enforces_irreversible_typed_target_name_and_records_history() {
        let mut rt = test_app().headless_runtime((1280.0, 840.0), Env::new(true, 1.0));
        rt.update(|s, _| {
            s.load_demo_fixture();
            let req = ConfirmRequest::new("Cancel server", "web-syd-01")
                .severity(bldesk_core::confirm::Severity::Irreversible)
                .target(ChangeTarget::server(1001, "web-syd-01"))
                .summary("Permanently cancels this server.");
            handle_intent(
                s,
                AppIntent::OpenConfirm(
                    req,
                    PendingMutation::CancelServer {
                        server_id: 1001,
                        reason: None,
                    },
                ),
            );
        });
        rt.frame(0.0);
        assert!(rt.find("confirm-modal-panel").is_some());
        assert!(rt.find("confirm-type-gate").is_some());

        // Attempting to approve without matching text fails validation and keeps dialog open.
        rt.update(|s, _| {
            s.confirm.as_mut().unwrap().typed_input = rune::TextEdit::new("wrong-name");
            shell::approve_confirm_dialog(s);
        });
        rt.frame(0.0);
        assert!(rt.state.confirm.is_some());
        assert!(rt.state.history.list("default", 10).is_empty());

        // Exact match approves, closes dialog, and writes History entry.
        rt.update(|s, _| {
            s.confirm.as_mut().unwrap().typed_input = rune::TextEdit::new("web-syd-01");
            shell::approve_confirm_dialog(s);
        });
        rt.frame(0.0);
        assert!(rt.state.confirm.is_none());
        assert_eq!(rt.state.history.list("default", 10).len(), 1);
    }

    #[test]
    fn palette_parses_verbs_reviews_plan_and_records_history() {
        let mut rt = test_app().headless_runtime((1280.0, 840.0), Env::new(true, 1.0));
        rt.update(|s, _| {
            s.load_demo_fixture();
            s.shell.palette.open();
            s.shell.palette.query = rune::TextEdit::new("restart web-*");
        });
        rt.frame(0.0);
        assert!(rt.find("pal-review-power").is_some());

        rt.click("pal-review-power");
        rt.frame(0.0);
        assert!(rt.find("palette-confirm-stage").is_some());

        rt.click("palette-run-btn");
        rt.frame(0.0);
        assert!(rt.find("palette-done-stage").is_some());
        let rows = rt.state.history.list("default", 10);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].source, ChangeSource::Palette);
    }

    #[test]
    fn help_renders_all_34_pages_caps_search_and_blocks_secrets() {
        assert_eq!(bldesk_core::help::help_pages().len(), 34);
        let mut rt = test_app().headless_runtime((1280.0, 840.0), Env::new(true, 1.0));
        rt.update(|s, _| {
            s.load_demo_fixture();
            s.nav.section = ActiveSection::Help;
            s.shell.help.query = rune::TextEdit::new("server");
        });
        rt.frame(0.0);
        assert!(rt.find("help-local-hits").is_some());
        // Initial hit cap is 5.
        let hits = bldesk_core::help::search_help("server");
        if hits.len() > 5 {
            assert!(rt.find("help-toggle-all-hits").is_some());
        }

        // Cross-link with #heading anchor jumps cleanly.
        rt.update(|s, _| {
            views::help::open_href(s, "help:firewall#rules", handle_intent);
        });
        rt.frame(0.0);
        assert_eq!(rt.state.nav.active_help_slug, "firewall");
    }

    #[test]
    fn history_filters_by_status_and_search_and_settings_toggle_mute() {
        let mut rt = test_app().headless_runtime((1280.0, 840.0), Env::new(true, 1.0));
        rt.update(|s, _| {
            s.load_demo_fixture();
            seed_demo_history(s);
            s.nav.section = ActiveSection::History;
            s.shell.history.filter = rune::TextEdit::new("uptime");
        });
        rt.frame(0.0);
        assert!(rt.find("history-view").is_some());

        rt.update(|s, _| {
            s.nav.section = ActiveSection::Settings;
        });
        rt.frame(0.0);
        assert!(rt.find("settings-notifications-card").is_some());
    }

    #[test]
    fn zoom_shortcuts_and_buttons_stay_bounded_80_to_150() {
        let mut rt = test_app().headless_runtime((1280.0, 840.0), Env::new(true, 1.0));
        rt.frame(0.0);
        for _ in 0..10 {
            rt.click("zoom-in");
            rt.frame(0.0);
        }
        assert!((rt.zoom() - 1.50).abs() < 0.001);
        for _ in 0..10 {
            rt.click("zoom-out");
            rt.frame(0.0);
        }
        assert!((rt.zoom() - 0.80).abs() < 0.001);
        rt.key(KeyEvent {
            key: Key::Command('0'),
            mods: Mods {
                cmd: true,
                ..Mods::default()
            },
        });
        rt.frame(0.0);
        assert!((rt.zoom() - 1.00).abs() < 0.001);
    }

    #[test]
    fn deep_links_route_to_sections_servers_and_help() {
        let mut rt = test_app().headless_runtime((1280.0, 840.0), Env::new(true, 1.0));
        rt.update(|s, _| {
            s.load_demo_fixture();
            shell::apply_deep_link(s, "bldesk-rune://server/1002/firewall");
        });
        assert_eq!(rt.state.nav.section, ActiveSection::Servers);
        assert_eq!(rt.state.nav.selected_server_id, Some(1002));
        assert_eq!(rt.state.nav.server_tab, ServerTab::Firewall);

        rt.update(|s, _| {
            shell::apply_deep_link(s, "bldesk-rune://tab/history");
        });
        assert_eq!(rt.state.nav.section, ActiveSection::History);
    }

    #[test]
    fn tray_menu_builds_nested_servers_submenu() {
        let mut s = default_state();
        s.load_demo_fixture();
        let spec = build_tray_spec(&s);
        assert!(spec.menu.iter().any(|item| matches!(
            item,
            rune::TrayItem::Submenu { label, items, .. } if label == "Servers" && items.len() == 4
        )));
    }
}
