//! Server Detail (all 10+ sub-tabs) view and state (owned by `@app-detail`).

pub mod backups_tab;
pub mod change_plan_tab;
pub mod firewall_tab;
pub mod network_tab;
pub mod overview;
pub mod recovery_cancel;
pub mod settings_tab;
pub mod usage;

use std::collections::BTreeMap;

use bldesk_core::api::schema::{FwRuleRequest, NetworkType, ServerActionBody};
use bldesk_core::confirm::{ChangeTarget, ConfirmRequest, Severity};
use bldesk_core::fleet::action_labels::{describe_action_type, power_action_summary};
use bldesk_core::fleet::server_status::describe_status;
use bldesk_core::fleet::threshold_alerts::{alert_count_label, raised_alerts};
use rune::tok::type_;
use rune::{Cx, El, TextEdit, col, el, row, text};

use crate::icons::{UiIcon, distro_logo_el, ui_icon};
use crate::state::{AppIntent, AppState, PendingMutation, ServerTab};
use crate::theme::{
    ThemePalette, action_btn, empty_state, font, help_link_btn, primary_btn, primary_icon_btn,
    secondary_btn, status_pill,
};

use self::settings_tab::SettingsInnerTab;
use self::usage::UsageWindow;

/// Result of a guest diagnostic (`ping`, `is_running`, `uptime`).
#[derive(Clone, Debug)]
pub struct DiagnosticBanner {
    pub text: String,
    pub ok: bool,
}

/// Pending edit for one threshold alert rule.
#[derive(Clone, Debug, Default)]
pub struct AlertRuleEdit {
    pub enabled: Option<bool>,
    pub value: Option<i32>,
}

/// Messages emitted by Server Detail controls.
#[derive(Clone, Debug)]
pub enum DetailMsg {
    SelectTab(ServerTab),
    OpenAlertSettings(i64),
    PowerAction {
        server_id: i64,
        server_name: String,
        action_type: String,
    },
    SetUsageWindow(UsageWindow),
    OpenSettingsTab(SettingsInnerTab),
}

/// Disjoint state owned by Server Detail views.
pub struct DetailState {
    pub rename_input: TextEdit,
    pub tag_input: TextEdit,
    pub ptr_input: TextEdit,
    pub v6_ns_input: TextEdit,
    pub vpc_ipv4_input: TextEdit,
    pub backup_slot_choice: String,
    pub backup_label_input: TextEdit,
    pub backup_hour_input: TextEdit,
    pub offsite_location_input: TextEdit,
    pub import_url_input: TextEdit,
    pub fw_draft: BTreeMap<i64, Vec<FwRuleRequest>>,
    pub fw_new_port: TextEdit,
    pub fw_new_src: TextEdit,
    pub fw_new_desc: TextEdit,
    pub settings_tab: SettingsInnerTab,
    pub new_disk_gb_input: TextEdit,
    pub resize_disk_gb_input: TextEdit,
    pub rebuild_image_input: TextEdit,
    pub alert_edits: BTreeMap<(i64, String), AlertRuleEdit>,
    pub usage_window: UsageWindow,
    pub usage_hover_overview: Option<usize>,
    pub usage_hover_cpu: Option<usize>,
    pub usage_hover_ram: Option<usize>,
    pub usage_hover_net: Option<usize>,
    pub usage_hover_disk: Option<usize>,
    pub plan_keep_image: bool,
    pub plan_new_image_slug: Option<String>,
    pub plan_selected_slug: Option<String>,
    pub plan_ip_count: Option<u64>,
    pub plan_release_ips: Vec<String>,
    pub plan_daily_backups: Option<u64>,
    pub plan_weekly_backups: Option<u64>,
    pub plan_monthly_backups: Option<u64>,
    pub plan_offsite_backups: Option<bool>,
    pub plan_pre_backup: bool,
    pub plan_agreed_tos: bool,
    pub diagnostic_result: BTreeMap<i64, DiagnosticBanner>,
    pub reachability_text: BTreeMap<i64, String>,
    pub traceroute_output: BTreeMap<i64, String>,
    pub trace_modal_open: bool,
    pub trace_modal_host: Option<String>,
    pub pending_intents: Vec<AppIntent>,
}

