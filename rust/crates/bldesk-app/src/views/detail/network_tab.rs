//! Server Detail: Network sub-tab (`ServerNetwork.tsx`).
//!
//! All mutating actions emit `AppIntent::OpenConfirm(...)` with before/after change tables!

use bldesk_core::api::schema::{NetworkType, Server, ServerActionBody};
use bldesk_core::confirm::{ChangeTarget, ConfirmRequest, FieldChange};
use bldesk_core::fleet::action_labels::RESTART_NOTE;
use rune::tok::{Family, TextStyle, radius, type_};
use rune::{Cx, El, col, el, row, text, text_input};

fn mono_style() -> TextStyle {
    TextStyle::new(11.5, 400.0).family(Family::SystemMono)
}

use crate::state::{AppIntent, AppState, PendingMutation};
use crate::theme::{
    ThemePalette, badge, card, danger_btn, key_value_row, primary_btn, secondary_btn,
};

pub fn view_network(s: &AppState, server: &Server, p: &ThemePalette, _cx: &mut Cx<AppState>) -> El {
    let srv_id = server.id;
    let srv_name = server.name.clone();
    let nets = &server.networks;
    let ipv6_on = !nets.v6.is_empty();
    let rev_ns = nets.ipv6_reverse_nameservers.clone().unwrap_or_default();

    // 1. Edge DDoS status card
    let ddos_card = card(p).child(
        row()
            .w_full()
            .justify_between()
            .center_y()
            .flex_wrap()
            .gap(10.0)
            .child(
                col()
                    .gap(2.0)
                    .child(
                        row()
                            .gap(8.0)
                            .center_y()
                            .child(text("Edge DDoS Protection").font(type_::LABEL).color(p.text))
                            .child(if nets.recent_ddos {
                                badge("Active Attack Mitigation", p.warning, p.warning_soft)
                            } else {
                                badge("Active & Protected", p.success, p.success_soft)
                            }),
                    )
                    .child(
                        text(if nets.recent_ddos {
                            "BinaryLane hardware edge filters recently intercepted and scrubbed volumetric attack traffic targeting this server."
                        } else {
                            "Continuous hardware edge packet inspection and volumetric traffic scrubbing enabled."
                        })
                        .font(type_::LABEL)
                        .color(p.text_muted)
                        .wrap(),
                    ),
            )
            .child(key_value_row("Primary MAC", &nets.mac_address, p)),
    );

    // 2. Network Interfaces & PTR reverse DNS editor
    let mut iface_card = card(p).child(text("Network Interfaces").font(type_::LABEL).color(p.text));
    for n in &nets.v4 {
        let is_priv = n.r#type == NetworkType::Private;
        let ip = n.ip_address.clone();
        let cur_ptr = n.reverse_name.clone();
        iface_card = iface_card.child(
            row()
                .w_full()
                .gap(8.0)
                .py(4.0)
                .center_y()
                .flex_wrap()
                .child(badge(
                    if is_priv { "private v4" } else { "public v4" },
                    if is_priv { p.info } else { p.accent },
                    if is_priv { p.info_soft } else { p.accent_soft },
                ))
                .child(text(&ip).font(mono_style()).color(p.text))
                .child(
                    text(format!("gw {}", n.gateway.as_deref().unwrap_or("—")))
                        .font(mono_style())
                        .color(p.text_muted),
                )
                .child(el().grow(1.0))
                .child(
                    text(format!("PTR: {}", cur_ptr.as_deref().unwrap_or("none")))
                        .font(mono_style())
                        .color(p.text_muted),
                ),
        );
    }
    for n in &nets.v6 {
        iface_card = iface_card.child(
            row()
                .w_full()
                .gap(8.0)
                .py(4.0)
                .center_y()
                .child(badge("public v6", p.accent, p.accent_soft))
                .child(text(&n.ip_address).font(mono_style()).color(p.text))
                .child(
                    text(format!("gw {}", n.gateway.as_deref().unwrap_or("—")))
                        .font(mono_style())
                        .color(p.text_muted),
                ),
        );
    }

    // IPv4 PTR reverse DNS editor for primary public IPv4
    if let Some(pub_v4) = nets.v4.iter().find(|n| n.r#type == NetworkType::Public) {
        let ip = pub_v4.ip_address.clone();
        let old_ptr = pub_v4.reverse_name.clone();
        let ip_clear = ip.clone();
        let old_ptr_clear = old_ptr.clone();
        let srv_name_ptr = srv_name.clone();
        let srv_name_clear = srv_name.clone();
        iface_card = iface_card.child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .flex_wrap()
                .child(
                    text(format!("Reverse DNS ({ip})"))
                        .font(type_::LABEL)
                        .color(p.text_muted),
                )
                .child(
                    text_input(&s.detail.ptr_input, mono_style())
                        .key("net-ptr-input")
                        .label("IPv4 PTR reverse DNS")
                        .placeholder("host.example.com", p.text_dim)
                        .single_line()
                        .w(220.0)
                        .h(28.0)
                        .px(8.0)
                        .radius(radius::SM)
                        .fill(p.surface_alt)
                        .border(1.0, p.border)
                        .color(p.text)
                        .on_edit(|app: &mut AppState| &mut app.detail.ptr_input),
                )
                .child(primary_btn("btn-net-ptr-save", "Set PTR", p).on_press(
                    move |app: &mut AppState| {
                        let next = app.detail.ptr_input.text.trim().to_owned();
                        if next.is_empty() {
                            return;
                        }
                        let req =
                            ConfirmRequest::new(format!("Set reverse DNS for {ip}"), &srv_name_ptr)
                                .profile(app.active_profile_id())
                                .target(ChangeTarget::server(srv_id, &srv_name_ptr))
                                .summary(format!(
                                    "Set the reverse DNS (PTR) for {ip} to \"{next}\"?"
                                ))
                                .changes(vec![FieldChange {
                                    label: format!("PTR ({ip})"),
                                    from: old_ptr.clone(),
                                    to: Some(next.clone()),
                                }]);
                        app.detail.push_intent(AppIntent::OpenConfirm(
                            req,
                            PendingMutation::ServerAction {
                                server_id: srv_id,
                                body: ServerActionBody::ChangeReverseName {
                                    ipv4_address: ip.clone(),
                                    reverse_name: Some(next),
                                }
                                .into(),
                                label: "Set reverse DNS".to_owned(),
                            },
                        ));
                    },
                ))
                .child(secondary_btn("btn-net-ptr-clear", "Clear PTR", p).on_press(
                    move |app: &mut AppState| {
                        let req = ConfirmRequest::new(
                            format!("Clear reverse DNS for {ip_clear}"),
                            &srv_name_clear,
                        )
                        .profile(app.active_profile_id())
                        .target(ChangeTarget::server(srv_id, &srv_name_clear))
                        .summary(format!("Clear the custom reverse DNS name for {ip_clear}?"))
                        .changes(vec![FieldChange {
                            label: format!("PTR ({ip_clear})"),
                            from: old_ptr_clear.clone(),
                            to: None,
                        }]);
                        app.detail.push_intent(AppIntent::OpenConfirm(
                            req,
                            PendingMutation::ServerAction {
                                server_id: srv_id,
                                body: ServerActionBody::ChangeReverseName {
                                    ipv4_address: ip_clear.clone(),
                                    reverse_name: None,
                                }
                                .into(),
                                label: "Clear reverse DNS".to_owned(),
                            },
                        ));
                    },
                )),
        );
    }

    // 3. IPv6 toggle & reverse nameservers
    let srv_name_v6 = srv_name.clone();
    let mut ipv6_card = card(p).child(
        row()
            .w_full()
            .justify_between()
            .center_y()
            .child(
                col()
                    .gap(2.0)
                    .child(text("IPv6").font(type_::LABEL).color(p.text))
                    .child(
                        text(if ipv6_on {
                            "A /64 is routed to this server."
                        } else {
                            "Enable to allocate a public IPv6 range."
                        })
                        .font(type_::LABEL)
                        .color(p.text_muted),
                    ),
            )
            .child(
                secondary_btn(
                    "btn-net-ipv6-toggle",
                    if ipv6_on { "Disable IPv6" } else { "Enable IPv6" },
                    p,
                )
                .on_press(move |app: &mut AppState| {
                    let next = !ipv6_on;
                    let req = ConfirmRequest::new(
                        if next { "Enable IPv6" } else { "Disable IPv6" },
                        &srv_name_v6,
                    )
                    .profile(app.active_profile_id())
                    .target(ChangeTarget::server(srv_id, &srv_name_v6))
                    .summary(if next {
                        format!("Enable IPv6 on {srv_name_v6}? The server will be assigned a public IPv6 range.")
                    } else {
                        format!("Disable IPv6 on {srv_name_v6}? All IPv6 addresses will be removed.")
                    })
                    .changes(vec![FieldChange {
                        label: "IPv6".to_owned(),
                        from: Some(if ipv6_on { "Enabled" } else { "Disabled" }.to_owned()),
                        to: Some(if next { "Enabled" } else { "Disabled" }.to_owned()),
                    }]);
                    app.detail.push_intent(AppIntent::OpenConfirm(
                        req,
                        PendingMutation::ServerAction {
                            server_id: srv_id,
                            body: ServerActionBody::ChangeIpv6 { enabled: next }.into(),
                            label: if next { "Enable IPv6" } else { "Disable IPv6" }.to_owned(),
                        },
                    ));
                }),
            ),
    );
    if ipv6_on {
        let mut ns_row = row().w_full().gap(6.0).flex_wrap();
        for ns in &rev_ns {
            let ns_rm = ns.clone();
            let list_now = rev_ns.clone();
            let sn = srv_name.clone();
            ns_row = ns_row.child(
                danger_btn(format!("btn-rm-v6ns-{ns}"), format!("{ns} ×"), p).on_press(
                    move |app: &mut AppState| {
                        let next: Vec<String> =
                            list_now.iter().filter(|x| *x != &ns_rm).cloned().collect();
                        let req =
                            ConfirmRequest::new(format!("Remove reverse nameserver {ns_rm}"), &sn)
                                .profile(app.active_profile_id())
                                .target(ChangeTarget::server(srv_id, &sn))
                                .summary(format!(
                                    "Remove {ns_rm} from this server's IPv6 reverse nameservers?"
                                ))
                                .changes(vec![FieldChange {
                                    label: "IPv6 reverse nameservers".to_owned(),
                                    from: Some(list_now.join(", ")),
                                    to: (!next.is_empty()).then(|| next.join(", ")),
                                }]);
                        app.detail.push_intent(AppIntent::OpenConfirm(
                            req,
                            PendingMutation::ServerAction {
                                server_id: srv_id,
                                body: ServerActionBody::ChangeIpv6ReverseNameservers {
                                    ipv6_reverse_nameservers: next,
                                }
                                .into(),
                                label: "Remove IPv6 reverse nameserver".to_owned(),
                            },
                        ));
                    },
                ),
            );
        }
        let list_add = rev_ns.clone();
        let sn_add = srv_name.clone();
        ipv6_card = ipv6_card.child(ns_row).child(
            row()
                .gap(8.0)
                .center_y()
                .child(
                    text_input(&s.detail.v6_ns_input, mono_style())
                        .key("net-v6ns-input")
                        .label("Add IPv6 reverse nameserver")
                        .placeholder("ns1.example.com", p.text_dim)
                        .single_line()
                        .w(200.0)
                        .h(28.0)
                        .px(8.0)
                        .radius(radius::SM)
                        .fill(p.surface_alt)
                        .border(1.0, p.border)
                        .color(p.text)
                        .on_edit(|app: &mut AppState| &mut app.detail.v6_ns_input),
                )
                .child(
                    secondary_btn("btn-net-v6ns-add", "Add nameserver", p).on_press(
                        move |app: &mut AppState| {
                            let ns = app.detail.v6_ns_input.text.trim().to_owned();
                            if ns.is_empty() || list_add.contains(&ns) {
                                return;
                            }
                            let mut next = list_add.clone();
                            next.push(ns.clone());
                            let req = ConfirmRequest::new(
                                format!("Add reverse nameserver {ns}"),
                                &sn_add,
                            )
                            .profile(app.active_profile_id())
                            .target(ChangeTarget::server(srv_id, &sn_add))
                            .summary(format!(
                                "Add {ns} as an IPv6 reverse nameserver for {sn_add}?"
                            ))
                            .changes(vec![FieldChange {
                                label: "IPv6 reverse nameservers".to_owned(),
                                from: (!list_add.is_empty()).then(|| list_add.join(", ")),
                                to: Some(next.join(", ")),
                            }]);
                            app.detail.push_intent(AppIntent::OpenConfirm(
                                req,
                                PendingMutation::ServerAction {
                                    server_id: srv_id,
                                    body: ServerActionBody::ChangeIpv6ReverseNameservers {
                                        ipv6_reverse_nameservers: next,
                                    }
                                    .into(),
                                    label: "Add IPv6 reverse nameserver".to_owned(),
                                },
                            ));
                        },
                    ),
                ),
        );
    }

    // 4. Port Blocking (SMTP/25, SSH/22, RDP/3389) & Source/Dest Check
    let pb_on = nets.port_blocking;
    let sn_pb = srv_name.clone();
    let sd_check = nets.source_and_destination_check;
    let sn_sd = srv_name.clone();
    let filter_card = card(p)
        .child(text("Port Blocking & Filtering").font(type_::LABEL).color(p.text))
        .child(
            row()
                .w_full()
                .justify_between()
                .center_y()
                .gap(10.0)
                .child(
                    col()
                        .grow(1.0)
                        .gap(2.0)
                        .child(text("Default port blocking (TCP 22, 25, 3389)").font(type_::LABEL).color(p.text))
                        .child(
                            text("Blocks outgoing SSH, SMTP and Remote Desktop at BinaryLane's edge. Independent of the server firewall rules.")
                                .font(type_::LABEL)
                                .color(p.text_muted)
                                .wrap(),
                        ),
                )
                .child(
                    secondary_btn(
                        "btn-net-port-block",
                        if pb_on { "Disable port blocking" } else { "Enable port blocking" },
                        p,
                    )
                    .on_press(move |app: &mut AppState| {
                        let next = !pb_on;
                        let req = ConfirmRequest::new(
                            if next { "Enable port blocking" } else { "Disable port blocking" },
                            &sn_pb,
                        )
                        .profile(app.active_profile_id())
                        .target(ChangeTarget::server(srv_id, &sn_pb))
                        .summary(if next {
                            format!("Enable port blocking on {sn_pb}? Outgoing TCP 22, 25 and 3389 will be blocked at BinaryLane's edge.")
                        } else {
                            format!("Disable port blocking on {sn_pb}? Outgoing SSH, SMTP and RDP (TCP 22, 25, 3389) will be allowed.")
                        })
                        .changes(vec![FieldChange {
                            label: "Port blocking".to_owned(),
                            from: Some(if pb_on { "Enabled" } else { "Disabled" }.to_owned()),
                            to: Some(if next { "Enabled" } else { "Disabled" }.to_owned()),
                        }]);
                        app.detail.push_intent(AppIntent::OpenConfirm(
                            req,
                            PendingMutation::ServerAction {
                                server_id: srv_id,
                                body: ServerActionBody::ChangePortBlocking { enabled: next }.into(),
                                label: "Change port blocking".to_owned(),
                            },
                        ));
                    }),
                ),
        )
        .child(
            row()
                .w_full()
                .justify_between()
                .center_y()
                .gap(10.0)
                .child(
                    col()
                        .grow(1.0)
                        .gap(2.0)
                        .child(text("Source / destination check").font(type_::LABEL).color(p.text))
                        .child(
                            text("When on, the server can only send and receive packets addressed to its own IPs.")
                                .font(type_::LABEL)
                                .color(p.text_muted),
                        ),
                )
                .child(
                    secondary_btn(
                        "btn-net-src-dst-toggle",
                        match sd_check {
                            Some(true) => "Disable check",
                            Some(false) => "Enable check",
                            None => "Toggle check",
                        },
                        p,
                    )
                    .on_press(move |app: &mut AppState| {
                        let cur = sd_check.unwrap_or(true);
                        let next = !cur;
                        let req = ConfirmRequest::new(
                            if next {
                                "Enable source / destination check"
                            } else {
                                "Disable source / destination check"
                            },
                            &sn_sd,
                        )
                        .profile(app.active_profile_id())
                        .target(ChangeTarget::server(srv_id, &sn_sd))
                        .summary(format!(
                            "{} source/destination packet check on {sn_sd}?",
                            if next { "Enable" } else { "Disable" }
                        ))
                        .changes(vec![FieldChange {
                            label: "Source / destination check".to_owned(),
                            from: sd_check.map(|v| if v { "Enabled" } else { "Disabled" }.to_owned()),
                            to: Some(if next { "Enabled" } else { "Disabled" }.to_owned()),
                        }]);
                        app.detail.push_intent(AppIntent::OpenConfirm(
                            req,
                            PendingMutation::ServerAction {
                                server_id: srv_id,
                                body: ServerActionBody::ChangeSourceAndDestinationCheck {
                                    enabled: next,
                                }
                                .into(),
                                label: "Change source/destination check".to_owned(),
                            },
                        ));
                    }),
                ),
        );

    // 5. VPC attach/change/detach, VPC IPv4 change, Separate Private NIC
    let cur_vpc_id = server.vpc_id;
    let cur_vpc_label = cur_vpc_id
        .and_then(|vid| s.fleet.vpcs.iter().find(|v| v.id == vid))
        .map(|v| format!("{} ({})", v.name, v.ip_range))
        .unwrap_or_else(|| "Public network (no VPC)".to_owned());

    let mut vpc_buttons = row().w_full().gap(6.0).flex_wrap();
    if cur_vpc_id.is_some() {
        let sn = srv_name.clone();
        let from_lbl = cur_vpc_label.clone();
        vpc_buttons = vpc_buttons.child(
            secondary_btn("btn-net-vpc-detach", "Move to public network", p).on_press(
                move |app: &mut AppState| {
                    let req = ConfirmRequest::new("Move to public network", &sn)
                        .profile(app.active_profile_id())
                        .target(ChangeTarget::server(srv_id, &sn))
                        .summary(format!("Move {sn} to the public network? Its private IP will change and existing private connections will drop."))
                        .notes(vec![RESTART_NOTE.to_owned()])
                        .changes(vec![FieldChange {
                            label: "VPC".to_owned(),
                            from: Some(from_lbl.clone()),
                            to: Some("Public network (no VPC)".to_owned()),
                        }]);
                    app.detail.push_intent(AppIntent::OpenConfirm(
                        req,
                        PendingMutation::ServerAction {
                            server_id: srv_id,
                            body: ServerActionBody::ChangeNetwork { vpc_id: None }.into(),
                            label: "Move to public network".to_owned(),
                        },
                    ));
                },
            ),
        );
    }
    for v in &s.fleet.vpcs {
        if cur_vpc_id == Some(v.id) {
            continue;
        }
        let vid = v.id;
        let vlabel = format!("{} ({})", v.name, v.ip_range);
        let from_lbl = cur_vpc_label.clone();
        let sn = srv_name.clone();
        vpc_buttons = vpc_buttons.child(
            secondary_btn(
                format!("btn-net-vpc-{vid}"),
                format!("Move to {}", v.name),
                p,
            )
            .on_press(move |app: &mut AppState| {
                let req = ConfirmRequest::new(format!("Move to {vlabel}"), &sn)
                    .profile(app.active_profile_id())
                    .target(ChangeTarget::server(srv_id, &sn))
                    .summary(format!(
                        "Move {sn} to VPC \"{vlabel}\"? Existing private connections will drop."
                    ))
                    .notes(vec![RESTART_NOTE.to_owned()])
                    .changes(vec![FieldChange {
                        label: "VPC".to_owned(),
                        from: Some(from_lbl.clone()),
                        to: Some(vlabel.clone()),
                    }]);
                app.detail.push_intent(AppIntent::OpenConfirm(
                    req,
                    PendingMutation::ServerAction {
                        server_id: srv_id,
                        body: ServerActionBody::ChangeNetwork { vpc_id: Some(vid) }.into(),
                        label: format!("Move to {vlabel}"),
                    },
                ));
            }),
        );
    }

    let mut vpc_card = card(p)
        .child(
            text("Virtual Private Cloud")
                .font(type_::LABEL)
                .color(p.text),
        )
        .child(key_value_row("Current network", cur_vpc_label, p))
        .child(vpc_buttons);

    if cur_vpc_id.is_some() {
        if let Some(priv_ip) = nets.v4.iter().find(|n| n.r#type == NetworkType::Private) {
            let old_priv = priv_ip.ip_address.clone();
            let sn_ip = srv_name.clone();
            vpc_card = vpc_card.child(
                row()
                    .w_full()
                    .gap(8.0)
                    .center_y()
                    .flex_wrap()
                    .child(text(format!("VPC IPv4 ({old_priv})")).font(type_::LABEL).color(p.text_muted))
                    .child(
                        text_input(&s.detail.vpc_ipv4_input, mono_style())
                            .key("net-vpc-ipv4-input")
                            .label("New private IPv4")
                            .placeholder("10.240.0.50", p.text_dim)
                            .single_line()
                            .w(160.0)
                            .h(28.0)
                            .px(8.0)
                            .radius(radius::SM)
                            .fill(p.surface_alt)
                            .border(1.0, p.border)
                            .color(p.text)
                            .on_edit(|app: &mut AppState| &mut app.detail.vpc_ipv4_input),
                    )
                    .child(
                        secondary_btn("btn-net-vpc-ipv4", "Change VPC IPv4", p).on_press(
                            move |app: &mut AppState| {
                                let next = app.detail.vpc_ipv4_input.text.trim().to_owned();
                                if next.is_empty() || next == old_priv {
                                    return;
                                }
                                let req = ConfirmRequest::new(
                                    format!("Change VPC IPv4 {old_priv} → {next}"),
                                    &sn_ip,
                                )
                                .profile(app.active_profile_id())
                                .target(ChangeTarget::server(srv_id, &sn_ip))
                                .summary(format!("Change this server's private VPC address from {old_priv} to {next}?"))
                                .notes(vec![RESTART_NOTE.to_owned()])
                                .changes(vec![FieldChange {
                                    label: "Private IPv4".to_owned(),
                                    from: Some(old_priv.clone()),
                                    to: Some(next.clone()),
                                }]);
                                app.detail.push_intent(AppIntent::OpenConfirm(
                                    req,
                                    PendingMutation::ServerAction {
                                        server_id: srv_id,
                                        body: ServerActionBody::ChangeVpcIpv4 {
                                            current_ipv4_address: old_priv.clone(),
                                            new_ipv4_address: next,
                                        }
                                        .into(),
                                        label: "Change VPC IPv4".to_owned(),
                                    },
                                ));
                            },
                        ),
                    ),
            );
        }

        let sep_on = nets.separate_private_network_interface.unwrap_or(false);
        let sn_sep = srv_name.clone();
        vpc_card = vpc_card.child(
            row()
                .w_full()
                .justify_between()
                .center_y()
                .child(
                    col()
                        .gap(2.0)
                        .child(text("Separate private interface").font(type_::LABEL).color(p.text))
                        .child(
                            text("Adds a second NIC dedicated to VPC traffic. A running server is restarted when this changes.")
                                .font(type_::LABEL)
                                .color(p.text_muted),
                        ),
                )
                .child(
                    secondary_btn(
                        "btn-net-sep-nic",
                        if sep_on { "Disable separate NIC" } else { "Enable separate NIC" },
                        p,
                    )
                    .on_press(move |app: &mut AppState| {
                        let next = !sep_on;
                        let req = ConfirmRequest::new(
                            if next {
                                "Enable separate private interface"
                            } else {
                                "Disable separate private interface"
                            },
                            &sn_sep,
                        )
                        .profile(app.active_profile_id())
                        .target(ChangeTarget::server(srv_id, &sn_sep))
                        .summary(format!(
                            "{} the dedicated private network interface on {sn_sep}?",
                            if next { "Add" } else { "Remove" }
                        ))
                        .notes(vec![RESTART_NOTE.to_owned()])
                        .changes(vec![FieldChange {
                            label: "Separate private NIC".to_owned(),
                            from: Some(if sep_on { "Enabled" } else { "Disabled" }.to_owned()),
                            to: Some(if next { "Enabled" } else { "Disabled" }.to_owned()),
                        }]);
                        app.detail.push_intent(AppIntent::OpenConfirm(
                            req,
                            PendingMutation::ServerAction {
                                server_id: srv_id,
                                body: ServerActionBody::ChangeSeparatePrivateNetworkInterface {
                                    enabled: next,
                                }
                                .into(),
                                label: "Change separate private interface".to_owned(),
                            },
                        ));
                    }),
                ),
        );
    }

    col()
        .key("detail-network")
        .w_full()
        .gap(12.0)
        .child(ddos_card)
        .child(iface_card)
        .child(ipv6_card)
        .child(filter_card)
        .child(vpc_card)
}
