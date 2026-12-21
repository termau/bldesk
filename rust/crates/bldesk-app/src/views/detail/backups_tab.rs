//! Server Detail: Backups sub-tab (`BackupManager.tsx`).
//!
//! Uses `bldesk_core::backups` for slot availability, replacement warnings, backup schedule
//! diffs, and import URL validation. All mutations go through `AppIntent::OpenConfirm(...)`,
//! and Restore requires `Severity::Irreversible` typed target-name confirmation!

use bldesk_core::api::schema::{
    BackupReplacementStrategy, BackupSlot, IntOrString, Server, ServerActionBody, TakeBackupParams,
    UploadImageRequest,
};
use bldesk_core::backups::import::import_source;
use bldesk_core::backups::schedule::{
    ScheduleField, format_day_of_month, format_hour, format_weekday, schedule_fields,
};
use bldesk_core::backups::slots::{
    BackupRetention, TEMPORARY_BACKUP_TERMS, available_backup_slots,
};
use bldesk_core::confirm::{ChangeTarget, ConfirmRequest, FieldChange, Severity};
use rune::tok::{Family, TextStyle, radius, type_};
use rune::{Cx, El, col, el, row, text, text_input};

fn mono_style() -> TextStyle {
    TextStyle::new(11.5, 400.0).family(Family::SystemMono)
}

use crate::icons::{UiIcon, ui_icon};
use crate::state::{AppIntent, AppState, PendingMutation};
use crate::theme::{
    ThemePalette, badge, card, danger_btn, font, primary_btn, secondary_btn, status_pill,
};

