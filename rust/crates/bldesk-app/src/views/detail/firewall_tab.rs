//! Server Detail: Firewall sub-tab (embeds the server's ordered IPv4 rule editor).
//!
//! Reuses `bldesk_core::firewall` (`diff_lines`, `rule_summary`), supports move up/down reorder,
//! adding before the catch-all drop, inline rule deletion, LCS diff preview, and explicit Save
//! through the shared `ConfirmDialog` (`Irreversible` when clearing all rules!).

use bldesk_core::api::schema::{
    AdvancedFirewallRuleAction, AdvancedFirewallRuleProtocol, FwRule, FwRuleRequest, Server,
};
use bldesk_core::confirm::{ChangeTarget, ConfirmRequest, DiffLine, DiffLineKind, Severity};
use bldesk_core::firewall::diff::{DiffLineKind as FwDiffKind, diff_lines};
use rune::tok::{Family, TextStyle, radius, type_};
use rune::{Cx, El, col, row, text, text_input};

fn mono_style() -> TextStyle {
    TextStyle::new(11.5, 400.0).family(Family::SystemMono)
}

fn format_fw_rule(
    action: &str,
    protocol: &str,
    src: &str,
    dst: &str,
    ports: &str,
    desc: &str,
) -> String {
    let port_part = if ports.is_empty() {
        String::new()
    } else {
        format!(" :{ports}")
    };
    let desc_part = if desc.is_empty() {
        String::new()
    } else {
        format!(" # {desc}")
    };
    format!("{action} {protocol} {src} -> {dst}{port_part}{desc_part}")
}

use crate::state::{AppIntent, AppState, PendingMutation};
use crate::theme::{ThemePalette, badge, card, danger_btn, pill, primary_btn, secondary_btn};

fn fw_rule_to_req(r: &FwRule) -> FwRuleRequest {
    FwRuleRequest {
        action: r.action,
        description: r.description.clone(),
        destination_addresses: r.destination_addresses.clone(),
        destination_ports: r.destination_ports.clone(),
        protocol: r.protocol,
        source_addresses: r.source_addresses.clone(),
    }
}

fn req_to_line(r: &FwRuleRequest) -> String {
    let ports = r
        .destination_ports
        .as_ref()
        .map(|p| p.join(","))
        .unwrap_or_default();
    let desc = r.description.as_deref().unwrap_or("");
    format_fw_rule(
        r.action.as_str(),
        r.protocol.as_str(),
        &r.source_addresses.join(","),
        &r.destination_addresses.join(","),
        &ports,
        desc,
    )
}

fn is_catch_all_drop(r: &FwRuleRequest) -> bool {
    r.action == AdvancedFirewallRuleAction::Drop
        && r.protocol == AdvancedFirewallRuleProtocol::All
        && r.source_addresses.iter().any(|s| s == "0.0.0.0/0")
}

