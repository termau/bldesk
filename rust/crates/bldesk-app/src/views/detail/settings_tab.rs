//! Server Detail: Settings sub-tab (`ServerSettings.tsx`, all 8 inner tabs).
//!
//! Includes:
//! - Hostname rename
//! - Local Tags
//! - Disks (add / resize / delete — delete is `Irreversible` requiring disk label or ID!)
//! - Advanced Features (machine type, processor model, video device, Disable SELinux, Change Kernel)
//! - Threshold Alerts (all 8 rules, yellow alert banner if breached, sends ONLY changed rules!)
//! - Region Migration
//! - Partner Server anti-affinity
//! - Danger Zone (Reset Password respecting `password_change_supported`, Hard Power Cycle, OS Rebuild `Irreversible`)

use bldesk_core::api::schema::{
    IntOrString, Server, ServerActionBody, ThresholdAlertRequest, ThresholdAlertType,
};
use bldesk_core::confirm::{ChangeTarget, ConfirmRequest, FieldChange, Severity};
use bldesk_core::fleet::advanced_features::{format_machine_type, visible_features};
use bldesk_core::fleet::threshold_alerts::{
    alert_value_limits, describe_reached_alert, raised_alerts, short_unit,
};
use rune::tok::{Family, TextStyle, radius, type_};
use rune::{Cx, El, col, el, row, text, text_input};

fn mono_style() -> TextStyle {
    TextStyle::new(11.5, 400.0).family(Family::SystemMono)
}

use crate::state::{AppIntent, AppState, PendingMutation};
use crate::theme::{
    ThemePalette, action_btn, badge, card, danger_btn, pill, primary_btn, secondary_btn,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SettingsInnerTab {
    #[default]
    Hostname,
    Tags,
    Disks,
    Advanced,
    Alerts,
    Region,
    Partner,
    Danger,
}

impl SettingsInnerTab {
    pub const ALL: &'static [SettingsInnerTab] = &[
        Self::Hostname,
        Self::Tags,
        Self::Disks,
        Self::Advanced,
        Self::Alerts,
        Self::Region,
        Self::Partner,
        Self::Danger,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Hostname => "Hostname",
            Self::Tags => "Tags",
            Self::Disks => "Disks",
            Self::Advanced => "Advanced",
            Self::Alerts => "Alerts",
            Self::Region => "Region",
            Self::Partner => "Partner Server",
            Self::Danger => "Danger Zone",
        }
    }
}

