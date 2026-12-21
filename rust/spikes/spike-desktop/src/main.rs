//! Phase 1 Spike 3: Desktop Integration on Linux in Rune.
//!
//! Covers system tray (`dbus` / StatusNotifierItem + `com.canonical.dbusmenu`), desktop
//! notifications with per-kind mute filtering, `bldesk-rune://` deep links, single-instance
//! forwarding, off-UI-thread OS keyring credentials (no silent plaintext fallback), and bounded
//! 80–150% zoom with two independently scrollable navigation columns.

#![forbid(unsafe_code)]

mod deeplink;
mod notifications;
mod selftest;
mod tray_menu;
mod vault;
mod zoom;

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use bldesk_core::{URL_SCHEME, ZOOM_DEFAULT};
use deeplink::{TOP_TABS, format_deep_link, parse_deep_link};
use notifications::{
    NotificationKind, NotifyOutcome, SPIKE_APP_ID, SPIKE_APP_NAME, TraySettings, register_identity,
    send_filtered,
};
const SPIKE_CONFIG_DIR: &str = "bldesk-rune-spike";
use rune::tok::{self, radius, space, type_};
use rune::{
    App, AppSpec, Color, Cx, El, Key, KeyEvent, ScrollSpec, Tray, TrayEvent, Tx, WindowHandle, col,
    el, popup_menu_supported, row, spacer, text,
};
use rune_notify::Urgency;
use tray_menu::{FleetSummary, build_tray_menu, build_tray_spec};
use vault::{StorageMode, decide_storage_mode};
use zoom::{ZoomAction, clamp_zoom, step_zoom, zoom_action_for_key};

#[derive(Clone)]
struct ServerRow {
    id: u64,
    name: &'static str,
    region: &'static str,
    status: &'static str,
    ip: &'static str,
}

const SAMPLE_SERVERS: &[ServerRow] = &[
    ServerRow {
        id: 101,
        name: "web-01",
        region: "syd",
        status: "active",
        ip: "203.0.113.10",
    },
    ServerRow {
        id: 102,
        name: "api-01",
        region: "mel",
        status: "active",
        ip: "203.0.113.20",
    },
    ServerRow {
        id: 103,
        name: "batch-dev",
        region: "bne",
        status: "off",
        ip: "203.0.113.30",
    },
    ServerRow {
        id: 104,
        name: "edge-per",
        region: "per",
        status: "active",
        ip: "203.0.113.40",
    },
    ServerRow {
        id: 105,
        name: "db-standby",
        region: "syd",
        status: "other",
        ip: "—",
    },
    ServerRow {
        id: 106,
        name: "worker-01",
        region: "syd",
        status: "active",
        ip: "203.0.113.60",
    },
    ServerRow {
        id: 107,
        name: "worker-02",
        region: "mel",
        status: "active",
        ip: "203.0.113.61",
    },
    ServerRow {
        id: 108,
        name: "cache-01",
        region: "bne",
        status: "active",
        ip: "203.0.113.70",
    },
    ServerRow {
        id: 109,
        name: "metrics-01",
        region: "syd",
        status: "active",
        ip: "203.0.113.80",
    },
    ServerRow {
        id: 110,
        name: "backup-01",
        region: "per",
        status: "off",
        ip: "203.0.113.90",
    },
    ServerRow {
        id: 111,
        name: "proxy-01",
        region: "mel",
        status: "active",
        ip: "203.0.113.100",
    },
    ServerRow {
        id: 112,
        name: "ci-runner-01",
        region: "syd",
        status: "active",
        ip: "203.0.113.110",
    },
];

struct State {
    dark: bool,
    zoom: f32,
    active_tab: String,
    selected_server_id: u64,
    settings: TraySettings,
    fleet: FleetSummary,
    last_deep_link: String,
    last_parsed: String,
    last_notify_status: String,
    last_event: String,
    context_menu_open: bool,
    keyring_available: bool,
    allow_unencrypted: bool,
    vault_status: String,
    tray_status: String,
    single_instance_status: String,
}