pub fn view_backups(s: &AppState, server: &Server, p: &ThemePalette, _cx: &mut Cx<AppState>) -> El {
    let srv_id = server.id;
    let srv_name = server.name.clone();
    let backups = s
        .fleet
        .server_backups
        .get(&srv_id)
        .cloned()
        .unwrap_or_default();

    let retention = server
        .selected_size_options
        .as_ref()
        .map(|o| BackupRetention {
            daily_backups: Some(o.daily_backups.max(0) as u64),
            weekly_backups: Some(o.weekly_backups.max(0) as u64),
            monthly_backups: Some(o.monthly_backups.max(0) as u64),
        });
    let slots = available_backup_slots(retention.as_ref());
    let daily_count = server
        .selected_size_options
        .as_ref()
        .map(|o| o.daily_backups)
        .unwrap_or(0);
    let auto_enabled = daily_count > 0;
    let shown_sched = schedule_fields(retention.as_ref());

    // 1. Automated Daily Backups banner matching backups-light.png
    let sn_auto = srv_name.clone();
    let auto_card = card(p).child(
        row()
            .w_full()
            .justify_between()
            .center_y()
            .flex_wrap()
            .gap(12.0)
            .child(
                el().size(36.0, 36.0)
                    .radius(18.0)
                    .fill(p.info_soft)
                    .border(1.0, p.info_border)
                    .center()
                    .shrink()
                    .child(ui_icon(UiIcon::History, 16.0, p.link)),
            )
            .child(
                col()
                    .grow(1.0)
                    .gap(2.0)
                    .child(
                        row()
                            .gap(8.0)
                            .center_y()
                            .child(text("Automated Daily Backups").font(font::CARD_TITLE).color(p.text))
                            .child(if auto_enabled {
                                status_pill("Enabled", p.success, p.success_soft, p.success_border)
                            } else {
                                status_pill("Disabled", p.warning, p.warning_soft, p.warning_border)
                            }),
                    )
                    .child(
                        text(if auto_enabled {
                            "BinaryLane takes automated daily backups on the schedule below."
                        } else {
                            "Automated backups are currently turned off. Enabling keeps two daily backups."
                        })
                        .font(font::SMALL)
                        .color(p.text_muted),
                    ),
            )
            .child(
                secondary_btn(
                    "btn-backup-auto-toggle",
                    if auto_enabled {
                        "Remove Daily Backups"
                    } else {
                        "Enable Daily Backups"
                    },
                    p,
                )
                .on_press(move |app: &mut AppState| {
                    let enable = !auto_enabled;
                    let req = ConfirmRequest::new(
                        if enable {
                            "Enable automated backups"
                        } else {
                            "Remove daily backups"
                        },
                        &sn_auto,
                    )
                    .profile(app.active_profile_id())
                    .target(ChangeTarget::server(srv_id, &sn_auto))
                    .severity(if enable {
                        Severity::Normal
                    } else {
                        Severity::Destructive
                    })
                    .summary(if enable {
                        "BinaryLane takes daily backups on the server's schedule."
                    } else {
                        "Removes the server's daily backups, including any taken into a daily slot."
                    })
                    .changes(vec![FieldChange {
                        label: "Automated backups".to_owned(),
                        from: Some(if enable { "off" } else { "on" }.to_owned()),
                        to: Some(if enable { "on" } else { "off" }.to_owned()),
                    }]);
                    let body = if enable {
                        ServerActionBody::EnableBackups
                    } else {
                        ServerActionBody::DisableBackups
                    };
                    app.detail.push_intent(AppIntent::OpenConfirm(
                        req,
                        PendingMutation::ServerAction {
                            server_id: srv_id,
                            body: body.into(),
                            label: if enable {
                                "Enable Daily Backups"
                            } else {
                                "Remove Daily Backups"
                            }
                            .to_owned(),
                        },
                    ));
                }),
            ),
    );

    // 2. Take Backup panel (slot & replacement selector + explicit replacement warning)
    let mut slot_btns = row().w_full().gap(6.0).flex_wrap();
    for sl in &slots {
        let sl_name = sl.as_str().to_owned();
        let active = s.detail.backup_slot_choice == sl_name;
        slot_btns = slot_btns.child(
            crate::theme::action_btn(
                format!("bk-slot-{sl_name}"),
                sl.label(),
                if active { p.accent } else { p.text_muted },
                if active { p.accent_soft } else { p.surface_alt },
                if active { p.accent } else { p.border },
                true,
            )
            .on_press(move |app: &mut AppState| {
                app.detail.backup_slot_choice = sl_name.clone();
            }),
        );
    }
    for bk in &backups {
        let rid = format!("replace:{}", bk.id);
        let active = s.detail.backup_slot_choice == rid;
        let lbl = format!("Replace #{}", bk.id);
        slot_btns = slot_btns.child(
            crate::theme::action_btn(
                format!("bk-slot-rep-{}", bk.id),
                lbl,
                if active { p.danger } else { p.text_muted },
                if active { p.danger_soft } else { p.surface_alt },
                if active { p.danger } else { p.border },
                true,
            )
            .on_press(move |app: &mut AppState| {
                app.detail.backup_slot_choice = rid.clone();
            }),
        );
    }
    let is_replacing = s.detail.backup_slot_choice.starts_with("replace:");
    let sn_take = srv_name.clone();
    let take_card = card(p)
        .child(text("Take Backup").font(type_::LABEL).color(p.text))
        .child(slot_btns)
        .child(
            text(if is_replacing {
                "Warning: The chosen backup will be replaced and will no longer be available."
            } else {
                TEMPORARY_BACKUP_TERMS
            })
            .font(type_::LABEL)
            .color(if is_replacing { p.warning } else { p.text_muted })
            .wrap(),
        )
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .flex_wrap()
                .child(
                    text_input(&s.detail.backup_label_input, type_::BODY)
                        .key("bk-label-input")
                        .label("Optional backup label")
                        .placeholder("pre-upgrade", p.text_dim)
                        .single_line()
                        .w(220.0)
                        .h(28.0)
                        .px(8.0)
                        .radius(radius::SM)
                        .fill(p.surface_alt)
                        .border(1.0, p.border)
                        .color(p.text)
                        .on_edit(|app: &mut AppState| &mut app.detail.backup_label_input),
                )
                .child(
                    primary_btn("btn-bk-take", "Take Backup", p).on_press(move |app: &mut AppState| {
                        let choice = app.detail.backup_slot_choice.clone();
                        let label = (!app.detail.backup_label_input.text.trim().is_empty())
                            .then(|| app.detail.backup_label_input.text.trim().to_owned());
                        let (strategy, btype, replace_id, sev, summary) =
                            if let Some(id_s) = choice.strip_prefix("replace:") {
                                let rid = id_s.parse::<i64>().ok();
                                (
                                    BackupReplacementStrategy::Specified,
                                    None,
                                    rid,
                                    Severity::Destructive,
                                    format!("This backup replaces backup #{}. The replaced backup will no longer be available.", id_s),
                                )
                            } else {
                                let bt = match choice.as_str() {
                                    "daily" => BackupSlot::Daily,
                                    "weekly" => BackupSlot::Weekly,
                                    "monthly" => BackupSlot::Monthly,
                                    _ => BackupSlot::Temporary,
                                };
                                (
                                    BackupReplacementStrategy::Oldest,
                                    Some(bt),
                                    None,
                                    Severity::Normal,
                                    format!("Take a new {choice} backup of {sn_take}."),
                                )
                            };
                        let req = ConfirmRequest::new("Take Backup", &sn_take)
                            .profile(app.active_profile_id())
                            .target(ChangeTarget::server(srv_id, &sn_take))
                            .severity(sev)
                            .summary(summary)
                            .changes(if let Some(l) = &label {
                                vec![FieldChange {
                                    label: "Label".to_owned(),
                                    from: None,
                                    to: Some(l.clone()),
                                }]
                            } else {
                                vec![]
                            });
                        app.detail.push_intent(AppIntent::OpenConfirm(
                            req,
                            PendingMutation::TakeBackup {
                                server_id: srv_id,
                                params: TakeBackupParams {
                                    label,
                                    backup_type: btype,
                                    replacement_strategy: Some(strategy),
                                    backup_id_to_replace: replace_id,
                                },
                            },
                        ));
                    }),
                ),
        );

    // 3. Backup Schedule & Offsite Location editor
    let bs = server.backup_settings.clone();
    let sn_sched = srv_name.clone();
    let sn_offsite = srv_name.clone();
    let sn_copies = srv_name.clone();
    let manage_copies = bs
        .offsite_backup_settings
        .as_ref()
        .and_then(|o| o.manage_offsite_copies)
        .unwrap_or(false);
    let current_offsite_loc = bs
        .offsite_backup_settings
        .as_ref()
        .and_then(|o| o.offsite_backup_location.clone());
    let sched_card = card(p)
        .child(text("Backup Schedule & Offsite Location").font(type_::LABEL).color(p.text))
        .child(
            text(format!(
                "Current: {} ({})",
                format_hour(bs.backup_hour_of_day.into()),
                if shown_sched.contains(&ScheduleField::DayOfWeek) {
                    format_weekday(bs.backup_day_of_week.into())
                } else if shown_sched.contains(&ScheduleField::DayOfMonth) {
                    format_day_of_month(bs.backup_day_of_month.into())
                } else {
                    "Australia/Sydney time, approximate".to_owned()
                }
            ))
            .font(type_::LABEL)
            .color(p.text_muted),
        )
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .flex_wrap()
                .child(
                    text_input(&s.detail.backup_hour_input, mono_style())
                        .key("bk-hour-input")
                        .label("Hour of day (0-23)")
                        .placeholder("3", p.text_dim)
                        .single_line()
                        .w(68.0)
                        .h(28.0)
                        .px(8.0)
                        .radius(radius::SM)
                        .fill(p.surface_alt)
                        .border(1.0, p.border)
                        .color(p.text)
                        .on_edit(|app: &mut AppState| &mut app.detail.backup_hour_input),
                )
                .child(
                    secondary_btn("btn-bk-sched-save", "Change Schedule", p).on_press(
                        move |app: &mut AppState| {
                            let Ok(hour) = app.detail.backup_hour_input.text.trim().parse::<i32>() else {
                                return;
                            };
                            if !(0..=23).contains(&hour) {
                                return;
                            }
                            let req = ConfirmRequest::new("Change backup schedule", &sn_sched)
                                .profile(app.active_profile_id())
                                .target(ChangeTarget::server(srv_id, &sn_sched))
                                .summary("Changes when BinaryLane runs this server's scheduled backups (Australia/Sydney time, approximate).")
                                .changes(vec![FieldChange {
                                    label: "Hour of the day".to_owned(),
                                    from: Some(format_hour(bs.backup_hour_of_day.into())),
                                    to: Some(format_hour(hour.into())),
                                }]);
                            app.detail.push_intent(AppIntent::OpenConfirm(
                                req,
                                PendingMutation::ServerAction {
                                    server_id: srv_id,
                                    body: ServerActionBody::ChangeBackupSchedule {
                                        backup_hour_of_day: Some(hour),
                                        backup_day_of_week: None,
                                        backup_day_of_month: None,
                                    }
                                    .into(),
                                    label: "Change Backup Schedule".to_owned(),
                                },
                            ));
                        },
                    ),
                )
                .child(
                    text_input(&s.detail.offsite_location_input, mono_style())
                        .key("bk-offsite-input")
                        .label("Offsite S3 bucket (empty = internal)")
                        .placeholder("internal offsite", p.text_dim)
                        .single_line()
                        .w(200.0)
                        .h(28.0)
                        .px(8.0)
                        .radius(radius::SM)
                        .fill(p.surface_alt)
                        .border(1.0, p.border)
                        .color(p.text)
                        .on_edit(|app: &mut AppState| &mut app.detail.offsite_location_input),
                )
                .child(
                    secondary_btn("btn-bk-offsite-save", "Save Offsite Location", p).on_press(
                        move |app: &mut AppState| {
                            let val = app.detail.offsite_location_input.text.trim().to_owned();
                            let next = (!val.is_empty()).then_some(val);
                            let req = ConfirmRequest::new("Change offsite backup location", &sn_offsite)
                                .profile(app.active_profile_id())
                                .target(ChangeTarget::server(srv_id, &sn_offsite))
                                .summary("Updates the offsite backup destination (leave empty for BinaryLane's internal offsite location).")
                                .changes(vec![FieldChange {
                                    label: "Offsite location".to_owned(),
                                    from: current_offsite_loc.clone(),
                                    to: next.clone().or_else(|| Some("Internal".to_owned())),
                                }]);
                            app.detail.push_intent(AppIntent::OpenConfirm(
                                req,
                                PendingMutation::ServerAction {
                                    server_id: srv_id,
                                    body: ServerActionBody::ChangeOffsiteBackupLocation {
                                        offsite_backup_location: next,
                                    }
                                    .into(),
                                    label: "Change Offsite Backup Location".to_owned(),
                                },
                            ));
                        },
                    ),
                )
                .child(
                    secondary_btn(
                        "btn-bk-offsite-copies",
                        if manage_copies {
                            "Manage Copies: On"
                        } else {
                            "Manage Copies: Off"
                        },
                        p,
                    )
                    .on_press(move |app: &mut AppState| {
                        let next = !manage_copies;
                        let req = ConfirmRequest::new("Change offsite backup copy management", &sn_copies)
                            .profile(app.active_profile_id())
                            .target(ChangeTarget::server(srv_id, &sn_copies))
                            .summary("Controls whether old offsite backups are automatically pruned from a custom S3 bucket.")
                            .changes(vec![FieldChange {
                                label: "Manage offsite copies".to_owned(),
                                from: Some(if manage_copies { "on" } else { "off" }.to_owned()),
                                to: Some(if next { "on" } else { "off" }.to_owned()),
                            }]);
                        app.detail.push_intent(AppIntent::OpenConfirm(
                            req,
                            PendingMutation::ServerAction {
                                server_id: srv_id,
                                body: ServerActionBody::ChangeManageOffsiteBackupCopies {
                                    manage_offsite_backup_copies: next,
                                }
                                .into(),
                                label: "Change Manage Offsite Copies".to_owned(),
                            },
                        ));
                    }),
                ),
        );

    // 4. Backup Disk Images list (Attach / Detach / Download / Restore Irreversible)
    let sn_detach = srv_name.clone();
    let mut list_card = card(p).child(
        row()
            .w_full()
            .justify_between()
            .center_y()
            .child(
                text(format!("Available Disk Images ({})", backups.len()))
                    .font(type_::LABEL)
                    .color(p.text),
            )
            .child(
                secondary_btn("btn-bk-detach", "Detach Secondary Backup Disk", p).on_press(
                    move |app: &mut AppState| {
                        let req = ConfirmRequest::new("Detach Secondary Drive", &sn_detach)
                            .profile(app.active_profile_id())
                            .target(ChangeTarget::server(srv_id, &sn_detach))
                            .summary("Unmount the secondary backup drive.");
                        app.detail.push_intent(AppIntent::OpenConfirm(
                            req,
                            PendingMutation::ServerAction {
                                server_id: srv_id,
                                body: ServerActionBody::DetachBackup.into(),
                                label: "Detach Secondary Drive".to_owned(),
                            },
                        ));
                    },
                ),
            ),
    );
    if backups.is_empty() {
        list_card = list_card.child(
            text("No Backups Found — take a backup before making configuration changes.")
                .font(type_::LABEL)
                .color(p.text_muted),
        );
    } else {
        for bk in &backups {
            let bid = bk.id;
            let bname = bk.name.clone();
            let bname_a = bname.clone();
            let bname_d = bname.clone();
            let sn_a = srv_name.clone();
            let sn_r = srv_name.clone();
            list_card = list_card.child(
                row()
                    .w_full()
                    .gap(10.0)
                    .py(8.0)
                    .center_y()
                    .flex_wrap()
                    .border_sides([0.0, 0.0, 1.0, 0.0], p.border_subtle)
                    .child(
                        col()
                            .grow(1.0)
                            .min_w(160.0)
                            .gap(1.0)
                            .child(
                                text(bname.clone())
                                    .font(rune::tok::TextStyle::new(12.5, 600.0))
                                    .color(p.link),
                            )
                            .child(
                                text(format!("#{bid}"))
                                    .font(mono_style())
                                    .color(p.text_dim),
                            ),
                    )
                    .child(
                        status_pill(
                            format!("{} GB", bk.min_disk_size),
                            p.text_muted,
                            p.surface_alt,
                            p.border_subtle,
                        ),
                    )
                    .child(status_pill("BACKUP", p.info, p.info_soft, p.info_border))
                    .child(
                        secondary_btn(format!("btn-bk-dl-{bid}"), "Download", p).on_press(
                            move |app: &mut AppState| {
                                app.detail.push_intent(AppIntent::StatusToast(format!(
                                    "Requesting download link for \"{bname_d}\" (#{bid})"
                                )));
                            },
                        ),
                    )
                    .child(
                        secondary_btn(format!("btn-bk-attach-{bid}"), "Attach", p).on_press(
                            move |app: &mut AppState| {
                                let req = ConfirmRequest::new(format!("Attach \"{bname_a}\""), &sn_a)
                                    .profile(app.active_profile_id())
                                    .target(ChangeTarget::server(srv_id, &sn_a))
                                    .summary("Mount the image as a read-only secondary drive.");
                                app.detail.push_intent(AppIntent::OpenConfirm(
                                    req,
                                    PendingMutation::ServerAction {
                                        server_id: srv_id,
                                        body: ServerActionBody::AttachBackup { image: bid }.into(),
                                        label: format!("Attach \"{bname_a}\""),
                                    },
                                ));
                            },
                        ),
                    )
                    .child(
                        danger_btn(format!("btn-bk-restore-{bid}"), "Restore", p).on_press(
                            move |app: &mut AppState| {
                                let req = ConfirmRequest::new("Restore from backup", &sn_r)
                                    .profile(app.active_profile_id())
                                    .target(ChangeTarget::server(srv_id, &sn_r))
                                    .severity(Severity::Irreversible)
                                    .summary(format!(
                                        "Overwrites the server's current disk with image \"{bname}\" (#{bid}). Everything written since that image was taken is lost."
                                    ))
                                    .notes(vec![
                                        "Take a backup first if the current state might be needed again.".to_owned(),
                                    ])
                                    .changes(vec![FieldChange {
                                        label: "Disk contents".to_owned(),
                                        from: Some("current".to_owned()),
                                        to: Some(format!("{bname} (#{bid})")),
                                    }]);
                                app.detail.push_intent(AppIntent::OpenConfirm(
                                    req,
                                    PendingMutation::ServerAction {
                                        server_id: srv_id,
                                        body: ServerActionBody::Restore {
                                            image: IntOrString::Int(bid),
                                        }
                                        .into(),
                                        label: format!("Restore from \"{bname}\""),
                                    },
                                ));
                            },
                        ),
                    ),
            );
        }
    }

    // 5. Upload / Import Backup URL Check
    let import_url = s.detail.import_url_input.text.trim();
    let import_check = if import_url.is_empty() {
        None
    } else {
        Some(import_source(import_url))
    };
    let sn_imp = srv_name.clone();
    let import_card = card(p)
        .child(text("Import Image URL").font(type_::LABEL).color(p.text))
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .flex_wrap()
                .child(
                    text_input(&s.detail.import_url_input, mono_style())
                        .key("bk-import-url")
                        .label("Backup image URL")
                        .placeholder("https://example.test/image.qcow2.gz", p.text_dim)
                        .single_line()
                        .grow(1.0)
                        .min_w(220.0)
                        .h(28.0)
                        .px(8.0)
                        .radius(radius::SM)
                        .fill(p.surface_alt)
                        .border(1.0, p.border)
                        .color(p.text)
                        .on_edit(|app: &mut AppState| &mut app.detail.import_url_input),
                )
                .child(secondary_btn("btn-bk-import", "Import Image", p).on_press(
                    move |app: &mut AppState| {
                        let url = app.detail.import_url_input.text.trim().to_owned();
                        if import_source(&url).is_err() {
                            return;
                        }
                        let req = ConfirmRequest::new("Import Backup Image", &sn_imp)
                            .profile(app.active_profile_id())
                            .target(ChangeTarget::server(srv_id, &sn_imp))
                            .summary(format!(
                                "Upload image from {url} into {sn_imp}'s backup slots."
                            ));
                        app.detail.push_intent(AppIntent::OpenConfirm(
                            req,
                            PendingMutation::UploadBackup {
                                server_id: srv_id,
                                body: UploadImageRequest {
                                    url,
                                    backup_type: Some(BackupSlot::Temporary),
                                    replacement_strategy: BackupReplacementStrategy::None,
                                    backup_id_to_replace: None,
                                    label: None,
                                },
                            },
                        ));
                    },
                )),
        )
        .child(match import_check {
            Some(Ok(parsed)) => badge(
                format!("Valid source ({})", parsed.origin_and_path),
                p.success,
                p.success_soft,
            ),
            Some(Err(err)) => badge(err, p.danger, p.danger_soft),
            None => el(),
        });

    col()
        .key("detail-backups")
        .w_full()
        .gap(12.0)
        .child(auto_card)
        .child(take_card)
        .child(sched_card)
        .child(list_card)
        .child(import_card)
}