pub fn view_settings(
    s: &AppState,
    server: &Server,
    p: &ThemePalette,
    _cx: &mut Cx<AppState>,
) -> El {
    let srv_id = server.id;
    let srv_name = server.name.clone();
    let active = s.detail.settings_tab;

    let mut sub_nav = row().w_full().gap(4.0).scroll_x();
    for tab in SettingsInnerTab::ALL {
        let t = *tab;
        let sel = t == active;
        sub_nav = sub_nav.child(
            action_btn(
                format!("settings-sub-{:?}", t),
                t.label(),
                if sel { p.accent } else { p.text_muted },
                if sel { p.accent_soft } else { p.surface_alt },
                if sel { p.accent } else { p.border },
                true,
            )
            .on_press(move |app: &mut AppState| {
                app.detail.settings_tab = t;
            }),
        );
    }

    let body = match active {
        SettingsInnerTab::Hostname => {
            let sn = srv_name.clone();
            card(p)
                .child(text("Server Display Name").font(type_::LABEL).color(p.text))
                .child(
                    text("Changes the display label in mPanel and the API. The OS hostname inside the guest is not touched.")
                        .font(type_::LABEL)
                        .color(p.text_muted),
                )
                .child(
                    row()
                        .gap(8.0)
                        .center_y()
                        .child(
                            text_input(&s.detail.rename_input, mono_style())
                                .key("settings-rename-input")
                                .label("mPanel Name")
                                .placeholder(&server.name, p.text_dim)
                                .single_line()
                                .w(240.0)
                                .h(28.0)
                                .px(8.0)
                                .radius(radius::SM)
                                .fill(p.surface_alt)
                                .border(1.0, p.border)
                                .color(p.text)
                                .on_edit(|app: &mut AppState| &mut app.detail.rename_input),
                        )
                        .child(
                            primary_btn("btn-settings-rename", "Change Name", p).on_press(
                                move |app: &mut AppState| {
                                    let next = app.detail.rename_input.text.trim().to_owned();
                                    if next.is_empty() || next == sn {
                                        return;
                                    }
                                    let req = ConfirmRequest::new("Rename Server", &sn)
                                        .profile(app.active_profile_id())
                                        .target(ChangeTarget::server(srv_id, &sn))
                                        .summary("Changes the display name in mPanel and the API.")
                                        .changes(vec![FieldChange {
                                            label: "Name".to_owned(),
                                            from: Some(sn.clone()),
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
                        ),
                )
        }
        SettingsInnerTab::Tags => {
            let tags = s.tags.get(&srv_id).cloned().unwrap_or_default();
            let mut chips = row().w_full().gap(6.0).flex_wrap();
            for t in &tags {
                let tag_rm = t.clone();
                chips = chips.child(
                    secondary_btn(format!("srv-tag-rm-{t}"), format!("{t} ×"), p).on_press(
                        move |app: &mut AppState| {
                            app.detail.push_intent(AppIntent::ApplyLocalTag(
                                crate::state::LocalTagMutation::SetTag {
                                    server_ids: vec![srv_id],
                                    tag: tag_rm.clone(),
                                    present: false,
                                },
                            ));
                        },
                    ),
                );
            }
            card(p)
                .child(text("Local Tags").font(type_::LABEL).color(p.text))
                .child(
                    text("Tags are local labels stored on this device for the active profile. Nothing here contacts BinaryLane or writes History.")
                        .font(type_::LABEL)
                        .color(p.text_muted),
                )
                .child(chips)
                .child(
                    row()
                        .gap(8.0)
                        .center_y()
                        .child(
                            text_input(&s.detail.tag_input, type_::BODY)
                                .key("settings-tag-input")
                                .label("Add a tag")
                                .placeholder("prod, web, critical", p.text_dim)
                                .single_line()
                                .w(200.0)
                                .h(28.0)
                                .px(8.0)
                                .radius(radius::SM)
                                .fill(p.surface_alt)
                                .border(1.0, p.border)
                                .color(p.text)
                                .on_edit(|app: &mut AppState| &mut app.detail.tag_input),
                        )
                        .child(
                            secondary_btn("btn-settings-add-tag", "Add tag", p).on_press(
                                move |app: &mut AppState| {
                                    let next = app.detail.tag_input.text.trim().to_owned();
                                    if next.is_empty() {
                                        return;
                                    }
                                    app.detail.tag_input = rune::TextEdit::new("");
                                    app.detail.push_intent(AppIntent::ApplyLocalTag(
                                        crate::state::LocalTagMutation::SetTag {
                                            server_ids: vec![srv_id],
                                            tag: next,
                                            present: true,
                                        },
                                    ));
                                },
                            ),
                        ),
                )
        }
        SettingsInnerTab::Disks => {
            let mut list = col().w_full().gap(6.0);
            for disk in &server.disks {
                let did = disk.id;
                let ddesc = disk
                    .description
                    .clone()
                    .unwrap_or_else(|| format!("Disk #{did}"));
                let dsize = disk.size_gigabytes;
                let is_primary = disk.primary;
                let sn_r = srv_name.clone();
                let sn_d = srv_name.clone();
                let ddesc_d = ddesc.clone();
                let expected = disk
                    .description
                    .clone()
                    .filter(|x| !x.trim().is_empty())
                    .unwrap_or_else(|| did.to_string());
                list = list.child(
                    row()
                        .w_full()
                        .gap(8.0)
                        .py(4.0)
                        .center_y()
                        .flex_wrap()
                        .child(text(format!("{ddesc} (#{did})")).font(type_::LABEL).color(p.text))
                        .child(pill(if is_primary { "Primary OS" } else { "Secondary" }, p))
                        .child(text(format!("{dsize} GB")).font(mono_style()).color(p.text_muted))
                        .child(el().grow(1.0))
                        .child(
                            secondary_btn(format!("btn-disk-resize-{did}"), "Resize (+10 GB)", p)
                                .on_press(move |app: &mut AppState| {
                                    let target_gb = app
                                        .detail
                                        .resize_disk_gb_input
                                        .text
                                        .trim()
                                        .parse::<i32>()
                                        .unwrap_or((dsize + 10.0).round() as i32);
                                    let cur_gb = dsize.round() as i32;
                                    if target_gb == cur_gb || target_gb < 1 {
                                        return;
                                    }
                                    let shrink = target_gb < cur_gb;
                                    let req = ConfirmRequest::new("Resize Disk", &sn_r)
                                        .profile(app.active_profile_id())
                                        .target(ChangeTarget::server(srv_id, &sn_r))
                                        .severity(if shrink {
                                            Severity::Destructive
                                        } else {
                                            Severity::Normal
                                        })
                                        .summary(if shrink {
                                            "Shrinks the disk at the block level. Reducing size can cause filesystem corruption if not shrunk inside the OS first."
                                        } else {
                                            "Grows the disk. The filesystem inside the OS still has to be extended to use the space."
                                        })
                                        .changes(vec![FieldChange {
                                            label: ddesc.clone(),
                                            from: Some(format!("{dsize} GB")),
                                            to: Some(format!("{target_gb} GB")),
                                        }]);
                                    app.detail.push_intent(AppIntent::OpenConfirm(
                                        req,
                                        PendingMutation::ServerAction {
                                            server_id: srv_id,
                                            body: ServerActionBody::ResizeDisk {
                                                disk_id: did,
                                                size_gigabytes: target_gb,
                                            }
                                            .into(),
                                            label: "Resize Disk".to_owned(),
                                        },
                                    ));
                                }),
                        )
                        .child(if !is_primary {
                            danger_btn(format!("btn-disk-del-{did}"), "Delete", p).on_press(
                                move |app: &mut AppState| {
                                    let req = ConfirmRequest::new("Delete Disk", &sn_d)
                                        .profile(app.active_profile_id())
                                        .target(ChangeTarget::server(srv_id, &sn_d))
                                        .severity(Severity::Irreversible)
                                        .type_to_confirm(expected.clone())
                                        .summary(format!(
                                            "Permanently deletes the {dsize} GB secondary disk \"{ddesc_d}\". Everything on it is gone."
                                        ))
                                        .changes(vec![FieldChange {
                                            label: "Disk".to_owned(),
                                            from: Some(format!("{ddesc_d} ({dsize} GB)")),
                                            to: None,
                                        }]);
                                    app.detail.push_intent(AppIntent::OpenConfirm(
                                        req,
                                        PendingMutation::ServerAction {
                                            server_id: srv_id,
                                            body: ServerActionBody::DeleteDisk { disk_id: did }.into(),
                                            label: "Delete Disk".to_owned(),
                                        },
                                    ));
                                },
                            )
                        } else {
                            el()
                        }),
                );
            }
            let sn_add = srv_name.clone();
            card(p)
                .child(text(format!("Attached Block Storage Disks ({})", server.disks.len())).font(type_::LABEL).color(p.text))
                .child(list)
                .child(
                    row()
                        .gap(8.0)
                        .center_y()
                        .flex_wrap()
                        .child(
                            text_input(&s.detail.new_disk_gb_input, mono_style())
                                .key("settings-new-disk-gb")
                                .label("New disk size in GB")
                                .placeholder("20", p.text_dim)
                                .single_line()
                                .w(80.0)
                                .h(28.0)
                                .px(8.0)
                                .radius(radius::SM)
                                .fill(p.surface_alt)
                                .border(1.0, p.border)
                                .color(p.text)
                                .on_edit(|app: &mut AppState| &mut app.detail.new_disk_gb_input),
                        )
                        .child(
                            primary_btn("btn-disk-add", "Attach Disk", p).on_press(
                                move |app: &mut AppState| {
                                    let gb = app
                                        .detail
                                        .new_disk_gb_input
                                        .text
                                        .trim()
                                        .parse::<i32>()
                                        .unwrap_or(10);
                                    if gb < 1 {
                                        return;
                                    }
                                    let req = ConfirmRequest::new("Add Disk", &sn_add)
                                        .profile(app.active_profile_id())
                                        .target(ChangeTarget::server(srv_id, &sn_add))
                                        .summary("Attaches a new, empty secondary disk. It appears as an unformatted block device inside the OS.")
                                        .changes(vec![FieldChange {
                                            label: "New disk".to_owned(),
                                            from: None,
                                            to: Some(format!("{gb} GB")),
                                        }]);
                                    app.detail.push_intent(AppIntent::OpenConfirm(
                                        req,
                                        PendingMutation::ServerAction {
                                            server_id: srv_id,
                                            body: ServerActionBody::AddDisk {
                                                description: None,
                                                size_gigabytes: gb,
                                            }
                                            .into(),
                                            label: "Add Disk".to_owned(),
                                        },
                                    ));
                                },
                            ),
                        ),
                )
        }
        SettingsInnerTab::Advanced => {
            let adv = s.fleet.server_advanced_features.get(&srv_id);
            let avail_slugs: Vec<String> = adv
                .map(|a| {
                    a.advanced_features
                        .iter()
                        .map(|f| f.as_str().to_owned())
                        .collect()
                })
                .unwrap_or_default();
            let shown = visible_features(&avail_slugs, server.image.distribution.as_deref());
            let kernels = s
                .fleet
                .server_kernels
                .get(&srv_id)
                .cloned()
                .unwrap_or_default();
            let cur_mt = server
                .advanced_features
                .machine_type
                .map(|m| format_machine_type(m.as_str()))
                .unwrap_or_else(|| "Default (Automatic)".to_owned());
            let sn_selinux = srv_name.clone();
            let mut k_row = row().w_full().gap(6.0).flex_wrap();
            for k in &kernels {
                let kid = k.id;
                let kname = k.name.clone().unwrap_or_else(|| format!("Kernel #{kid}"));
                let sn_k = srv_name.clone();
                k_row = k_row.child(
                    secondary_btn(format!("btn-kernel-{kid}"), format!("Kernel: {kname}"), p)
                        .on_press(move |app: &mut AppState| {
                            let req = ConfirmRequest::new("Change Kernel", &sn_k)
                                .profile(app.active_profile_id())
                                .target(ChangeTarget::server(srv_id, &sn_k))
                                .summary(format!(
                                    "Changes the boot kernel on {sn_k} to \"{kname}\"."
                                ))
                                .changes(vec![FieldChange {
                                    label: "Kernel".to_owned(),
                                    from: None,
                                    to: Some(kname.clone()),
                                }]);
                            app.detail.push_intent(AppIntent::OpenConfirm(
                                req,
                                PendingMutation::ServerAction {
                                    server_id: srv_id,
                                    body: ServerActionBody::ChangeKernel { kernel: kid }.into(),
                                    label: "Change Kernel".to_owned(),
                                },
                            ));
                        }),
                );
            }
            card(p)
                .child(
                    text("Hypervisor & CPU Features")
                        .font(type_::LABEL)
                        .color(p.text),
                )
                .child(
                    text(format!(
                        "Machine type: {cur_mt} · {} configurable flags",
                        shown.len()
                    ))
                    .font(type_::LABEL)
                    .color(p.text_muted),
                )
                .child(
                    row()
                        .gap(8.0)
                        .flex_wrap()
                        .child(
                            secondary_btn("btn-disable-selinux", "Disable SELinux", p).on_press(
                                move |app: &mut AppState| {
                                    let req = ConfirmRequest::new("Disable SELinux", &sn_selinux)
                                        .profile(app.active_profile_id())
                                        .target(ChangeTarget::server(srv_id, &sn_selinux))
                                        .severity(Severity::Destructive)
                                        .summary(format!("Disables SELinux on {sn_selinux}."));
                                    app.detail.push_intent(AppIntent::OpenConfirm(
                                        req,
                                        PendingMutation::ServerAction {
                                            server_id: srv_id,
                                            body: ServerActionBody::DisableSelinux.into(),
                                            label: "Disable SELinux".to_owned(),
                                        },
                                    ));
                                },
                            ),
                        )
                        .child(k_row),
                )
        }
        SettingsInnerTab::Alerts => {
            let alerts = s
                .fleet
                .server_threshold_alerts
                .get(&srv_id)
                .cloned()
                .unwrap_or_default();
            let core_alerts: Vec<bldesk_core::fleet::threshold_alerts::ThresholdAlert> = alerts
                .iter()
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
                .collect();
            let raised = raised_alerts(&core_alerts);
            let mut banner = el();
            if !raised.is_empty() || s.fleet.has_threshold_alert(srv_id) {
                let txt = if !raised.is_empty() {
                    raised
                        .iter()
                        .map(describe_reached_alert)
                        .collect::<Vec<_>>()
                        .join(" · ")
                } else {
                    "BinaryLane reports a threshold alert on this server.".to_owned()
                };
                banner = el()
                    .key("settings-alert-banner")
                    .role("status")
                    .w_full()
                    .padding(10.0)
                    .radius(radius::SM)
                    .fill(p.warning_soft)
                    .border(1.0, p.warning.alpha(0.5))
                    .child(text(txt).font(type_::LABEL).color(p.warning).wrap());
            }

            let mut rules_col = col().w_full().gap(6.0);
            let mut changed_count = 0usize;
            for a in &alerts {
                let at_key = a.alert_type.as_str().to_owned();
                let edit = s.detail.alert_edits.get(&(srv_id, at_key.clone()));
                let enabled = edit.and_then(|e| e.enabled).unwrap_or(a.enabled);
                let val = edit.and_then(|e| e.value).unwrap_or(a.value);
                if enabled != a.enabled || val != a.value {
                    changed_count += 1;
                }
                let limits = alert_value_limits(&at_key, &a.unit);
                let unit_s = short_unit(&a.unit);
                let at_toggle = at_key.clone();
                let at_minus = at_key.clone();
                let at_plus = at_key.clone();
                let orig_en = a.enabled;
                let orig_val = a.value;
                rules_col = rules_col.child(
                    row()
                        .key(format!("alert-rule-{at_key}"))
                        .w_full()
                        .gap(8.0)
                        .py(4.0)
                        .center_y()
                        .flex_wrap()
                        .child(text(&a.name).w(170.0).font(type_::LABEL).color(p.text))
                        .child(
                            action_btn(
                                format!("alert-en-{at_key}"),
                                if enabled { "On" } else { "Off" },
                                if enabled { p.success } else { p.text_muted },
                                if enabled {
                                    p.success_soft
                                } else {
                                    p.surface_alt
                                },
                                if enabled { p.success } else { p.border },
                                true,
                            )
                            .on_press(move |app: &mut AppState| {
                                let entry = app
                                    .detail
                                    .alert_edits
                                    .entry((srv_id, at_toggle.clone()))
                                    .or_default();
                                let cur = entry.enabled.unwrap_or(orig_en);
                                entry.enabled = Some(!cur);
                            }),
                        )
                        .child(
                            secondary_btn(format!("alert-dec-{at_key}"), "−", p).on_press(
                                move |app: &mut AppState| {
                                    let entry = app
                                        .detail
                                        .alert_edits
                                        .entry((srv_id, at_minus.clone()))
                                        .or_default();
                                    let cur = entry.value.unwrap_or(orig_val);
                                    entry.value = Some((cur - 1).max(limits.min as i32));
                                },
                            ),
                        )
                        .child(
                            text(format!("{val} {unit_s}"))
                                .w(76.0)
                                .font(mono_style())
                                .color(p.text),
                        )
                        .child(
                            secondary_btn(format!("alert-inc-{at_key}"), "+", p).on_press(
                                move |app: &mut AppState| {
                                    let entry = app
                                        .detail
                                        .alert_edits
                                        .entry((srv_id, at_plus.clone()))
                                        .or_default();
                                    let cur = entry.value.unwrap_or(orig_val);
                                    let cap = limits.max.unwrap_or(9999) as i32;
                                    entry.value = Some((cur + 1).min(cap));
                                },
                            ),
                        )
                        .child(
                            text(&a.description)
                                .grow(1.0)
                                .font(type_::LABEL)
                                .color(p.text_muted)
                                .wrap(),
                        ),
                );
            }

            let sn_alerts = srv_name.clone();
            let alerts_snapshot = alerts.clone();
            card(p)
                .child(text("Monitoring & Threshold Alert Rules").font(type_::LABEL).color(p.text))
                .child(banner)
                .child(rules_col)
                .child(
                    row()
                        .gap(10.0)
                        .center_y()
                        .child(
                            action_btn(
                                "btn-alerts-save",
                                "Save Alert Thresholds",
                                rune::Color::WHITE,
                                p.accent,
                                p.accent,
                                changed_count > 0,
                            )
                            .on_press(move |app: &mut AppState| {
                                let mut payload: Vec<ThresholdAlertRequest> = Vec::new();
                                let mut changes: Vec<FieldChange> = Vec::new();
                                for a in &alerts_snapshot {
                                    let key = a.alert_type.as_str().to_owned();
                                    let Some(ed) = app.detail.alert_edits.get(&(srv_id, key)) else {
                                        continue;
                                    };
                                    let en = ed.enabled.unwrap_or(a.enabled);
                                    let val = ed.value.unwrap_or(a.value);
                                    if en == a.enabled && val == a.value {
                                        continue;
                                    }
                                    if let Some(at) = parse_alert_type(a.alert_type.as_str()) {
                                        payload.push(ThresholdAlertRequest {
                                            alert_type: at,
                                            enabled: (en != a.enabled).then_some(en),
                                            value: (val != a.value).then_some(val),
                                        });
                                        changes.push(FieldChange {
                                            label: a.name.clone(),
                                            from: Some(format!(
                                                "{} ({} {})",
                                                if a.enabled { "on" } else { "off" },
                                                a.value,
                                                short_unit(&a.unit)
                                            )),
                                            to: Some(format!(
                                                "{} ({} {})",
                                                if en { "on" } else { "off" },
                                                val,
                                                short_unit(&a.unit)
                                            )),
                                        });
                                    }
                                }
                                if payload.is_empty() {
                                    return;
                                }
                                let req = ConfirmRequest::new("Update Threshold Alerts", &sn_alerts)
                                    .profile(app.active_profile_id())
                                    .target(ChangeTarget::server(srv_id, &sn_alerts))
                                    .summary("Saves the monitoring thresholds BinaryLane alerts on. Only the rules you changed are sent.")
                                    .changes(changes);
                                app.detail.push_intent(AppIntent::OpenConfirm(
                                    req,
                                    PendingMutation::ServerAction {
                                        server_id: srv_id,
                                        body: ServerActionBody::ChangeThresholdAlerts {
                                            threshold_alerts: payload,
                                        }
                                        .into(),
                                        label: "Update Threshold Alerts".to_owned(),
                                    },
                                ));
                            }),
                        )
                        .child(text(if changed_count == 0 {
                            "No changes to save.".to_owned()
                        } else {
                            format!("{changed_count} rule(s) changed. Only the changed rules are sent.")
                        })
                        .font(type_::LABEL)
                        .color(p.text_muted)),
                )
        }
        SettingsInnerTab::Region => {
            let mut btns = row().w_full().gap(6.0).flex_wrap();
            for r in &s.fleet.regions {
                if r.slug == server.region.slug {
                    continue;
                }
                let rslug = r.slug.clone();
                let rname = r.name.clone();
                let from_r = server.region.name.clone();
                let sn = srv_name.clone();
                btns = btns.child(
                    secondary_btn(format!("btn-migrate-{rslug}"), format!("Migrate to {rname}"), p)
                        .on_press(move |app: &mut AppState| {
                            let req = ConfirmRequest::new("Migrate Region", &sn)
                                .profile(app.active_profile_id())
                                .target(ChangeTarget::server(srv_id, &sn))
                                .severity(Severity::Destructive)
                                .summary("Live-migrates storage and networking to the new region. Expect a brief connectivity pause.")
                                .changes(vec![FieldChange {
                                    label: "Region".to_owned(),
                                    from: Some(from_r.clone()),
                                    to: Some(rname.clone()),
                                }]);
                            app.detail.push_intent(AppIntent::OpenConfirm(
                                req,
                                PendingMutation::ServerAction {
                                    server_id: srv_id,
                                    body: ServerActionBody::ChangeRegion {
                                        region: rslug.clone(),
                                    }
                                    .into(),
                                    label: "Migrate Region".to_owned(),
                                },
                            ));
                        }),
                );
            }
            card(p)
                .child(
                    text("Data Center Region Migration")
                        .font(type_::LABEL)
                        .color(p.text),
                )
                .child(
                    text(format!(
                        "Current Region: {} ({})",
                        server.region.name,
                        server.region.slug.to_ascii_uppercase()
                    ))
                    .font(type_::LABEL)
                    .color(p.text_muted),
                )
                .child(btns)
        }
        SettingsInnerTab::Partner => {
            let candidates: Vec<(i64, String)> = s
                .fleet
                .servers
                .iter()
                .filter(|x| x.id != srv_id && x.region.slug == server.region.slug)
                .map(|x| (x.id, x.name.clone()))
                .collect();
            let cur_pid = server.partner_id;
            let mut btns = row().w_full().gap(6.0).flex_wrap();
            let sn_clear = srv_name.clone();
            if cur_pid.is_some() {
                btns = btns.child(
                    secondary_btn("btn-partner-clear", "Clear Partner", p).on_press(
                        move |app: &mut AppState| {
                            let req = ConfirmRequest::new("Change Partner Server", &sn_clear)
                                .profile(app.active_profile_id())
                                .target(ChangeTarget::server(srv_id, &sn_clear))
                                .summary("BinaryLane keeps HA partners on separate physical hypervisors.")
                                .changes(vec![FieldChange {
                                    label: "HA partner".to_owned(),
                                    from: cur_pid.map(|id| format!("#{id}")),
                                    to: None,
                                }]);
                            app.detail.push_intent(AppIntent::OpenConfirm(
                                req,
                                PendingMutation::ServerAction {
                                    server_id: srv_id,
                                    body: ServerActionBody::ChangePartner {
                                        partner_server_id: None,
                                    }
                                    .into(),
                                    label: "Change Partner Server".to_owned(),
                                },
                            ));
                        },
                    ),
                );
            }
            for (cid, cname) in candidates {
                let sn_p = srv_name.clone();
                btns = btns.child(
                    secondary_btn(format!("btn-partner-{cid}"), format!("{cname} (#{cid})"), p)
                        .on_press(move |app: &mut AppState| {
                            let req = ConfirmRequest::new("Change Partner Server", &sn_p)
                                .profile(app.active_profile_id())
                                .target(ChangeTarget::server(srv_id, &sn_p))
                                .summary("BinaryLane keeps HA partners on separate physical hypervisors.")
                                .changes(vec![FieldChange {
                                    label: "HA partner".to_owned(),
                                    from: cur_pid.map(|id| format!("#{id}")),
                                    to: Some(format!("{cname} (#{cid})")),
                                }]);
                            app.detail.push_intent(AppIntent::OpenConfirm(
                                req,
                                PendingMutation::ServerAction {
                                    server_id: srv_id,
                                    body: ServerActionBody::ChangePartner {
                                        partner_server_id: Some(cid),
                                    }
                                    .into(),
                                    label: "Change Partner Server".to_owned(),
                                },
                            ));
                        }),
                );
            }
            card(p)
                .child(text("High Availability Partner Anti-Affinity").font(type_::LABEL).color(p.text))
                .child(
                    text("BinaryLane guarantees that partner servers are hosted on separate physical hardware hosts.")
                        .font(type_::LABEL)
                        .color(p.text_muted),
                )
                .child(btns)
        }
        SettingsInnerTab::Danger => {
            let pw_supported = server.password_change_supported;
            let pw_desc = if pw_supported {
                "Generates a new root/administrator password and emails it to the account address."
            } else {
                "Clears the root/administrator password so a new one can be set at the server's web console. No password is emailed."
            };
            let sn_pw = srv_name.clone();
            let sn_pc = srv_name.clone();
            let sn_rb = srv_name.clone();
            let cur_img = server.image.slug.clone();
            card(p)
                .child(text("Administrative & Recovery Operations").font(type_::LABEL).color(p.text))
                .child(text(pw_desc).font(type_::LABEL).color(p.text_muted))
                .child(
                    row()
                        .gap(8.0)
                        .flex_wrap()
                        .child(
                            secondary_btn("btn-settings-reset-pw", "Reset Password", p).on_press(
                                move |app: &mut AppState| {
                                    let req = ConfirmRequest::new("Reset Root/Admin Password", &sn_pw)
                                        .profile(app.active_profile_id())
                                        .target(ChangeTarget::server(srv_id, &sn_pw))
                                        .severity(Severity::Destructive)
                                        .summary(pw_desc);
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
                        )
                        .child(
                            danger_btn("btn-settings-power-cycle", "Force Power Cycle", p).on_press(
                                move |app: &mut AppState| {
                                    let req = ConfirmRequest::new("Hard Power Cycle", &sn_pc)
                                        .profile(app.active_profile_id())
                                        .target(ChangeTarget::server(srv_id, &sn_pc))
                                        .severity(Severity::Destructive)
                                        .summary("Cuts power at the hypervisor and starts the server again. Equivalent to pulling the plug: anything unsaved in the guest is lost.");
                                    app.detail.push_intent(AppIntent::OpenConfirm(
                                        req,
                                        PendingMutation::ServerAction {
                                            server_id: srv_id,
                                            body: ServerActionBody::PowerCycle.into(),
                                            label: "Hard Power Cycle".to_owned(),
                                        },
                                    ));
                                },
                            ),
                        ),
                )
                .child(
                    row()
                        .gap(8.0)
                        .center_y()
                        .flex_wrap()
                        .child(
                            text_input(&s.detail.rebuild_image_input, mono_style())
                                .key("settings-rebuild-image")
                                .label("Image slug")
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
                            danger_btn("btn-settings-rebuild", "Rebuild Operating System", p)
                                .on_press(move |app: &mut AppState| {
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
                                }),
                        ),
                )
        }
    };

    col()
        .key("detail-settings")
        .w_full()
        .gap(12.0)
        .child(sub_nav)
        .child(body)
}

fn parse_alert_type(slug: &str) -> Option<ThresholdAlertType> {
    serde_json::from_value(serde_json::Value::String(slug.to_owned())).ok()
}

pub fn alert_pill_badge(label: impl Into<String>, p: &ThemePalette) -> El {
    badge(label, p.warning, p.warning_soft)
}