impl Default for State {
    fn default() -> Self {
        let sample_url = "bldesk-rune://server/101/firewall?account=demo";
        let parsed = parse_deep_link(sample_url)
            .map(|l| l.summary())
            .unwrap_or_else(|| "invalid".into());
        Self {
            dark: true,
            zoom: ZOOM_DEFAULT,
            active_tab: "servers".into(),
            selected_server_id: 101,
            settings: TraySettings::default(),
            fleet: FleetSummary::sample(),
            last_deep_link: sample_url.into(),
            last_parsed: parsed,
            last_notify_status: "Ready (D-Bus org.freedesktop.Notifications)".into(),
            last_event: "Startup".into(),
            context_menu_open: false,
            keyring_available: false,
            allow_unencrypted: false,
            vault_status: "Refusing plaintext fallback (no opt-in)".into(),
            tray_status: "StatusNotifierItem + com.canonical.dbusmenu (dbus)".into(),
            single_instance_status: "Unix socket ready ($XDG_RUNTIME_DIR)".into(),
        }
    }
}

impl State {
    fn apply_deep_link(&mut self, raw: &str) {
        self.last_deep_link = raw.to_owned();
        match parse_deep_link(raw) {
            Some(link) => {
                self.last_parsed = link.summary();
                match &link {
                    deeplink::DeepLink::Server { server_id, .. }
                    | deeplink::DeepLink::Console { server_id, .. }
                    | deeplink::DeepLink::Ssh { server_id, .. } => {
                        self.active_tab = "servers".into();
                        self.selected_server_id = *server_id;
                    }
                    deeplink::DeepLink::Tab { tab, .. } => {
                        self.active_tab = tab.clone();
                    }
                    deeplink::DeepLink::Help { .. } => {
                        self.active_tab = "help".into();
                    }
                    deeplink::DeepLink::Home { .. } => {}
                }
                self.last_event = format!("Deep link -> {}", self.last_parsed);
            }
            None => {
                self.last_parsed = "rejected (invalid URL)".into();
                self.last_event = format!("Rejected deep link: {raw}");
            }
        }
    }

    fn refresh_vault_status(&mut self) {
        self.vault_status =
            match decide_storage_mode(self.keyring_available, self.allow_unencrypted) {
                Ok(StorageMode::OsKeyring) => "OS Keyring (Secret Service over D-Bus)".into(),
                Ok(StorageMode::ExplicitUnencryptedOptIn) => {
                    "WARNING: Explicit unencrypted opt-in enabled".into()
                }
                Err(err) => err.to_string(),
            };
    }

    fn set_zoom(&mut self, next: f32) {
        self.zoom = clamp_zoom(next);
        self.last_event = format!("Zoom -> {}%", (self.zoom * 100.0).round() as u32);
    }
}

fn on_key(s: &mut State, ev: &KeyEvent, _tx: &mut Tx) -> bool {
    if let Some(action) = zoom_action_for_key(ev) {
        s.set_zoom(step_zoom(s.zoom, action));
        return true;
    }
    if ev.key == Key::Escape && s.context_menu_open {
        s.context_menu_open = false;
        return true;
    }
    false
}

fn pill(label: impl Into<String>, fg: Color, bg: Color) -> El {
    el().px(8.0).py(3.0).radius(radius::SM).fill(bg).child(
        text(label.into())
            .font(type_::LABEL)
            .color(fg)
            .a11y_hidden(),
    )
}

