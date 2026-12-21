//! Server Detail: Cloud-Init, Recovery, and Cancel sub-tabs (`ServerDetails.tsx`).
//!
//! Security invariants:
//! - Guest diagnostics (`ping`, `is_running`, `uptime`) do NOT confirm!
//! - `enable_rescue_mode` uses `UnpublishedActionBody::EnableRescueMode` AND includes the
//!   `UNPUBLISHED_ACTIONS` warning note per `AGENTS.md` #129!
//! - `Cancel Server` is `Severity::Irreversible` with exact typed target-name confirmation
//!   and the reason picker (`Other` requires detail)!

use bldesk_core::api::schema::{
    DiagnosticAction, IntOrString, NetworkType, Server, ServerActionBody, UnpublishedActionBody,
};
use bldesk_core::confirm::{
    ChangeTarget, ConfirmReasonSpec, ConfirmRequest, FieldChange, Severity,
};
use bldesk_core::fleet::action_labels::unpublished_action_notes;
use bldesk_core::pricing::server_pricing::{ConfiguredCostInput, billing_total, configured_cost};
use rune::tok::{Family, TextStyle, radius, type_};
use rune::{Cx, El, col, el, row, text, text_input};

use crate::state::{AppIntent, AppState, PendingMutation};
use crate::theme::{ThemePalette, badge, card, danger_btn, pill, secondary_btn};

use super::change_plan_tab::{image_to_like, size_to_like, tax_code_like};
use super::overview::format_uptime_ms;

fn mono_style() -> TextStyle {
    TextStyle::new(11.5, 400.0).family(Family::SystemMono)
}

/// Cloud-Init sub-tab: read-only viewer of stored `user_data` with copy button.
pub fn view_cloud_init(
    s: &AppState,
    server: &Server,
    p: &ThemePalette,
    _cx: &mut Cx<AppState>,
) -> El {
    let user_data = s.fleet.server_user_data.get(&server.id).cloned();
    let copy_btn = if let Some(ud) = user_data.clone() {
        secondary_btn("btn-ci-copy", "Copy", p).on_press(move |app: &mut AppState| {
            app.detail.push_intent(AppIntent::CopyText {
                label: "Cloud-init user data".to_owned(),
                text: ud.clone(),
            });
        })
    } else {
        crate::theme::action_btn(
            "btn-ci-copy",
            "Copy",
            p.text_dim,
            p.surface_alt,
            p.border,
            false,
        )
    };

    card(p)
        .key("detail-cloud-init")
        .child(
            row()
                .w_full()
                .justify_between()
                .center_y()
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(2.0)
                        .child(text("Cloud-init user data").font(type_::TITLE).color(p.text))
                        .child(
                            text("User data is copied as stored on the server, including any secrets or keys.")
                                .font(type_::LABEL)
                                .color(p.text_muted)
                                .wrap(),
                        ),
                )
                .child(copy_btn),
        )
        .child(match user_data {
            Some(ud) if !ud.is_empty() => el()
                .w_full()
                .padding(10.0)
                .radius(radius::SM)
                .fill(p.surface_alt)
                .border(1.0, p.border_subtle)
                .child(text(ud).font(mono_style()).color(p.text).wrap()),
            _ => text("This server has no stored user data.")
                .font(type_::BODY)
                .color(p.text_muted),
        })
}