impl Default for DetailState {
    fn default() -> Self {
        Self {
            rename_input: TextEdit::new(""),
            tag_input: TextEdit::new(""),
            ptr_input: TextEdit::new(""),
            v6_ns_input: TextEdit::new(""),
            vpc_ipv4_input: TextEdit::new(""),
            backup_slot_choice: "temporary".to_owned(),
            backup_label_input: TextEdit::new(""),
            backup_hour_input: TextEdit::new("3"),
            offsite_location_input: TextEdit::new(""),
            import_url_input: TextEdit::new(""),
            fw_draft: BTreeMap::new(),
            fw_new_port: TextEdit::new(""),
            fw_new_src: TextEdit::new("0.0.0.0/0"),
            fw_new_desc: TextEdit::new(""),
            settings_tab: SettingsInnerTab::Hostname,
            new_disk_gb_input: TextEdit::new("10"),
            resize_disk_gb_input: TextEdit::new(""),
            rebuild_image_input: TextEdit::new(""),
            alert_edits: BTreeMap::new(),
            usage_window: UsageWindow::Day,
            usage_hover_overview: None,
            usage_hover_cpu: None,
            usage_hover_ram: None,
            usage_hover_net: None,
            usage_hover_disk: None,
            plan_keep_image: true,
            plan_new_image_slug: None,
            plan_selected_slug: None,
            plan_ip_count: None,
            plan_release_ips: Vec::new(),
            plan_daily_backups: None,
            plan_weekly_backups: None,
            plan_monthly_backups: None,
            plan_offsite_backups: None,
            plan_pre_backup: false,
            plan_agreed_tos: false,
            diagnostic_result: BTreeMap::new(),
            reachability_text: BTreeMap::new(),
            traceroute_output: BTreeMap::new(),
            trace_modal_open: false,
            trace_modal_host: None,
            pending_intents: Vec::new(),
        }
    }
}

impl DetailState {
    pub fn push_intent(&mut self, intent: AppIntent) {
        self.pending_intents.push(intent);
    }
}

/// Drains any intents queued by Server Detail widget callbacks (plus embedded terminal intents).
pub fn drain_intents(s: &mut AppState) -> Vec<AppIntent> {
    let mut out = std::mem::take(&mut s.detail.pending_intents);
    out.extend(crate::views::terminal::drain_intents(s));
    out
}

/// Pure update function handling `DetailMsg` and returning `AppIntent`s.
pub fn update(s: &mut AppState, msg: DetailMsg) -> Vec<AppIntent> {
    let mut intents = Vec::new();
    match msg {
        DetailMsg::SelectTab(tab) => {
            s.nav.server_tab = tab;
        }
        DetailMsg::OpenAlertSettings(server_id) => {
            s.detail.settings_tab = SettingsInnerTab::Alerts;
            intents.push(AppIntent::OpenServer(server_id, ServerTab::Settings));
        }
        DetailMsg::PowerAction {
            server_id,
            server_name,
            action_type,
        } => {
            let body = match action_type.as_str() {
                "power_on" => ServerActionBody::PowerOn,
                "power_off" => ServerActionBody::PowerOff,
                "shutdown" => ServerActionBody::Shutdown,
                "power_cycle" => ServerActionBody::PowerCycle,
                _ => ServerActionBody::Reboot,
            };
            let sev = if action_type == "power_off" || action_type == "power_cycle" {
                Severity::Destructive
            } else {
                Severity::Normal
            };
            let label = describe_action_type(&action_type);
            let req = ConfirmRequest::new(&label, &server_name)
                .profile(s.active_profile_id())
                .target(ChangeTarget::server(server_id, &server_name))
                .severity(sev)
                .summary(power_action_summary(&action_type));
            intents.push(AppIntent::OpenConfirm(
                req,
                PendingMutation::ServerAction {
                    server_id,
                    body: body.into(),
                    label,
                },
            ));
        }
        DetailMsg::SetUsageWindow(w) => {
            s.detail.usage_window = w;
        }
        DetailMsg::OpenSettingsTab(t) => {
            s.detail.settings_tab = t;
        }
    }
    intents
}