fn small_button(
    key: String,
    label: impl Into<String>,
    t: tok::Theme,
    accent: Option<Color>,
    on_press: impl Fn(&mut State) + 'static,
) -> El {
    let text_str = label.into();
    let bg = accent.unwrap_or(t.control_off);
    let fg = if accent.is_some() {
        Color::WHITE
    } else {
        t.text
    };
    row()
        .key(key)
        .role("button")
        .label(text_str.clone())
        .focusable(true)
        .h(26.0)
        .px(space::S2)
        .center()
        .radius(radius::SM)
        .fill(bg)
        .hover(t.hover)
        .press(t.press)
        .on_press(on_press)
        .child(text(text_str).font(type_::LABEL).color(fg).a11y_hidden())
}

fn card(key: &'static str, title: &'static str, t: tok::Theme) -> El {
    col()
        .key(key)
        .w_full()
        .gap(8.0)
        .padding(12.0)
        .radius(radius::MD)
        .fill(t.card)
        .border(1.0, t.card_border)
        .child(text(title).font(type_::BODY).color(t.text))
}

fn view(s: &State, cx: &mut Cx<State>) -> El {
    cx.zoom(s.zoom);
    let dark = s.dark;
    let t = tok::theme(dark);
    let accent = tok::accent(0, dark);
    let ok_color = Color::srgb_u8(56, 199, 115);
    let warn_color = Color::srgb_u8(242, 166, 51);
    let err_color = Color::srgb_u8(235, 87, 87);

    let popup_supported = popup_menu_supported();
    let zoom_pct = (s.zoom * 100.0).round() as u32;

    // Top bar
    let topbar = row()
        .key("topbar")
        .w_full()
        .h(46.0)
        .px(space::S3)
        .gap(space::S2)
        .center_y()
        .fill(t.card)
        .border_sides([0.0, 0.0, 1.0, 0.0], t.card_border)
        .child(
            text(SPIKE_APP_NAME)
                .key("app-title")
                .font(type_::TITLE)
                .color(t.text),
        )
        .child(pill(
            format!("{}://", URL_SCHEME),
            accent,
            accent.alpha(0.16),
        ))
        .child(spacer())
        .child(small_button("zoom-out".into(), "−", t, None, |s| {
            s.set_zoom(step_zoom(s.zoom, ZoomAction::Out))
        }))
        .child(small_button(
            "zoom-reset".into(),
            format!("{zoom_pct}%"),
            t,
            Some(accent),
            |s| s.set_zoom(step_zoom(s.zoom, ZoomAction::Reset)),
        ))
        .child(small_button("zoom-in".into(), "+", t, None, |s| {
            s.set_zoom(step_zoom(s.zoom, ZoomAction::In))
        }))
        .child(small_button(
            "toggle-context-menu".into(),
            "In-app Menu",
            t,
            None,
            |s| s.context_menu_open = !s.context_menu_open,
        ))
        .child(small_button(
            "toggle-theme".into(),
            if dark { "Light" } else { "Dark" },
            t,
            None,
            |s| s.dark = !s.dark,
        ));

    // Primary scrollable navigation column (16 BLDesk top tabs)
    let mut primary_list = col()
        .key("primary-nav-items")
        .w_full()
        .gap(2.0)
        .padding(6.0);
    for tab in TOP_TABS {
        let active = s.active_tab == *tab;
        let tab_owned = (*tab).to_owned();
        primary_list = primary_list.child(
            row()
                .key(format!("nav-tab-{tab}"))
                .role("button")
                .label(format!("Tab {tab}"))
                .focusable(true)
                .w_full()
                .h(30.0)
                .px(8.0)
                .center_y()
                .radius(radius::SM)
                .fill(if active {
                    accent.alpha(0.20)
                } else {
                    Color::TRANSPARENT
                })
                .hover(t.hover)
                .on_press(move |s: &mut State| {
                    s.active_tab = tab_owned.clone();
                    let url = format_deep_link(&deeplink::DeepLink::Tab {
                        tab: tab_owned.clone(),
                        account: None,
                    });
                    s.apply_deep_link(&url);
                })
                .child(
                    text(*tab)
                        .font(type_::LABEL)
                        .color(if active { accent } else { t.text })
                        .truncate(),
                ),
        );
    }

    let primary_nav = col()
        .key("nav-col-primary")
        .w(148.0)
        .h_full()
        .min_h(0.0)
        .fill(t.card)
        .border_sides([0.0, 1.0, 0.0, 0.0], t.card_border)
        .child(
            row()
                .w_full()
                .h(28.0)
                .px(10.0)
                .center_y()
                .border_sides([0.0, 0.0, 1.0, 0.0], t.card_border)
                .child(
                    text("SECTIONS (16)")
                        .font(type_::LABEL)
                        .color(t.text_secondary),
                ),
        )
        .child(
            primary_list
                .grow(1.0)
                .min_h(0.0)
                .scroll(ScrollSpec::default()),
        );

    // Secondary scrollable navigation column (12 servers)
    let mut secondary_list = col()
        .key("secondary-nav-items")
        .w_full()
        .gap(3.0)
        .padding(6.0);
    for srv in SAMPLE_SERVERS {
        let active = s.selected_server_id == srv.id;
        let dot_color = match srv.status {
            "active" => ok_color,
            "off" => t.text_secondary,
            _ => warn_color,
        };
        let srv_id = srv.id;
        secondary_list = secondary_list.child(
            col()
                .key(format!("srv-row-{srv_id}"))
                .role("button")
                .label(format!("Server {}", srv.name))
                .focusable(true)
                .w_full()
                .gap(2.0)
                .padding(8.0)
                .radius(radius::SM)
                .fill(if active {
                    accent.alpha(0.18)
                } else {
                    Color::TRANSPARENT
                })
                .hover(t.hover)
                .on_press(move |s: &mut State| {
                    s.selected_server_id = srv_id;
                    let url = format_deep_link(&deeplink::DeepLink::Server {
                        server_id: srv_id,
                        sub_tab: Some("overview".into()),
                        account: None,
                    });
                    s.apply_deep_link(&url);
                })
                .child(
                    row()
                        .w_full()
                        .gap(6.0)
                        .center_y()
                        .child(el().w(7.0).h(7.0).radius(4.0).fill(dot_color))
                        .child(text(srv.name).font(type_::LABEL).color(t.text).truncate())
                        .child(spacer())
                        .child(text(srv.region).font(type_::LABEL).color(t.text_secondary)),
                )
                .child(
                    text(srv.ip)
                        .font(type_::LABEL)
                        .color(t.text_secondary)
                        .truncate(),
                ),
        );
    }

    let secondary_nav = col()
        .key("nav-col-secondary")
        .w(188.0)
        .h_full()
        .min_h(0.0)
        .fill(t.bg)
        .border_sides([0.0, 1.0, 0.0, 0.0], t.card_border)
        .child(
            row()
                .w_full()
                .h(28.0)
                .px(10.0)
                .center_y()
                .border_sides([0.0, 0.0, 1.0, 0.0], t.card_border)
                .child(
                    text("SERVERS (12)")
                        .font(type_::LABEL)
                        .color(t.text_secondary),
                ),
        )
        .child(
            secondary_list
                .grow(1.0)
                .min_h(0.0)
                .scroll(ScrollSpec::default()),
        );

    // Main content cards
    let mut notify_toggles = row().w_full().gap(6.0).flex_wrap();
    notify_toggles = notify_toggles.child(small_button(
        "toggle-notify-master".into(),
        if s.settings.notifications_enabled {
            "Master: ON"
        } else {
            "Master: OFF"
        },
        t,
        if s.settings.notifications_enabled {
            Some(ok_color)
        } else {
            None
        },
        |s| s.settings.notifications_enabled = !s.settings.notifications_enabled,
    ));
    for kind in NotificationKind::ALL {
        let on = s.settings.kind_enabled(kind);
        let active = s.settings.notifications_enabled && on;
        notify_toggles = notify_toggles.child(small_button(
            format!("toggle-{}", kind.id()),
            format!("{}: {}", kind.short_label(), if on { "ON" } else { "OFF" }),
            t,
            if active { Some(accent) } else { None },
            move |s| s.settings.toggle_kind(kind),
        ));
    }

    let tray_card = card("card-tray", "1. System Tray (Linux D-Bus SNI + dbusmenu)", t)
        .child(
            row()
                .w_full()
                .gap(6.0)
                .flex_wrap()
                .child(pill("SNI + dbusmenu v3", ok_color, ok_color.alpha(0.16)))
                .child(pill(
                    format!("Native popup_menu: {popup_supported}"),
                    if popup_supported { ok_color } else { warn_color },
                    warn_color.alpha(0.16),
                ))
                .child(pill("Tray::rect() = None", warn_color, warn_color.alpha(0.14))),
        )
        .child(
            text(format!("{}  ·  {}", s.tray_status, s.fleet.tooltip()))
                .font(type_::LABEL)
                .color(t.text_secondary)
                .wrap(),
        )
        .child(
            text("Native tray context menus DO work via com.canonical.dbusmenu. Missing on Linux: in-window Tx::popup_menu (use in-app overlay) & global menu bar without AppMenu.Registrar.")
                .font(type_::LABEL)
                .color(t.text_secondary)
                .wrap(),
        );

    let notify_card = card("card-notify", "2. Desktop Notifications & Mute Filters", t)
        .child(notify_toggles)
        .child(
            row()
                .w_full()
                .gap(6.0)
                .flex_wrap()
                .center_y()
                .child(small_button(
                    "send-test-notify".into(),
                    "Test Server Notification",
                    t,
                    Some(accent),
                    |s| {
                        let out = send_filtered(
                            &s.settings,
                            Some(NotificationKind::ServerState),
                            "spike-ui-test",
                            "BLDesk Rune Spike",
                            "Server web-01 changed state",
                            Urgency::Normal,
                        );
                        s.last_notify_status = match out {
                            NotifyOutcome::Muted => "Muted by notification filter".into(),
                            NotifyOutcome::Posted => {
                                "Posted via org.freedesktop.Notifications".into()
                            }
                            NotifyOutcome::BackendUnavailable => {
                                "Backend unavailable (headless or no daemon)".into()
                            }
                            NotifyOutcome::Rejected => "Post rejected by D-Bus worker".into(),
                        };
                    },
                ))
                .child(pill(&s.last_notify_status, t.text, t.control_track)),
        );

    let deeplink_card = card("card-deeplink", "3. Deep Links & 4. Single Instance", t)
        .child(
            row()
                .w_full()
                .gap(6.0)
                .flex_wrap()
                .child(small_button(
                    "dl-server".into(),
                    "server/102/network",
                    t,
                    None,
                    |s| {
                        s.apply_deep_link("bldesk-rune://server/102/network?account=prod");
                    },
                ))
                .child(small_button("dl-tab".into(), "tab/dns", t, None, |s| {
                    s.apply_deep_link("bldesk-rune://tab/dns");
                }))
                .child(small_button(
                    "dl-help".into(),
                    "help/firewall#rules",
                    t,
                    None,
                    |s| {
                        s.apply_deep_link("bldesk-rune://help/firewall#rules");
                    },
                ))
                .child(small_button(
                    "dl-bad".into(),
                    "invalid scheme",
                    t,
                    None,
                    |s| {
                        s.apply_deep_link("bldesk://server/101");
                    },
                )),
        )
        .child(
            text(format!("Last URL: {}", s.last_deep_link))
                .font(type_::LABEL)
                .color(t.text)
                .truncate(),
        )
        .child(
            text(format!(
                "Parsed: {}   ·   {}",
                s.last_parsed, s.single_instance_status
            ))
            .font(type_::LABEL)
            .color(t.text_secondary)
            .wrap(),
        );

    let vault_card = card("card-vault", "5. OS Keyring Credentials (Off UI Thread)", t)
        .child(
            row()
                .w_full()
                .gap(6.0)
                .flex_wrap()
                .child(small_button(
                    "vault-sim-keyring".into(),
                    if s.keyring_available {
                        "Keyring: Available"
                    } else {
                        "Keyring: Unavailable"
                    },
                    t,
                    if s.keyring_available {
                        Some(ok_color)
                    } else {
                        None
                    },
                    |s| {
                        s.keyring_available = !s.keyring_available;
                        s.refresh_vault_status();
                    },
                ))
                .child(small_button(
                    "vault-opt-in".into(),
                    if s.allow_unencrypted {
                        "Unencrypted Opt-in: YES"
                    } else {
                        "Unencrypted Opt-in: NO"
                    },
                    t,
                    if s.allow_unencrypted && !s.keyring_available {
                        Some(err_color)
                    } else {
                        None
                    },
                    |s| {
                        s.allow_unencrypted = !s.allow_unencrypted;
                        s.refresh_vault_status();
                    },
                )),
        )
        .child(
            text(&s.vault_status)
                .font(type_::LABEL)
                .color(if !s.keyring_available && s.allow_unencrypted {
                    err_color
                } else {
                    t.text_secondary
                })
                .wrap(),
        );

    let zoom_card = card("card-zoom", "6. Bounded 80–150% Zoom & Meta", t)
        .child(
            text(format!(
                "Zoom: {zoom_pct}% (bounds 80–150%, Ctrl+/Ctrl-/Ctrl+0)  ·  App ID: {SPIKE_APP_ID}  ·  Config: {SPIKE_CONFIG_DIR}"
            ))
            .font(type_::LABEL)
            .color(t.text_secondary)
            .wrap(),
        )
        .child(
            text(format!("Last event: {}", s.last_event))
                .font(type_::LABEL)
                .color(t.text)
                .truncate(),
        );

    let content_inner = col()
        .key("content-items")
        .w_full()
        .gap(10.0)
        .padding(12.0)
        .child(tray_card)
        .child(notify_card)
        .child(deeplink_card)
        .child(vault_card)
        .child(zoom_card);

    let content = content_inner
        .grow(1.0)
        .h_full()
        .min_w(0.0)
        .min_h(0.0)
        .scroll(ScrollSpec::default());

    let body = row()
        .key("workspace-body")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .child(primary_nav)
        .child(secondary_nav)
        .child(content);

    let mut root = col()
        .key("root")
        .w_full()
        .h_full()
        .fill(t.bg)
        .child(topbar)
        .child(body);

    // Demonstrates in-app popup menu fallback for Linux (where Tx::popup_menu is unsupported).
    if s.context_menu_open {
        let srv_id = s.selected_server_id;
        let menu_box = col()
            .key("in-app-context-menu")
            .role("menu")
            .label(format!("Server #{srv_id} context menu"))
            .modal(true, |s: &mut State| s.context_menu_open = false)
            .w(210.0)
            .gap(2.0)
            .padding(6.0)
            .radius(radius::MD)
            .fill(t.card)
            .border(1.0, t.card_border)
            .child(
                text(format!("Server #{srv_id} (In-App Menu)"))
                    .font(type_::LABEL)
                    .color(t.text_secondary)
                    .px(8.0)
                    .py(4.0),
            )
            .child(small_button(
                "ctx-open".into(),
                "Open in BLDesk",
                t,
                None,
                move |s| {
                    let url = format_deep_link(&deeplink::DeepLink::Server {
                        server_id: srv_id,
                        sub_tab: Some("overview".into()),
                        account: None,
                    });
                    s.apply_deep_link(&url);
                    s.context_menu_open = false;
                },
            ))
            .child(small_button(
                "ctx-ssh".into(),
                "SSH as root",
                t,
                None,
                move |s| {
                    let url = format_deep_link(&deeplink::DeepLink::Ssh {
                        server_id: srv_id,
                        account: None,
                    });
                    s.apply_deep_link(&url);
                    s.context_menu_open = false;
                },
            ))
            .child(small_button("ctx-close".into(), "Dismiss", t, None, |s| {
                s.context_menu_open = false;
            }));

        let scrim = row()
            .key("context-menu-layer")
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .pt(50.0)
            .pr(16.0)
            .fill(Color::BLACK.alpha(0.25))
            .justify_end()
            .items_start()
            .child(menu_box);
        root = root.child(scrim);
    }

    root
}