/// Recovery sub-tab: host node info, guest diagnostics (no confirm!), Rescue Mode (unpublished note), Rebuild & Reset Password.
pub fn view_recovery(
    s: &AppState,
    server: &Server,
    p: &ThemePalette,
    _cx: &mut Cx<AppState>,
) -> El {
    let srv_id = server.id;
    let srv_name = server.name.clone();
    let sn_rescue = srv_name.clone();
    let sn_pw = srv_name.clone();
    let sn_rb = srv_name.clone();
    let cur_img = server.image.slug.clone();

    let host_bar = row()
        .w_full()
        .gap(16.0)
        .padding(10.0)
        .radius(radius::SM)
        .fill(p.surface_alt)
        .border(1.0, p.border_subtle)
        .flex_wrap()
        .child(
            text(format!("Host node: {}", server.host.display_name))
                .font(mono_style())
                .color(p.text),
        )
        .child(
            text(format!(
                "Host uptime: {}",
                format_uptime_ms(server.host.uptime_ms.unwrap_or(0))
            ))
            .font(mono_style())
            .color(p.text_muted),
        );

    let diag_row = row()
        .w_full()
        .gap(8.0)
        .flex_wrap()
        .child(
            secondary_btn("btn-rec-ping", "VPS Ping Check", p).on_press(
                move |app: &mut AppState| {
                    app.detail
                        .push_intent(AppIntent::SubmitDiagnostic(srv_id, DiagnosticAction::Ping));
                },
            ),
        )
        .child(
            secondary_btn("btn-rec-uptime", "VPS Uptime", p).on_press(
                move |app: &mut AppState| {
                    app.detail
                        .push_intent(AppIntent::SubmitDiagnostic(srv_id, DiagnosticAction::Uptime));
                },
            ),
        )
        .child(
            secondary_btn("btn-rec-running", "Is Running", p).on_press(
                move |app: &mut AppState| {
                    app.detail.push_intent(AppIntent::SubmitDiagnostic(
                        srv_id,
                        DiagnosticAction::IsRunning,
                    ));
                },
            ),
        )
        .child(
            secondary_btn("btn-rec-rescue", "Boot into Rescue Mode", p).on_press(
                move |app: &mut AppState| {
                    let notes: Vec<String> = unpublished_action_notes("enable_rescue_mode")
                        .unwrap_or_default()
                        .into_iter()
                        .map(str::to_owned)
                        .collect();
                    let req = ConfirmRequest::new("Enable Rescue Mode", &sn_rescue)
                        .profile(app.active_profile_id())
                        .target(ChangeTarget::server(srv_id, &sn_rescue))
                        .severity(Severity::Destructive)
                        .summary("Submits \"Enable Rescue Mode\" to BinaryLane.")
                        .notes(notes);
                    app.detail.push_intent(AppIntent::OpenConfirm(
                        req,
                        PendingMutation::ServerAction {
                            server_id: srv_id,
                            body: UnpublishedActionBody::EnableRescueMode.into(),
                            label: "Enable Rescue Mode".to_owned(),
                        },
                    ));
                },
            ),
        )
        .child(
            secondary_btn("btn-rec-reset-pw", "Reset Password", p).on_press(
                move |app: &mut AppState| {
                    let req = ConfirmRequest::new("Reset Root/Admin Password", &sn_pw)
                        .profile(app.active_profile_id())
                        .target(ChangeTarget::server(srv_id, &sn_pw))
                        .severity(Severity::Destructive)
                        .summary("Resets the root/administrator password. Anything using the old password stops authenticating.");
                    app.detail.push_intent(AppIntent::OpenConfirm(
                        req,
                        PendingMutation::ServerAction {
                            server_id: srv_id,
                            body: ServerActionBody::PasswordReset {
                                password: None,
                                username: None,
                            }
                            .into(),
                            label: "Reset Password".to_owned(),
                        },
                    ));
                },
            ),
        );

    let rebuild_row = row()
        .w_full()
        .gap(8.0)
        .center_y()
        .flex_wrap()
        .child(
            text_input(&s.detail.rebuild_image_input, mono_style())
                .key("rec-rebuild-image")
                .label("Rebuild image slug")
                .placeholder("ubuntu-24-04", p.text_dim)
                .single_line()
                .w(220.0)
                .h(28.0)
                .px(8.0)
                .radius(radius::SM)
                .fill(p.surface_alt)
                .border(1.0, p.border)
                .color(p.text)
                .on_edit(|app: &mut AppState| &mut app.detail.rebuild_image_input),
        )
        .child(
            danger_btn("btn-rec-rebuild", "Rebuild server", p).on_press(
                move |app: &mut AppState| {
                    let img = app.detail.rebuild_image_input.text.trim().to_owned();
                    if img.is_empty() {
                        return;
                    }
                    let req = ConfirmRequest::new("Rebuild Server OS", &sn_rb)
                        .profile(app.active_profile_id())
                        .target(ChangeTarget::server(srv_id, &sn_rb))
                        .severity(Severity::Irreversible)
                        .summary(format!(
                            "Erases the disk and reinstalls from image \"{img}\". Every file on the server is destroyed; the IP addresses are kept."
                        ))
                        .notes(vec![
                            "Take a backup first if anything on this server matters.".to_owned(),
                        ])
                        .changes(vec![FieldChange {
                            label: "Image".to_owned(),
                            from: cur_img.clone(),
                            to: Some(img.clone()),
                        }]);
                    app.detail.push_intent(AppIntent::OpenConfirm(
                        req,
                        PendingMutation::ServerAction {
                            server_id: srv_id,
                            body: ServerActionBody::Rebuild {
                                image: Some(IntOrString::String(img)),
                                options: None,
                            }
                            .into(),
                            label: "Rebuild Server OS".to_owned(),
                        },
                    ));
                },
            ),
        );

    card(p)
        .key("detail-recovery")
        .child(text("Emergency Recovery & Rescue").font(type_::TITLE).color(p.text))
        .child(
            text("Run diagnostics against the VPS, reboot into safe rescue mode, reset the password, or rebuild the OS.")
                .font(type_::BODY)
                .color(p.text_muted)
                .wrap(),
        )
        .child(host_bar)
        .child(diag_row)
        .child(badge(
            "Boot into Rescue Mode is not in BinaryLane's public API reference (documented warning shown on confirm).",
            p.warning,
            p.warning_soft,
        ))
        .child(rebuild_row)
}