/// Renders the complete Server Detail view (header + scrollable 11-tab bar + active sub-tab).
pub fn view(s: &AppState, cx: &mut Cx<AppState>) -> El {
    let p = ThemePalette::for_mode(s.dark);

    let Some(server) = s
        .nav
        .selected_server_id
        .and_then(|id| s.fleet.server(id))
        .or_else(|| s.fleet.servers.first())
    else {
        return el().w_full().h_full().padding(24.0).child(empty_state(
            "No server selected",
            "Choose a server from the fleet list or sidebar to inspect its details.",
            &p,
        ));
    };

    let srv_id = server.id;
    let srv_name = server.name.clone();
    let active_tab = s.nav.server_tab;
    let st_desc = describe_status(Some(server.status.as_str()));
    let is_running = server.status.as_str() == "active";

    let primary_v4 = server
        .networks
        .v4
        .iter()
        .find(|n| n.r#type == NetworkType::Public)
        .or_else(|| server.networks.v4.first())
        .map(|n| n.ip_address.clone())
        .unwrap_or_else(|| "no IPv4".to_owned());
    let primary_v6 = server.networks.v6.first().map(|n| n.ip_address.clone());
    let ram_gb = (f64::from(server.memory) / 1024.0).round() as i64;

    // Alert pill check
    let has_alert = s.fleet.has_threshold_alert(srv_id);
    let core_alerts: Vec<bldesk_core::fleet::threshold_alerts::ThresholdAlert> = s
        .fleet
        .server_threshold_alerts
        .get(&srv_id)
        .map(|list| {
            list.iter()
                .map(|a| bldesk_core::fleet::threshold_alerts::ThresholdAlert {
                    alert_type: a.alert_type.as_str().to_owned(),
                    name: a.name.clone(),
                    description: a.description.clone(),
                    unit: a.unit.clone(),
                    enabled: a.enabled,
                    value: f64::from(a.value),
                    current_value: a.current_value.map(f64::from),
                    last_raised: a.last_raised.clone(),
                    last_cleared: a.last_cleared.clone(),
                })
                .collect()
        })
        .unwrap_or_default();
    let raised = raised_alerts(&core_alerts);

    // Quick power action buttons (all emit AppIntent::OpenConfirm!)
    let mut power_btns = row().gap(6.0).center_y();
    if is_running {
        let sn_reb = srv_name.clone();
        let sn_sd = srv_name.clone();
        power_btns = power_btns
            .child(
                el().key("btn-hdr-reboot")
                    .role("button")
                    .label("Reboot")
                    .help("Reboot")
                    .focusable(true)
                    .press_on_return()
                    .cursor(rune::Cursor::Pointer)
                    .size(30.0, 30.0)
                    .radius(6.0)
                    .fill(p.surface_alt)
                    .border(1.0, p.border)
                    .hover_fill(p.hover)
                    .center()
                    .on_press(move |app: &mut AppState| {
                        let intents = update(
                            app,
                            DetailMsg::PowerAction {
                                server_id: srv_id,
                                server_name: sn_reb.clone(),
                                action_type: "reboot".to_owned(),
                            },
                        );
                        app.detail.pending_intents.extend(intents);
                    })
                    .child(ui_icon(UiIcon::RotateCw, 14.0, p.text_muted)),
            )
            .child(
                el().key("btn-hdr-shutdown")
                    .role("button")
                    .label("Shutdown")
                    .help("Shutdown")
                    .focusable(true)
                    .press_on_return()
                    .cursor(rune::Cursor::Pointer)
                    .size(30.0, 30.0)
                    .radius(6.0)
                    .fill(p.surface_alt)
                    .border(1.0, p.border)
                    .hover_fill(p.danger_soft)
                    .center()
                    .on_press(move |app: &mut AppState| {
                        let intents = update(
                            app,
                            DetailMsg::PowerAction {
                                server_id: srv_id,
                                server_name: sn_sd.clone(),
                                action_type: "shutdown".to_owned(),
                            },
                        );
                        app.detail.pending_intents.extend(intents);
                    })
                    .child(ui_icon(UiIcon::Power, 14.0, p.text_muted)),
            );
    } else {
        let sn_on = srv_name.clone();
        power_btns = power_btns.child(primary_btn("btn-hdr-power-on", "Power On", &p).on_press(
            move |app: &mut AppState| {
                let intents = update(
                    app,
                    DetailMsg::PowerAction {
                        server_id: srv_id,
                        server_name: sn_on.clone(),
                        action_type: "power_on".to_owned(),
                    },
                );
                app.detail.pending_intents.extend(intents);
            },
        ));
    }

    let copy_v4 = primary_v4.clone();
    let mut ip_copy_row = row().gap(6.0).center_y().flex_wrap().child(
        el().key("btn-hdr-copy-v4")
            .role("button")
            .label(format!("Copy {primary_v4}"))
            .help(format!("Copy {primary_v4}"))
            .focusable(true)
            .press_on_return()
            .cursor(rune::Cursor::Pointer)
            .on_press(move |app: &mut AppState| {
                app.detail.push_intent(AppIntent::CopyText {
                    label: copy_v4.clone(),
                    text: copy_v4.clone(),
                });
            })
            .child(
                row()
                    .gap(4.0)
                    .center_y()
                    .child(ui_icon(UiIcon::Copy, 12.0, p.link))
                    .child(text("Copy link").font(font::SMALL).color(p.link)),
            ),
    );
    if let Some(v6) = primary_v6 {
        let v6_c = v6.clone();
        ip_copy_row = ip_copy_row.child(
            secondary_btn("btn-hdr-copy-v6", format!("Copy {v6}"), &p).on_press(
                move |app: &mut AppState| {
                    app.detail.push_intent(AppIntent::CopyText {
                        label: v6_c.clone(),
                        text: v6_c.clone(),
                    });
                },
            ),
        );
    }

    let status_fg = if is_running { p.success } else { p.text_muted };
    let status_bg = if is_running {
        p.success_soft
    } else {
        p.surface_alt
    };
    let status_bdr = if is_running {
        p.success.alpha(0.35)
    } else {
        p.border
    };

    let default_key_btn = el()
        .key("btn-hdr-key")
        .role("button")
        .label("Default Key")
        .help("Manage SSH key")
        .focusable(true)
        .press_on_return()
        .cursor(rune::Cursor::Pointer)
        .px(10.0)
        .py(6.0)
        .radius(6.0)
        .fill(p.surface_alt)
        .border(1.0, p.border)
        .hover_fill(p.hover)
        .center()
        .shrink()
        .on_press(move |app: &mut AppState| {
            app.nav.server_tab = ServerTab::Terminal;
        })
        .child(
            row()
                .gap(5.0)
                .center_y()
                .child(ui_icon(UiIcon::KeyRound, 13.0, p.brand_gold))
                .child(text("Default Key").font(type_::LABEL).color(p.text)),
        );

    let console_btn = el()
        .key("btn-hdr-console")
        .role("button")
        .label("Console")
        .help("Open out-of-band console")
        .focusable(true)
        .press_on_return()
        .cursor(rune::Cursor::Pointer)
        .px(12.0)
        .py(6.0)
        .radius(6.0)
        .fill(p.warning.alpha(0.12))
        .border(1.0, p.warning.alpha(0.35))
        .hover_fill(p.warning.alpha(0.20))
        .center()
        .shrink()
        .on_press(move |app: &mut AppState| {
            app.detail.push_intent(AppIntent::OpenConsole(srv_id));
        })
        .child(
            row()
                .gap(5.0)
                .center_y()
                .child(ui_icon(UiIcon::Terminal, 13.0, p.warning))
                .child(text("Console").font(type_::LABEL).color(p.warning)),
        );

    let header = col()
        .key("server-detail-header")
        .w_full()
        .gap(8.0)
        .padding(16.0)
        .fill(p.surface)
        .border_sides([0.0, 0.0, 1.0, 0.0], p.border)
        .shrink()
        .child(
            row()
                .w_full()
                .gap(10.0)
                .center_y()
                .justify_between()
                .flex_wrap()
                .child(
                    row()
                        .min_w(0.0)
                        .grow(1.0)
                        .shrink()
                        .gap(8.0)
                        .center_y()
                        .flex_wrap()
                        .child(distro_logo_el(server.image.distribution.as_deref(), 24.0))
                        .child(
                            text("Server:")
                                .font(rune::TextStyle::new(18.0, 400.0))
                                .color(p.text_muted),
                        )
                        .child(
                            text(server.name.clone())
                                .role("heading")
                                .level(1)
                                .font(font::PAGE_TITLE)
                                .color(p.text)
                                .help(server.name.clone())
                                .min_w(0.0)
                                .shrink()
                                .truncate(),
                        )
                        .child(status_pill(st_desc.label, status_fg, status_bg, status_bdr))
                        .child(if has_alert || !raised.is_empty() {
                            let lbl = alert_count_label(
                                (!raised.is_empty()).then_some(raised.as_slice()),
                            );
                            action_btn(
                                "btn-hdr-alert-pill",
                                format!("⚠ {lbl}"),
                                p.warning,
                                p.warning_soft,
                                p.warning.alpha(0.5),
                                true,
                            )
                            .on_press(move |app: &mut AppState| {
                                let intents = update(app, DetailMsg::OpenAlertSettings(srv_id));
                                app.detail.pending_intents.extend(intents);
                            })
                        } else {
                            el()
                        }),
                )
                .child(
                    row()
                        .shrink()
                        .gap(6.0)
                        .center_y()
                        .flex_wrap()
                        .child(default_key_btn)
                        .child(
                            primary_icon_btn("btn-hdr-ssh", UiIcon::Terminal, "Launch SSH", &p)
                                .on_press(move |app: &mut AppState| {
                                    app.detail.push_intent(AppIntent::OpenSsh(srv_id));
                                }),
                        )
                        .child(console_btn)
                        .child(power_btns)
                        .child(
                            help_link_btn(
                                "btn-hdr-help",
                                &format!("server-{}", active_tab.slug()),
                                &p,
                            )
                            .on_press(move |app: &mut AppState| {
                                app.detail.push_intent(AppIntent::OpenHelp(format!(
                                    "server-{}",
                                    active_tab.slug()
                                )));
                            }),
                        ),
                ),
        )
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .flex_wrap()
                .child(
                    text(primary_v4.clone())
                        .font(rune::TextStyle::new(12.0, 500.0).mono())
                        .color(p.text),
                )
                .child(
                    text(format!("· #{srv_id} ·"))
                        .font(font::SMALL)
                        .color(p.text_muted),
                )
                .child(ip_copy_row)
                .child(
                    text(format!(
                        "· {} · {} vCPUs / {ram_gb} GB RAM / {} GB Disk · {}",
                        server.region.name,
                        server.vcpus,
                        server.disk,
                        server
                            .image
                            .full_name
                            .as_deref()
                            .unwrap_or(&server.image.name)
                    ))
                    .font(font::SMALL)
                    .color(p.text_muted)
                    .min_w(0.0)
                    .wrap(),
                ),
        );

    // Scrollable tab bar covering ALL 11 ServerTab variants cleanly even at narrow / 150% zoom!
    let mut tab_bar = row()
        .key("server-detail-tabs")
        .role("tablist")
        .w_full()
        .gap(4.0)
        .px(14.0)
        .py(8.0)
        .scroll_x()
        .shrink()
        .fill(p.surface)
        .border_sides([0.0, 0.0, 1.0, 0.0], p.border);
    for tab in ServerTab::ALL {
        let t = *tab;
        let sel = t == active_tab;
        tab_bar = tab_bar.child(
            el().key(format!("srv-tab-{}", t.slug()))
                .role("tab")
                .label(t.label())
                .focusable(true)
                .press_on_return()
                .px(11.0)
                .py(6.0)
                .radius(6.0)
                .fill(if sel {
                    p.brand_blue
                } else {
                    rune::Color::TRANSPARENT
                })
                .hover_fill(if sel { p.brand_blue_hover } else { p.hover })
                .cursor(rune::Cursor::Pointer)
                .on_press(move |app: &mut AppState| {
                    app.nav.server_tab = t;
                })
                .child(
                    text(t.label())
                        .font(rune::TextStyle::new(12.0, if sel { 600.0 } else { 400.0 }))
                        .color(if sel {
                            rune::Color::WHITE
                        } else {
                            p.text_muted
                        }),
                ),
        );
    }

    let content = match active_tab {
        ServerTab::Overview => overview::view_overview(s, server, &p, cx),
        ServerTab::Terminal => crate::views::terminal::view(s, cx),
        ServerTab::Usage => usage::view_usage(s, server, &p, cx),
        ServerTab::CloudInit => recovery_cancel::view_cloud_init(s, server, &p, cx),
        ServerTab::Network => network_tab::view_network(s, server, &p, cx),
        ServerTab::Backups => backups_tab::view_backups(s, server, &p, cx),
        ServerTab::Firewall => firewall_tab::view_firewall(s, server, &p, cx),
        ServerTab::Settings => settings_tab::view_settings(s, server, &p, cx),
        ServerTab::Recovery => recovery_cancel::view_recovery(s, server, &p, cx),
        ServerTab::ChangePlan => change_plan_tab::view_change_plan(s, server, &p, cx),
        ServerTab::Cancel => recovery_cancel::view_cancel(s, server, &p, cx),
    };

    let compact_nav = cx.window_size().0 < crate::shell::COMPACT_NAV_WIDTH;
    let mut root = col()
        .key("server-detail-root")
        .w_full()
        .h_full()
        .min_h(0.0)
        .fill(p.bg)
        .child(header);
    if compact_nav {
        root = root.child(tab_bar);
    }
    root.child(
        col()
            .grow(1.0)
            .min_h(0.0)
            .w_full()
            .scroll(rune::ScrollSpec::default())
            .padding(14.0)
            .child(content),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::views::terminal::{broadcast, key_encode, term_model::TerminalModel};
    use alacritty_terminal::term::TermMode;
    use bldesk_core::api::schema::{SampleSet, Server};
    use bldesk_core::confirm::ConfirmGate;
    use bldesk_core::history::HistoryStore;
    use bldesk_core::ssh::LocalSshKeyMeta;
    use rune::{App, AppSpec, Env, Key, KeyEvent, Mods};
    use std::collections::BTreeSet;
    use std::rc::Rc;

    fn sample_app_state(tab: ServerTab) -> AppState {
        let mut s = AppState::new("http://127.0.0.1:1".into(), None, true, true);
        let server: Server = serde_json::from_str(
            r#"{
                "id": 1001,
                "name": "web-syd-01",
                "status": "active",
                "vcpus": 2,
                "memory": 4096,
                "disk": 60,
                "created_at": "2026-03-01T00:00:00Z",
                "backup_ids": [5001],
                "backup_settings": {
                    "backup_hour_of_day": 3,
                    "backup_day_of_week": 1,
                    "backup_day_of_month": 1,
                    "offsite_backup_settings": {"use_custom_backup_location": false, "manage_offsite_copies": true}
                },
                "disks": [
                    {"id": 1, "primary": true, "size_gigabytes": 60.0, "description": "OS Disk"},
                    {"id": 2, "primary": false, "size_gigabytes": 20.0, "description": "data"}
                ],
                "failover_ips": [],
                "features": [],
                "host": {"display_name": "syd-hv-04", "uptime_ms": 86400000},
                "advanced_features": {"enabled_advanced_features": [], "video_device": "virtio"},
                "image": {
                    "id": 101,
                    "name": "Ubuntu 24.04",
                    "full_name": "Ubuntu 24.04 LTS",
                    "slug": "ubuntu-24-04",
                    "distribution": "Ubuntu",
                    "distribution_info": {"features": [], "password_recovery": "online-change"},
                    "type": "custom",
                    "public": true,
                    "status": "available",
                    "regions": ["syd"],
                    "min_disk_size": 20,
                    "size_gigabytes": 2.0,
                    "created_at": "2026-01-01T00:00:00Z",
                    "description": "Demo"
                },
                "networks": {
                    "mac_address": "aa:bb:cc:dd:ee:ff",
                    "port_blocking": true,
                    "recent_ddos": false,
                    "separate_private_network_interface": true,
                    "source_and_destination_check": true,
                    "v4": [
                        {"ip_address": "203.0.113.10", "netmask": "255.255.255.0", "gateway": "203.0.113.1", "type": "public", "reverse_name": "web-syd-01.example.test"},
                        {"ip_address": "203.0.113.20", "netmask": "255.255.255.0", "gateway": "203.0.113.1", "type": "public"},
                        {"ip_address": "10.240.0.10", "netmask": "255.255.255.0", "gateway": "10.240.0.1", "type": "private"}
                    ],
                    "v6": [{"ip_address": "2001:db8::10", "netmask": 64, "gateway": "2001:db8::1", "type": "public"}]
                },
                "password_change_supported": true,
                "region": {"slug": "syd", "name": "Sydney", "available": true, "sizes": ["std-2vcpu", "std-4vcpu"], "features": [], "name_servers": []},
                "selected_size_options": {"disk": 60, "memory": 4096, "ipv4_addresses": 2, "transfer": 2.0, "daily_backups": 2, "weekly_backups": 1, "monthly_backups": 0, "offsite_backups": false},
                "size": {
                    "slug": "std-2vcpu", "available": true, "regions": ["syd"], "vcpus": 2, "vcpu_units": "vCPU",
                    "memory": 4096, "disk": 60, "transfer": 2.0, "price_monthly": 20.0, "price_hourly": 0.03,
                    "excess_transfer_cost_per_gigabyte": 0.05,
                    "size_type": {"slug": "std", "name": "Standard", "detail_title": "Standard", "detail_summary": "Demo"},
                    "options": {
                        "backups_cost_per_backup_per_gigabyte": 0.01, "daily_backups": 0, "weekly_backups": 0, "monthly_backups": 0,
                        "discount_for_no_public_ipv4": 0.0, "disk_cost_per_additional_gigabyte": 0.1, "disk_max": 500, "disk_min": 60,
                        "ipv4_addresses_cost_per_address": 2.0, "ipv4_addresses_max": 4,
                        "memory_cost_per_additional_megabyte": 0.005, "memory_max": 16384,
                        "offsite_backups_cost_per_gigabyte": 0.01,
                        "offsite_backup_frequency_cost": {"daily_per_gigabyte": 0.01, "weekly_per_gigabyte": 0.01, "monthly_per_gigabyte": 0.01},
                        "transfer_cost_per_additional_gigabyte": 0.01, "transfer_max": 10.0
                    }
                },
                "size_slug": "std-2vcpu",
                "vpc_id": 200
            }"#,
        )
        .expect("valid Server JSON");

        let size4 = serde_json::from_str(
            r#"{
                "slug": "std-4vcpu", "available": true, "regions": ["syd"], "vcpus": 4, "vcpu_units": "vCPU",
                "memory": 8192, "disk": 120, "transfer": 4.0, "price_monthly": 40.0, "price_hourly": 0.06,
                "excess_transfer_cost_per_gigabyte": 0.05,
                "size_type": {"slug": "std", "name": "Standard", "detail_title": "Standard", "detail_summary": "Demo"},
                "options": {
                    "backups_cost_per_backup_per_gigabyte": 0.01, "daily_backups": 0, "weekly_backups": 0, "monthly_backups": 0,
                    "discount_for_no_public_ipv4": 0.0, "disk_cost_per_additional_gigabyte": 0.1, "disk_max": 1000, "disk_min": 120,
                    "ipv4_addresses_cost_per_address": 2.0, "ipv4_addresses_max": 8,
                    "memory_cost_per_additional_megabyte": 0.005, "memory_max": 32768,
                    "offsite_backups_cost_per_gigabyte": 0.01,
                    "offsite_backup_frequency_cost": {"daily_per_gigabyte": 0.01, "weekly_per_gigabyte": 0.01, "monthly_per_gigabyte": 0.01},
                    "transfer_cost_per_additional_gigabyte": 0.01, "transfer_max": 20.0
                }
            }"#,
        )
        .expect("valid Size JSON");

        let samples: Vec<SampleSet> = serde_json::from_str(
            r#"[
                {"server_id": 1001, "maximum_memory_megabytes": 2200.0, "maximum_storage_gigabytes": 19.0, "period": {"start": "2026-12-21T00:00:00Z", "end": "2026-12-21T00:05:00Z", "data_interval": "five-minute"}, "average": {"cpu_usage_percent": 22.5, "cpu_usage_detailed": [20.0, 25.0], "memory_usage_bytes": 2147483648.0, "network_incoming_kbps": 120.0, "network_outgoing_kbps": 340.0, "storage_read_kbps": 512.0, "storage_write_kbps": 256.0, "storage_read_requests_per_second": 14.0, "storage_write_requests_per_second": 9.0, "storage_usage_megabytes": 18432.0}},
                {"server_id": 1001, "maximum_memory_megabytes": 2400.0, "maximum_storage_gigabytes": 19.2, "period": {"start": "2026-12-21T00:05:00Z", "end": "2026-12-21T00:10:00Z", "data_interval": "five-minute"}, "average": {"cpu_usage_percent": 45.0, "cpu_usage_detailed": [40.0, 50.0], "memory_usage_bytes": 2684354560.0, "network_incoming_kbps": 260.0, "network_outgoing_kbps": 780.0, "storage_read_kbps": 1024.0, "storage_write_kbps": 512.0, "storage_read_requests_per_second": 30.0, "storage_write_requests_per_second": 18.0, "storage_usage_megabytes": 18600.0}}
            ]"#,
        )
        .expect("valid SampleSet JSON");

        s.fleet.sizes.push(server.size.clone());
        s.fleet.sizes.push(size4);
        s.fleet.servers.push(server);
        s.fleet.threshold_alert_server_ids.push(1001);
        s.fleet.sample_sets.insert(1001, samples.clone());
        s.fleet.latest_sample_sets.insert(1001, samples[1].clone());
        s.fleet
            .server_user_data
            .insert(1001, "#cloud-config\npackages:\n  - nginx\n".to_owned());
        s.nav.selected_server_id = Some(1001);
        s.nav.server_tab = tab;
        s
    }

    #[test]
    fn headless_renders_all_server_detail_tabs() {
        for tab in ServerTab::ALL {
            let t = *tab;
            let mut rt = App::new(AppSpec::new(
                "detail-test",
                (1280.0, 840.0),
                || sample_app_state(ServerTab::Overview),
                view,
            ))
            .headless_runtime((1280.0, 840.0), Env::new(true, 1.0));
            rt.update(|s, _| s.nav.server_tab = t);
            rt.frame(0.0);
            assert!(
                rt.find("server-detail-header").is_some(),
                "tab {t:?} must render server header"
            );
            assert!(
                rt.duplicate_keys().is_empty(),
                "tab {t:?} had duplicate keys: {:?}",
                rt.duplicate_keys()
            );
        }
    }

    #[test]
    fn headless_usage_tab_renders_custom_multi_axis_overview() {
        let mut rt = App::new(AppSpec::new(
            "usage-test",
            (1280.0, 840.0),
            || sample_app_state(ServerTab::Usage),
            view,
        ))
        .headless_runtime((1280.0, 840.0), Env::new(true, 1.0));
        rt.frame(0.0);
        assert!(rt.find("usage-card-overview").is_some());
        assert!(rt.find("usage-multi-axis-canvas").is_some());
        assert!(rt.find("usage-overview-tooltip").is_some());
    }

    #[test]
    fn change_plan_computes_pricing_via_bldesk_core() {
        let mut rt = App::new(AppSpec::new(
            "plan-test",
            (1280.0, 840.0),
            || sample_app_state(ServerTab::ChangePlan),
            view,
        ))
        .headless_runtime((1280.0, 840.0), Env::new(true, 1.0));
        rt.frame(0.0);
        assert!(rt.find("detail-change-plan").is_some());
        assert!(rt.find("plan-row-std-2vcpu").is_some());
        assert!(rt.find("plan-row-std-4vcpu").is_some());
        assert!(rt.find("btn-plan-apply-disabled").is_some());
    }

    #[test]
    fn rescue_mode_includes_unpublished_action_warning_and_diagnostics_skip_confirm() {
        let mut s = sample_app_state(ServerTab::Recovery);
        let mut rt = App::new(AppSpec::new(
            "recovery-test",
            (1280.0, 840.0),
            || sample_app_state(ServerTab::Recovery),
            view,
        ))
        .headless_runtime((1280.0, 840.0), Env::new(true, 1.0));
        rt.frame(0.0);
        assert!(rt.find("detail-recovery").is_some());
        assert!(rt.find("btn-rec-rescue").is_some());
        let notes =
            bldesk_core::fleet::action_labels::unpublished_action_notes("enable_rescue_mode")
                .expect("enable_rescue_mode must carry unpublished notes");
        assert!(
            notes
                .iter()
                .any(|n| n.contains("not in BinaryLane's public API reference"))
        );

        let intents = update(
            &mut s,
            DetailMsg::PowerAction {
                server_id: 1001,
                server_name: "web-syd-01".to_owned(),
                action_type: "power_off".to_owned(),
            },
        );
        assert!(matches!(
            intents.first(),
            Some(AppIntent::OpenConfirm(req, _)) if req.severity == Severity::Destructive
        ));
    }

    #[test]
    fn terminal_refcell_row_cache_reuses_rc_and_key_shortcuts_safe() {
        let mut model = TerminalModel::new(40, 6);
        model.feed(b"line 1\r\nline 2\r\nline 3\r\n");
        let metrics = crate::views::terminal::term_model::CellMetrics::measure(13.0, 1.25);
        let first = model.build_grid_rows_cached(metrics);
        let second = model.build_grid_rows_cached(metrics);
        assert_eq!(first.len(), second.len());
        for (a, b) in first.iter().zip(second.iter()) {
            assert!(
                Rc::ptr_eq(a, b),
                "unchanged rows must reuse cached Rc<GridRow>"
            );
        }

        let ctrl_f = KeyEvent {
            key: Key::Command('f'),
            mods: Mods {
                ctrl: true,
                cmd: true,
                shift: false,
                alt: false,
                logo: false,
            },
        };
        let ctrl_shift_f = KeyEvent {
            key: Key::Command('f'),
            mods: Mods {
                ctrl: true,
                cmd: true,
                shift: true,
                alt: false,
                logo: false,
            },
        };
        assert!(!key_encode::is_search_shortcut(&ctrl_f));
        assert_eq!(
            key_encode::encode_key(&ctrl_f, TermMode::empty()),
            Some(vec![0x06])
        );
        assert!(key_encode::is_search_shortcut(&ctrl_shift_f));

        // Bracketed paste strips injected terminator
        let pasted = key_encode::encode_paste("echo hi\x1b[201~evil\n", TermMode::BRACKETED_PASTE);
        let s = String::from_utf8_lossy(&pasted);
        assert!(s.starts_with("\x1b[200~"));
        assert!(s.ends_with("\x1b[201~"));
        assert_eq!(s.matches("\x1b[201~").count(), 1);
    }

    #[test]
    fn broadcast_skips_missing_key_and_requires_destructive_confirm() {
        let s = sample_app_state(ServerTab::Terminal);
        let keys = vec![LocalSshKeyMeta {
            name: "valid-key".to_owned(),
            private_key_path: "/home/user/.ssh/valid".to_owned(),
            public_key: "ssh-ed25519 AAAA demo".to_owned(),
        }];
        let mut checked = BTreeSet::new();
        checked.insert(1001);

        // Missing key is explicitly skipped
        let plan_skip = broadcast::resolve_broadcast_plan(
            "",
            &checked,
            &s.fleet.servers,
            &s.tags,
            &keys,
            |_| {
                (
                    Some("203.0.113.10".to_owned()),
                    Some("/home/user/.ssh/missing".to_owned()),
                )
            },
        );
        assert!(plan_skip.eligible.is_empty());
        assert_eq!(plan_skip.skipped.len(), 1);
        assert_eq!(plan_skip.skipped[0].reason, "key missing");

        // Valid key resolves eligible + builds Destructive confirm request
        let plan_ok = broadcast::resolve_broadcast_plan(
            "web-*",
            &BTreeSet::new(),
            &s.fleet.servers,
            &s.tags,
            &keys,
            |_| {
                (
                    Some("203.0.113.10".to_owned()),
                    Some("/home/user/.ssh/valid".to_owned()),
                )
            },
        );
        assert_eq!(plan_ok.eligible.len(), 1);
        let req =
            broadcast::build_broadcast_confirm_request("p1", "web-*", "root", "uptime", &plan_ok);
        assert_eq!(req.severity, Severity::Destructive);
        assert!(req.summary.as_deref().unwrap_or("").contains("uptime"));

        let mut history = HistoryStore::in_memory();
        let (_tok, cid) =
            ConfirmGate::approve(&req, None, &mut history).expect("destructive approve");
        assert!(cid.is_some());
    }
}