fn build_app() -> App<State> {
    let headless = rune::is_headless();
    rune::set_app_id(SPIKE_APP_ID);
    rune::url_schemes([URL_SCHEME]);

    let spec = AppSpec::<State> {
        min_size: Some((1024.0, 680.0)),
        on_key: Some(on_key),
        scenes: &[
            ("default", |s: &mut State| {
                s.dark = true;
                s.zoom = 1.0;
                s.context_menu_open = false;
            }),
            ("zoom-80", |s: &mut State| {
                s.dark = true;
                s.zoom = 0.80;
            }),
            ("zoom-125", |s: &mut State| {
                s.dark = true;
                s.zoom = 1.25;
            }),
            ("zoom-150", |s: &mut State| {
                s.dark = true;
                s.zoom = 1.50;
            }),
            ("context-menu", |s: &mut State| {
                s.dark = true;
                s.zoom = 1.0;
                s.context_menu_open = true;
            }),
        ],
        ..AppSpec::new(
            "BLDesk Spike: Desktop Integration",
            (1280.0, 840.0),
            State::default,
            view,
        )
    };

    let tray_slot: Arc<Mutex<Option<Tray>>> = Arc::new(Mutex::new(None));
    let app =
        App::new(spec)
            .strict_keys(true)
            .on_open_url(|s: &mut State, url: &str, _tx: &mut Tx| {
                s.apply_deep_link(url);
            });
    let app_handle = app.handle();
    let tray_slot_ready = Arc::clone(&tray_slot);

    app.on_ready(move |_: &WindowHandle| {
        if headless {
            return;
        }
        let _ = register_identity();
        let h = app_handle.clone();
        let spec = build_tray_spec(&FleetSummary::sample(), &TraySettings::default());
        if let Ok(tray) = Tray::new(spec, move |ev| match ev {
            TrayEvent::Activate { .. } => {
                h.update(|s: &mut State, _| s.last_event = "Tray activated".into());
            }
            TrayEvent::Menu(id) => {
                h.update(move |s: &mut State, tx: &mut Tx| {
                    s.last_event = format!("Tray menu: {id}");
                    if id == "quit" {
                        tx.quit();
                    } else if id == "toggle-close-to-tray" {
                        s.settings.close_to_tray = !s.settings.close_to_tray;
                    } else if id == "toggle-notifications" {
                        s.settings.notifications_enabled = !s.settings.notifications_enabled;
                    }
                });
            }
            TrayEvent::HostChanged(shown) => {
                h.update(move |s: &mut State, _| {
                    s.tray_status = format!("StatusNotifierItem host_shown={shown}");
                });
            }
            _ => {}
        }) {
            // Keep tray updated if needed later.
            let _ = build_tray_menu(&FleetSummary::sample(), &TraySettings::default());
            *tray_slot_ready.lock().unwrap_or_else(|e| e.into_inner()) = Some(tray);
        }
    })
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(flag) = args.first().map(String::as_str) {
        match flag {
            "--selftest-tray" => {
                let hold_ms = args
                    .windows(2)
                    .find(|w| w[0] == "--hold-ms")
                    .and_then(|w| w[1].parse::<u64>().ok())
                    .unwrap_or(0);
                std::process::exit(selftest::run_tray_selftest(hold_ms));
            }
            "--selftest-notify" => {
                std::process::exit(selftest::run_notify_selftest());
            }
            "--selftest-keyring" => {
                std::process::exit(selftest::run_keyring_selftest());
            }
            "--selftest-scheme" => {
                std::process::exit(selftest::run_scheme_selftest());
            }
            "--selftest-instance" => {
                let ready = args
                    .get(1)
                    .map(PathBuf::from)
                    .unwrap_or_else(|| PathBuf::from("/tmp/spike-instance.ready"));
                let log = args
                    .get(2)
                    .map(PathBuf::from)
                    .unwrap_or_else(|| PathBuf::from("/tmp/spike-instance.log"));
                let timeout = args.get(3).and_then(|s| s.parse::<u64>().ok()).unwrap_or(8);
                std::process::exit(selftest::run_instance_mode(ready, log, timeout));
            }
            _ => {}
        }
    }

    if !rune::is_headless() && !rune::single_instance(SPIKE_APP_ID) {
        return;
    }

    build_app().run();
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Env, Mods};

    #[test]
    fn headless_runtime_renders_dual_nav_and_clamps_zoom_across_sizes() {
        for (w, h) in [(1024.0, 680.0), (1280.0, 840.0)] {
            for target_zoom in [0.80f32, 1.00, 1.25, 1.50] {
                let mut rt = build_app().headless_runtime((w, h), Env::new(true, 1.0));
                rt.update(|s, _| s.set_zoom(target_zoom));
                rt.frame(1.0 / 60.0);
                assert!(
                    rt.duplicate_keys().is_empty(),
                    "duplicate keys at {w}x{h} zoom={target_zoom}: {:?}",
                    rt.duplicate_keys()
                );
                assert!(rt.find("nav-col-primary").is_some());
                assert!(rt.find("nav-col-secondary").is_some());
                assert!(rt.find("content-items").is_some());
                assert!((rt.zoom() - target_zoom).abs() < 0.001);
            }
        }
    }

    #[test]
    fn zoom_buttons_and_keyboard_shortcuts_stay_bounded() {
        let mut rt = build_app().headless_runtime((1024.0, 680.0), Env::new(true, 1.0));
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.zoom(), 1.0);

        for _ in 0..8 {
            rt.click("zoom-in");
            rt.frame(1.0 / 60.0);
        }
        assert!((rt.zoom() - 1.50).abs() < 0.001);

        rt.click("zoom-reset");
        rt.frame(1.0 / 60.0);
        assert!((rt.zoom() - 1.00).abs() < 0.001);

        for _ in 0..8 {
            rt.click("zoom-out");
            rt.frame(1.0 / 60.0);
        }
        assert!((rt.zoom() - 0.80).abs() < 0.001);

        // Ctrl+ shortcut steps up from 0.80 -> 0.90.
        rt.key(KeyEvent {
            key: Key::Command('+'),
            mods: Mods {
                cmd: true,
                ..Mods::default()
            },
        });
        rt.frame(1.0 / 60.0);
        assert!((rt.zoom() - 0.90).abs() < 0.001);
    }

    #[test]
    fn deep_link_buttons_and_in_app_context_menu_work() {
        let mut rt = build_app().headless_runtime((1280.0, 840.0), Env::new(true, 1.0));
        rt.frame(1.0 / 60.0);
        rt.click("dl-tab");
        rt.frame(1.0 / 60.0);
        assert!(format!("{}", rt.accessibility_json()).contains("dns"));

        rt.click("toggle-context-menu");
        rt.frame(1.0 / 60.0);
        assert!(rt.find("in-app-context-menu").is_some());

        rt.click("ctx-ssh");
        rt.frame(1.0 / 60.0);
        assert!(rt.find("in-app-context-menu").is_none());
    }
}
