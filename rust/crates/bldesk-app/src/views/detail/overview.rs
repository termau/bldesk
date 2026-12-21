//! Server Detail: Overview sub-tab (`ServerDetails.tsx` overview).

use bldesk_core::api::schema::{DiagnosticAction, NetworkType, Server, ServerActionBody};
use bldesk_core::confirm::{ChangeTarget, ConfirmRequest, FieldChange};
use bldesk_core::fleet::server_status::describe_status;
use rune::tok::{Family, TextStyle, radius, type_};
use rune::{Cx, El, col, el, row, text, text_input};

fn mono_style() -> TextStyle {
    TextStyle::new(11.5, 400.0).family(Family::SystemMono)
}

use crate::state::{AppIntent, AppState, PendingMutation, ServerTab};
use crate::theme::{ThemePalette, badge, card, key_value_row, pill, primary_btn, secondary_btn};

/// Renders the Overview sub-tab for the given server.
pub fn view_overview(
    s: &AppState,
    server: &Server,
    p: &ThemePalette,
    _cx: &mut Cx<AppState>,
) -> El {
    let srv_id = server.id;
    let public_v4: Vec<String> = server
        .networks
        .v4
        .iter()
        .filter(|n| n.r#type == NetworkType::Public)
        .map(|n| n.ip_address.clone())
        .collect();
    let secondary_v4: Vec<String> = public_v4.iter().skip(1).cloned().collect();
    let private_v4: Vec<String> = server
        .networks
        .v4
        .iter()
        .filter(|n| n.r#type == NetworkType::Private)
        .map(|n| n.ip_address.clone())
        .collect();
    let primary_v6 = server.networks.v6.first().map(|n| n.ip_address.clone());
    let primary_v4 = public_v4
        .first()
        .or_else(|| private_v4.first())
        .cloned()
        .unwrap_or_else(|| "none".to_owned());

    let latest = s
        .fleet
        .latest_sample_sets
        .get(&srv_id)
        .map(|ss| &ss.average);
    let ram_gb = (f64::from(server.memory) / 1024.0).round() as i64;
    let st_desc = describe_status(Some(server.status.as_str()));

    let cpu_str = latest
        .map(|a| format!("{:.1}%", a.cpu_usage_percent))
        .unwrap_or_else(|| "—".to_owned());
    let mem_str = latest
        .filter(|a| a.memory_usage_bytes > 0.0 && server.memory > 0)
        .map(|a| {
            let pct = (a.memory_usage_bytes / (f64::from(server.memory) * 1024.0 * 1024.0)) * 100.0;
            format!("{pct:.1}%")
        })
        .unwrap_or_else(|| "—".to_owned());
    let disk_str = latest
        .filter(|_| server.disk > 0)
        .map(|a| {
            let pct = (a.storage_usage_megabytes / (f64::from(server.disk) * 1024.0)) * 100.0;
            format!("{pct:.1}%")
        })
        .unwrap_or_else(|| "—".to_owned());

    let kpi_card = |title: &str, value: String, sub: String, color| {
        col()
            .grow(1.0)
            .min_w(140.0)
            .gap(4.0)
            .padding(12.0)
            .radius(radius::MD)
            .fill(p.surface)
            .border(1.0, p.border)
            .child(text(title).font(type_::LABEL).color(p.text_muted).wrap())
            .child(text(value).font(type_::TITLE).color(color).wrap())
            .child(text(sub).font(type_::LABEL).color(p.text_dim).wrap())
    };

    let kpis = row()
        .w_full()
        .gap(10.0)
        .flex_wrap()
        .child(kpi_card(
            "CPU Usage",
            cpu_str,
            format!("{} vCPU", server.vcpus),
            p.text,
        ))
        .child(kpi_card(
            "Memory",
            mem_str,
            format!("{ram_gb} GB allocated"),
            p.text,
        ))
        .child(kpi_card(
            "Disk Storage",
            disk_str,
            format!("{} GB NVMe High IOPS", server.disk),
            p.text,
        ))
        .child(kpi_card(
            "Network Status",
            if server.status.as_str() == "active" {
                "Online".to_owned()
            } else {
                st_desc.label.to_owned()
            },
            if !public_v4.is_empty() {
                "1 Gbps uplink".to_owned()
            } else {
                "no public address".to_owned()
            },
            if server.status.as_str() == "active" {
                p.success
            } else {
                p.text_muted
            },
        ));

    // Server Information card
    let info_card = card(p)
        .grow(1.0)
        .min_w(260.0)
        .child(
            text("Server Information")
                .font(type_::LABEL)
                .color(p.text_muted),
        )
        .child(key_value_row("Server ID", format!("#{}", server.id), p))
        .child(key_value_row("Hostname", &server.name, p))
        .child(key_value_row(
            "Data Centre",
            format!(
                "{} ({})",
                server.region.name,
                server.region.slug.to_ascii_uppercase()
            ),
            p,
        ))
        .child(key_value_row(
            "Operating System",
            server
                .image
                .full_name
                .as_deref()
                .unwrap_or(&server.image.name),
            p,
        ))
        .child(key_value_row("Created At", &server.created_at, p))
        .child(key_value_row(
            "Backups",
            format!("{} stored", server.backup_ids.len()),
            p,
        ))
        .child(key_value_row(
            "Host node",
            format!(
                "{} (uptime {})",
                server.host.display_name,
                format_uptime_ms(server.host.uptime_ms.unwrap_or(0))
            ),
            p,
        ));

    // Network & Addressing card
    let mut net_card = card(p).grow(1.0).min_w(260.0).child(
        text("Network & Addressing")
            .font(type_::LABEL)
            .color(p.text_muted),
    );
    if let Some(ip) = public_v4.first() {
        net_card = net_card.child(addr_copy_row("Public IPv4", ip, p));
    }
    for (i, ip) in secondary_v4.iter().enumerate() {
        net_card = net_card.child(addr_copy_row(
            if i == 0 {
                if secondary_v4.len() > 1 {
                    "Secondary IPv4s"
                } else {
                    "Secondary IPv4"
                }
            } else {
                ""
            },
            ip,
            p,
        ));
    }
    for (i, ip) in private_v4.iter().enumerate() {
        net_card = net_card.child(addr_copy_row(
            if i == 0 {
                if private_v4.len() > 1 {
                    "Private IPv4s"
                } else {
                    "Private IPv4"
                }
            } else {
                ""
            },
            ip,
            p,
        ));
    }
    if let Some(v6) = &primary_v6 {
        net_card = net_card.child(addr_copy_row("Public IPv6", v6, p));
    }
    let vpc_label = match server.vpc_id {
        Some(vid) => s
            .fleet
            .vpcs
            .iter()
            .find(|v| v.id == vid)
            .map(|v| format!("{} (#{vid})", v.name))
            .unwrap_or_else(|| format!("VPC #{vid}")),
        None => "Default Public Bridge".to_owned(),
    };
    net_card = net_card
        .child(key_value_row("VPC Network", vpc_label, p))
        .child(addr_copy_row(
            "SSH Connect",
            &format!("ssh root@{primary_v4}"),
            p,
        ));

    // Quick Diagnostics (NO confirm!) + TCP reachability probe + Traceroute modal trigger
    let probe_label = s
        .detail
        .reachability_text
        .get(&srv_id)
        .cloned()
        .unwrap_or_else(|| "Not checked yet".to_owned());
    let trace_host = primary_v4.clone();
    let probe_host = primary_v4.clone();

    let diag_card = card(p)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .justify_between()
                .child(
                    text("Quick Diagnostics & Reachability")
                        .font(type_::LABEL)
                        .color(p.text_muted),
                )
                .child(pill("Read-only — no confirmation", p)),
        )
        .child(
            row()
                .w_full()
                .gap(8.0)
                .flex_wrap()
                .child(secondary_btn("btn-diag-ping", "Ping", p).on_press(
                    move |app: &mut AppState| {
                        app.detail.push_intent(AppIntent::SubmitDiagnostic(
                            srv_id,
                            DiagnosticAction::Ping,
                        ));
                    },
                ))
                .child(secondary_btn("btn-diag-running", "Is Running", p).on_press(
                    move |app: &mut AppState| {
                        app.detail.push_intent(AppIntent::SubmitDiagnostic(
                            srv_id,
                            DiagnosticAction::IsRunning,
                        ));
                    },
                ))
                .child(secondary_btn("btn-diag-uptime", "Uptime", p).on_press(
                    move |app: &mut AppState| {
                        app.detail.push_intent(AppIntent::SubmitDiagnostic(
                            srv_id,
                            DiagnosticAction::Uptime,
                        ));
                    },
                ))
                .child(el().grow(1.0))
                .child(badge(probe_label, p.info, p.info_soft))
                .child(secondary_btn("btn-probe-tcp", "Check TCP 22", p).on_press(
                    move |app: &mut AppState| {
                        app.detail.push_intent(AppIntent::ProbeReachability {
                            server_id: srv_id,
                            host: probe_host.clone(),
                            port: 22,
                        });
                    },
                ))
                .child(secondary_btn("btn-traceroute", "Trace route", p).on_press(
                    move |app: &mut AppState| {
                        app.detail.trace_modal_open = true;
                        app.detail.trace_modal_host = Some(trace_host.clone());
                        app.detail.push_intent(AppIntent::RunTraceroute {
                            server_id: srv_id,
                            host: trace_host.clone(),
                        });
                    },
                )),
        )
        .child(
            if let Some(diag) = s.detail.diagnostic_result.get(&srv_id) {
                el().w_full()
                    .padding(8.0)
                    .radius(radius::SM)
                    .fill(if diag.ok { p.info_soft } else { p.danger_soft })
                    .child(
                        text(&diag.text)
                            .font(mono_style())
                            .color(if diag.ok { p.text } else { p.danger })
                            .wrap(),
                    )
            } else {
                el()
            },
        );

    // Quick rename & partner actions
    let current_name = server.name.clone();
    let partner_candidates: Vec<(i64, String)> = s
        .fleet
        .servers
        .iter()
        .filter(|x| x.id != srv_id && x.region.slug == server.region.slug)
        .map(|x| (x.id, x.name.clone()))
        .collect();
    let partner_btn_label = match server.partner_id {
        Some(pid) => format!("HA Partner: #{pid} (Manage)"),
        None => "Configure HA Partner".to_owned(),
    };

    let quick_actions_card = card(p)
        .child(text("Quick Server Actions").font(type_::LABEL).color(p.text_muted))
        .child(
            row()
                .w_full()
                .gap(8.0)
                .flex_wrap()
                .center_y()
                .child(
                    text_input(&s.detail.rename_input, mono_style())
                        .key("overview-rename-input")
                        .label("New display name")
                        .placeholder(&server.name, p.text_dim)
                        .single_line()
                        .w(220.0)
                        .h(30.0)
                        .px(8.0)
                        .radius(radius::SM)
                        .fill(p.surface_alt)
                        .border(1.0, p.border)
                        .color(p.text)
                        .on_edit(|app: &mut AppState| &mut app.detail.rename_input),
                )
                .child(
                    primary_btn("btn-overview-rename", "Rename Server", p).on_press(
                        move |app: &mut AppState| {
                            let next = app.detail.rename_input.text.trim().to_owned();
                            if next.is_empty() || next == current_name {
                                return;
                            }
                            let req = ConfirmRequest::new("Rename Server", &current_name)
                                .profile(app.active_profile_id())
                                .target(ChangeTarget::server(srv_id, &current_name))
                                .summary("Changes the display name in mPanel and the API. The OS hostname inside the server is not touched.")
                                .changes(vec![FieldChange {
                                    label: "Name".to_owned(),
                                    from: Some(current_name.clone()),
                                    to: Some(next.clone()),
                                }]);
                            app.detail.push_intent(AppIntent::OpenConfirm(
                                req,
                                PendingMutation::ServerAction {
                                    server_id: srv_id,
                                    body: ServerActionBody::Rename { name: next }.into(),
                                    label: "Rename Server".to_owned(),
                                },
                            ));
                        },
                    ),
                )
                .child(el().grow(1.0))
                .child(
                    secondary_btn("btn-overview-partner", partner_btn_label, p).on_press(
                        move |app: &mut AppState| {
                            app.detail.settings_tab = super::settings_tab::SettingsInnerTab::Partner;
                            app.detail
                                .push_intent(AppIntent::OpenServer(srv_id, ServerTab::Settings));
                        },
                    ),
                )
                .child(pill(
                    format!("{} same-region partner candidates", partner_candidates.len()),
                    p,
                )),
        );

    let mut out = col()
        .key("detail-overview")
        .w_full()
        .gap(12.0)
        .child(kpis)
        .child(
            row()
                .w_full()
                .gap(12.0)
                .flex_wrap()
                .child(info_card)
                .child(net_card),
        )
        .child(diag_card)
        .child(quick_actions_card);

    // Optional Traceroute overlay dialog preview inside detail view when triggered.
    if s.detail.trace_modal_open {
        let hops_text = s
            .detail
            .traceroute_output
            .get(&srv_id)
            .cloned()
            .unwrap_or_else(|| "Tracing route…".to_owned());
        out = out.child(
            card(p)
                .key("traceroute-modal")
                .border(1.0, p.accent)
                .child(
                    row()
                        .w_full()
                        .justify_between()
                        .center_y()
                        .child(
                            text(format!(
                                "Route from this machine ({})",
                                s.detail.trace_modal_host.as_deref().unwrap_or(&primary_v4)
                            ))
                            .font(type_::LABEL)
                            .color(p.text),
                        )
                        .child(
                            secondary_btn("btn-close-trace", "Close", p).on_press(
                                |app: &mut AppState| {
                                    app.detail.trace_modal_open = false;
                                },
                            ),
                        ),
                )
                .child(text(hops_text).font(mono_style()).color(p.text).wrap())
                .child(
                    text("A * is a hop that did not answer, which is normal. Paste this into a support ticket to show where the path stops.")
                        .font(type_::LABEL)
                        .color(p.text_muted)
                        .wrap(),
                ),
        );
    }

    out
}

fn addr_copy_row(label: &str, value: &str, p: &ThemePalette) -> El {
    let val_owned = value.to_owned();
    let lbl_owned = label.to_owned();
    let key_suffix: String = value
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .take(18)
        .collect();
    row()
        .w_full()
        .min_w(0.0)
        .gap(10.0)
        .py(3.0)
        .center_y()
        .justify_between()
        .flex_wrap()
        .child(
            text(lbl_owned)
                .font(type_::LABEL)
                .color(p.text_muted)
                .shrink(),
        )
        .child(
            row()
                .min_w(0.0)
                .gap(8.0)
                .center_y()
                .child(text(value).font(mono_style()).color(p.text).truncate())
                .child(
                    secondary_btn(format!("copy-addr-{key_suffix}"), "Copy", p).on_press(
                        move |app: &mut AppState| {
                            app.detail.push_intent(AppIntent::CopyText {
                                label: val_owned.clone(),
                                text: val_owned.clone(),
                            });
                        },
                    ),
                ),
        )
}

pub fn format_uptime_ms(ms: i64) -> String {
    if ms <= 0 {
        return "—".to_owned();
    }
    let total_minutes = ms / 60_000;
    let days = total_minutes / 1440;
    let hours = (total_minutes % 1440) / 60;
    let minutes = total_minutes % 60;
    let mut parts = Vec::new();
    if days > 0 {
        parts.push(format!("{days} day{}", if days == 1 { "" } else { "s" }));
    }
    if hours > 0 {
        parts.push(format!("{hours} hour{}", if hours == 1 { "" } else { "s" }));
    }
    if parts.is_empty() {
        parts.push(format!(
            "{minutes} minute{}",
            if minutes == 1 { "" } else { "s" }
        ));
    }
    parts.join(", ")
}