/// Cancel sub-tab: billed cost computed via `bldesk_core::pricing`, Cancel Server (`Irreversible` typed target-name + reason picker), Uncancel Server.
pub fn view_cancel(s: &AppState, server: &Server, p: &ThemePalette, _cx: &mut Cx<AppState>) -> El {
    let srv_id = server.id;
    let srv_name = server.name.clone();
    let sn_cancel = srv_name.clone();
    let sn_uncancel = srv_name.clone();
    let size_slug = server.size_slug.clone();
    let pub_ip = server
        .networks
        .v4
        .iter()
        .find(|n| n.r#type == NetworkType::Public)
        .map(|n| n.ip_address.clone());

    let sl = size_to_like(&server.size);
    let il = image_to_like(&server.image);
    let cur_opts = server.selected_size_options.as_ref();
    let cost = configured_cost(&ConfiguredCostInput {
        size: &sl,
        image: Some(&il),
        memory_mb: server.memory.max(0) as u64,
        disk_gb: server.disk.max(0) as u64,
        ip_count: cur_opts
            .map(|o| o.ipv4_addresses.max(0) as u64)
            .unwrap_or(1),
        daily_backups: cur_opts.map(|o| o.daily_backups.max(0) as u64).unwrap_or(0),
        weekly_backups: cur_opts
            .map(|o| o.weekly_backups.max(0) as u64)
            .unwrap_or(0),
        monthly_backups: cur_opts
            .map(|o| o.monthly_backups.max(0) as u64)
            .unwrap_or(0),
        offsite_backups: cur_opts.map(|o| o.offsite_backups).unwrap_or(false),
        transfer_tb: Some(cur_opts.map(|o| o.transfer).unwrap_or(server.size.transfer)),
        licences_monthly: 0.0,
    });
    let tc = tax_code_like(s);
    let billed_note = cost.and_then(|c| {
        if c.total <= 0.0 {
            return None;
        }
        let bt = billing_total(c.total, tc.as_ref());
        let note = if bt.note.is_empty() {
            String::new()
        } else {
            format!(" {}", bt.note)
        };
        Some(format!(
            "This server currently bills at ${:.2}/month{note}.",
            bt.total
        ))
    });

    card(p)
        .key("detail-cancel")
        .border(1.0, p.danger.alpha(0.6))
        .child(text("Cancel Server").font(type_::TITLE).color(p.danger))
        .child(
            text("Cancels the Cloud Server service. It is cancelled within five minutes, after which an invoice is generated for usage to date. The server and its data are destroyed and cannot be recovered.")
                .font(type_::BODY)
                .color(p.text)
                .wrap(),
        )
        .child(if let Some(note) = &billed_note {
            pill(note.clone(), p)
        } else {
            el()
        })
        .child(
            row()
                .gap(10.0)
                .center_y()
                .flex_wrap()
                .child(
                    danger_btn("btn-cancel-server", "Cancel Server", p).on_press(
                        move |app: &mut AppState| {
                            let mut notes = vec![
                                "There is no undo - BinaryLane keeps no copy of a cancelled server."
                                    .to_owned(),
                            ];
                            if let Some(bn) = &billed_note {
                                notes.push(bn.clone());
                            }
                            let req = ConfirmRequest::new("Cancel server", &sn_cancel)
                                .profile(app.active_profile_id())
                                .target(ChangeTarget::server(srv_id, &sn_cancel))
                                .severity(Severity::Irreversible)
                                .summary("Destroys the server and everything on it. The service is cancelled within five minutes and an invoice is generated for usage to date. Backups attached to it go with it.")
                                .notes(notes)
                                .changes(vec![
                                    FieldChange {
                                        label: "Plan".to_owned(),
                                        from: Some(size_slug.clone()),
                                        to: None,
                                    },
                                    FieldChange {
                                        label: "Public IPv4".to_owned(),
                                        from: pub_ip.clone(),
                                        to: None,
                                    },
                                ])
                                .reason(ConfirmReasonSpec {
                                    label: "Why are you cancelling?".to_owned(),
                                    options: vec![
                                        "No longer required".to_owned(),
                                        "Too expensive".to_owned(),
                                        "Moving to another provider".to_owned(),
                                        "Performance did not meet expectations".to_owned(),
                                        "Technical issues".to_owned(),
                                        "Created by mistake / testing".to_owned(),
                                        "Other".to_owned(),
                                    ],
                                    detail_placeholder: Some("Please specify…".to_owned()),
                                    require_detail_for: vec!["Other".to_owned()],
                                });
                            app.detail.push_intent(AppIntent::OpenConfirm(
                                req,
                                PendingMutation::CancelServer {
                                    server_id: srv_id,
                                    reason: None,
                                },
                            ));
                        },
                    ),
                )
                .child(
                    secondary_btn("btn-uncancel-server", "Uncancel Server", p).on_press(
                        move |app: &mut AppState| {
                            let req = ConfirmRequest::new("Uncancel server", &sn_uncancel)
                                .profile(app.active_profile_id())
                                .target(ChangeTarget::server(srv_id, &sn_uncancel))
                                .severity(Severity::Normal)
                                .summary(format!("Reverts the pending cancellation of {sn_uncancel}."));
                            app.detail.push_intent(AppIntent::OpenConfirm(
                                req,
                                PendingMutation::ServerAction {
                                    server_id: srv_id,
                                    body: ServerActionBody::Uncancel.into(),
                                    label: "Uncancel server".to_owned(),
                                },
                            ));
                        },
                    ),
                ),
        )
}