pub fn view_firewall(
    s: &AppState,
    server: &Server,
    p: &ThemePalette,
    _cx: &mut Cx<AppState>,
) -> El {
    let srv_id = server.id;
    let srv_name = server.name.clone();
    let baseline: Vec<FwRuleRequest> = s
        .fleet
        .server_firewalls
        .get(&srv_id)
        .map(|rules| rules.iter().map(fw_rule_to_req).collect())
        .unwrap_or_default();
    let draft: Vec<FwRuleRequest> = s
        .detail
        .fw_draft
        .get(&srv_id)
        .cloned()
        .unwrap_or_else(|| baseline.clone());

    let before_lines: Vec<String> = baseline.iter().map(req_to_line).collect();
    let after_lines: Vec<String> = draft.iter().map(req_to_line).collect();
    let diff: Vec<DiffLine> = diff_lines(&before_lines, &after_lines)
        .into_iter()
        .map(|d| DiffLine {
            kind: match d.kind {
                FwDiffKind::Add => DiffLineKind::Add,
                FwDiffKind::Remove => DiffLineKind::Remove,
                FwDiffKind::Same => DiffLineKind::Context,
            },
            text: d.text,
        })
        .collect();
    let has_changes = before_lines != after_lines;

    let mut rules_col = col().w_full().gap(6.0);
    if draft.is_empty() {
        rules_col = rules_col.child(
            text("No firewall rules configured — all inbound traffic is currently unrestricted at the edge.")
                .font(type_::LABEL)
                .color(p.warning),
        );
    } else {
        for (idx, r) in draft.iter().enumerate() {
            let line = req_to_line(r);
            let is_accept = r.action == AdvancedFirewallRuleAction::Accept;
            let len = draft.len();
            let base_copy = baseline.clone();
            let base_copy2 = baseline.clone();
            let base_copy3 = baseline.clone();
            rules_col = rules_col.child(
                row()
                    .key(format!("srv-fw-row-{idx}"))
                    .w_full()
                    .gap(6.0)
                    .px(8.0)
                    .py(5.0)
                    .center_y()
                    .radius(radius::SM)
                    .fill(p.surface_alt)
                    .border(1.0, p.border_subtle)
                    .child(
                        text(format!("#{}", idx + 1))
                            .font(mono_style())
                            .color(p.text_dim),
                    )
                    .child(badge(
                        r.action.as_str(),
                        if is_accept { p.success } else { p.danger },
                        if is_accept {
                            p.success_soft
                        } else {
                            p.danger_soft
                        },
                    ))
                    .child(text(line).grow(1.0).font(mono_style()).color(p.text).wrap())
                    .child(
                        crate::theme::action_btn(
                            format!("fw-up-{idx}"),
                            "↑",
                            p.text,
                            p.surface,
                            p.border,
                            idx > 0,
                        )
                        .on_press(move |app: &mut AppState| {
                            if idx == 0 {
                                return;
                            }
                            let list = app
                                .detail
                                .fw_draft
                                .entry(srv_id)
                                .or_insert_with(|| base_copy.clone());
                            if idx < list.len() {
                                list.swap(idx, idx - 1);
                            }
                        }),
                    )
                    .child(
                        crate::theme::action_btn(
                            format!("fw-down-{idx}"),
                            "↓",
                            p.text,
                            p.surface,
                            p.border,
                            idx + 1 < len,
                        )
                        .on_press(move |app: &mut AppState| {
                            let list = app
                                .detail
                                .fw_draft
                                .entry(srv_id)
                                .or_insert_with(|| base_copy2.clone());
                            if idx + 1 < list.len() {
                                list.swap(idx, idx + 1);
                            }
                        }),
                    )
                    .child(danger_btn(format!("fw-del-{idx}"), "Remove", p).on_press(
                        move |app: &mut AppState| {
                            let list = app
                                .detail
                                .fw_draft
                                .entry(srv_id)
                                .or_insert_with(|| base_copy3.clone());
                            if idx < list.len() {
                                list.remove(idx);
                            }
                        },
                    )),
            );
        }
    }

    // Add rule form (inserts before catch-all drop automatically!)
    let base_add = baseline.clone();
    let add_bar = row()
        .w_full()
        .gap(6.0)
        .center_y()
        .flex_wrap()
        .child(
            text_input(&s.detail.fw_new_port, mono_style())
                .key("fw-add-port")
                .label("Destination port")
                .placeholder("443 or 8000-8080", p.text_dim)
                .single_line()
                .w(120.0)
                .h(28.0)
                .px(8.0)
                .radius(radius::SM)
                .fill(p.surface_alt)
                .border(1.0, p.border)
                .color(p.text)
                .on_edit(|app: &mut AppState| &mut app.detail.fw_new_port),
        )
        .child(
            text_input(&s.detail.fw_new_src, mono_style())
                .key("fw-add-src")
                .label("Source CIDR")
                .placeholder("0.0.0.0/0", p.text_dim)
                .single_line()
                .w(140.0)
                .h(28.0)
                .px(8.0)
                .radius(radius::SM)
                .fill(p.surface_alt)
                .border(1.0, p.border)
                .color(p.text)
                .on_edit(|app: &mut AppState| &mut app.detail.fw_new_src),
        )
        .child(
            text_input(&s.detail.fw_new_desc, type_::BODY)
                .key("fw-add-desc")
                .label("Rule description")
                .placeholder("Description", p.text_dim)
                .single_line()
                .grow(1.0)
                .min_w(140.0)
                .h(28.0)
                .px(8.0)
                .radius(radius::SM)
                .fill(p.surface_alt)
                .border(1.0, p.border)
                .color(p.text)
                .on_edit(|app: &mut AppState| &mut app.detail.fw_new_desc),
        )
        .child(
            secondary_btn("btn-fw-add-rule", "Add rule (before drop)", p).on_press(
                move |app: &mut AppState| {
                    let port = app.detail.fw_new_port.text.trim().to_owned();
                    let src = if app.detail.fw_new_src.text.trim().is_empty() {
                        "0.0.0.0/0".to_owned()
                    } else {
                        app.detail.fw_new_src.text.trim().to_owned()
                    };
                    let desc = (!app.detail.fw_new_desc.text.trim().is_empty())
                        .then(|| app.detail.fw_new_desc.text.trim().to_owned());
                    let new_rule = FwRuleRequest {
                        action: AdvancedFirewallRuleAction::Accept,
                        description: desc,
                        destination_addresses: vec!["0.0.0.0/0".to_owned()],
                        destination_ports: (!port.is_empty()).then(|| vec![port]),
                        protocol: AdvancedFirewallRuleProtocol::Tcp,
                        source_addresses: vec![src],
                    };
                    let list = app
                        .detail
                        .fw_draft
                        .entry(srv_id)
                        .or_insert_with(|| base_add.clone());
                    let insert_at = list
                        .iter()
                        .position(is_catch_all_drop)
                        .unwrap_or(list.len());
                    list.insert(insert_at, new_rule);
                    app.detail.fw_new_port = rune::TextEdit::new("");
                    app.detail.fw_new_desc = rune::TextEdit::new("");
                },
            ),
        );

    // LCS diff preview
    let mut diff_col = col().w_full().gap(2.0);
    if has_changes {
        for d in &diff {
            if d.kind == DiffLineKind::Context {
                continue;
            }
            let (prefix, fg) = match d.kind {
                DiffLineKind::Add => ("+ ", p.success),
                DiffLineKind::Remove => ("- ", p.danger),
                DiffLineKind::Context => ("  ", p.text_muted),
            };
            diff_col = diff_col.child(
                text(format!("{prefix}{}", d.text))
                    .font(mono_style())
                    .color(fg)
                    .wrap(),
            );
        }
    } else {
        diff_col = diff_col.child(pill("No unsaved firewall changes", p));
    }

    let draft_save = draft.clone();
    let diff_save = diff.clone();
    let sn_save = srv_name.clone();
    let action_bar = row()
        .w_full()
        .gap(8.0)
        .center_y()
        .child(
            primary_btn("btn-fw-save", "Save changes", p).on_press(move |app: &mut AppState| {
                if !has_changes {
                    return;
                }
                let clearing = draft_save.is_empty();
                let req = ConfirmRequest::new(
                    if clearing {
                        "Clear all firewall rules"
                    } else {
                        "Save firewall rules"
                    },
                    &sn_save,
                )
                .profile(app.active_profile_id())
                .target(ChangeTarget::server(srv_id, &sn_save))
                .severity(if clearing {
                    Severity::Irreversible
                } else {
                    Severity::Destructive
                })
                .summary(if clearing {
                    format!("Clears ALL firewall rules on {sn_save}, leaving every port exposed.")
                } else {
                    format!(
                        "Replaces the firewall ruleset on {sn_save} with {} rules.",
                        draft_save.len()
                    )
                })
                .diff(diff_save.clone());
                app.detail.push_intent(AppIntent::OpenConfirm(
                    req,
                    PendingMutation::UpdateFirewall {
                        server_id: srv_id,
                        rules: draft_save.clone(),
                    },
                ));
            }),
        )
        .child(
            secondary_btn("btn-fw-reset", "Discard changes", p).on_press(
                move |app: &mut AppState| {
                    app.detail.fw_draft.remove(&srv_id);
                },
            ),
        );

    col()
        .key("detail-firewall")
        .w_full()
        .gap(12.0)
        .child(
            card(p)
                .child(
                    text(format!("Ordered IPv4 Firewall Rules — {}", server.name))
                        .font(type_::LABEL)
                        .color(p.text),
                )
                .child(rules_col)
                .child(add_bar),
        )
        .child(
            card(p)
                .child(text("LCS Diff Preview").font(type_::LABEL).color(p.text))
                .child(diff_col)
                .child(action_bar),
        )
}
