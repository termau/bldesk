//! Server Detail: Change Plan sub-tab (`ChangePlanPanel.tsx`).
//!
//! Computes ALL prices strictly via `bldesk_core::pricing` (ZERO hardcoded real prices!).
//! Missing `price_monthly` returns `None` / `—` (never `$0`).
//! Releasing addresses or reinstalling onto another OS escalates confirmation to
//! `Severity::Irreversible` with typed target-name confirmation!

use bldesk_core::api::schema::{
    BackupReplacementStrategy, BackupSlot, ChangeImage, ChangeSizeOptionsRequest, IntOrString,
    NetworkType, Server, ServerActionBody, Size, TakeBackup,
};
use bldesk_core::confirm::{ChangeTarget, ConfirmRequest, FieldChange, Severity};
use bldesk_core::pricing::plan_radio_name::plan_radio_name;
use bldesk_core::pricing::server_pricing::{
    ConfiguredCostInput, ImageLike, SizeLike, SizeOptionsLike, SizeTypeLike, TaxCodeLike,
    billing_total, configured_cost, default_disk, plan_monthly_price, tax_basis,
    transfer_for_resize,
};
use rune::tok::{Family, TextStyle, radius, type_};
use rune::{Cx, El, col, el, row, text};

use crate::state::{AppIntent, AppState, PendingMutation};
use crate::theme::{ThemePalette, action_btn, badge, card, pill, primary_btn, secondary_btn};

fn mono_style() -> TextStyle {
    TextStyle::new(11.5, 400.0).family(Family::SystemMono)
}

pub fn size_to_like(s: &Size) -> SizeLike {
    SizeLike {
        slug: s.slug.clone(),
        vcpus: s.vcpus.max(0) as u64,
        vcpu_units: (!s.vcpu_units.is_empty()).then(|| s.vcpu_units.clone()),
        memory: s.memory.max(0) as u64,
        disk: s.disk.max(0) as u64,
        transfer: s.transfer,
        price_monthly: Some(s.price_monthly),
        available: Some(s.available),
        regions: Some(s.regions.clone()),
        regions_out_of_stock: s.regions_out_of_stock.clone(),
        cpu_description: s.cpu_description.clone(),
        storage_description: s.storage_description.clone(),
        size_type: Some(SizeTypeLike {
            slug: Some(s.size_type.slug.clone()),
            name: Some(s.size_type.name.clone()),
        }),
        options: Some(SizeOptionsLike {
            disk_min: Some(s.options.disk_min.max(0) as u64),
            disk_max: Some(s.options.disk_max.max(0) as u64),
            disk_cost_per_additional_gigabyte: Some(s.options.disk_cost_per_additional_gigabyte),
            memory_max: Some(s.options.memory_max.max(0) as u64),
            memory_cost_per_additional_megabyte: Some(
                s.options.memory_cost_per_additional_megabyte,
            ),
            ipv4_addresses_cost_per_address: Some(s.options.ipv4_addresses_cost_per_address),
            backups_cost_per_backup_per_gigabyte: Some(
                s.options.backups_cost_per_backup_per_gigabyte,
            ),
            daily_backups: Some(s.options.daily_backups.max(0) as u64),
            ..SizeOptionsLike::default()
        }),
    }
}

pub fn image_to_like(img: &bldesk_core::api::schema::Image) -> ImageLike {
    let sur = img.distribution_surcharges.as_ref().map(|sc| {
        bldesk_core::pricing::server_pricing::DistributionSurcharges {
            surcharge_base_cost: sc.surcharge_base_cost,
            surcharge_per_memory_megabyte: sc.surcharge_per_memory_megabyte,
            surcharge_per_memory_max_megabytes: sc
                .surcharge_per_memory_max_megabytes
                .map(f64::from),
            surcharge_per_vcpu: sc.surcharge_per_vcpu,
            surcharge_min_vcpu: sc.surcharge_min_vcpu.map(f64::from),
        }
    });
    ImageLike {
        slug: img.slug.clone(),
        distribution: img.distribution.clone(),
        min_disk_size: Some(img.min_disk_size.max(0) as u64),
        min_memory_megabytes: img.min_memory_megabytes.map(|m| m.max(0) as u64),
        regions: Some(img.regions.clone()),
        distribution_surcharges: sur,
    }
}

pub fn tax_code_like(s: &AppState) -> Option<TaxCodeLike> {
    s.fleet.account.as_ref().map(|a| TaxCodeLike {
        name: Some(a.tax_code.name.clone()),
        tax_type: Some(a.tax_code.r#type.as_str().to_owned()),
        fixed_percent: a.tax_code.fixed_percent,
    })
}

pub fn view_change_plan(
    s: &AppState,
    server: &Server,
    p: &ThemePalette,
    _cx: &mut Cx<AppState>,
) -> El {
    let srv_id = server.id;
    let srv_name = server.name.clone();
    let keep_image = s.detail.plan_keep_image;
    let picked_image_slug = if keep_image {
        None
    } else {
        s.detail.plan_new_image_slug.clone()
    };

    let target_img_like = picked_image_slug
        .as_deref()
        .and_then(|slug| {
            s.fleet
                .images
                .iter()
                .find(|i| i.slug.as_deref() == Some(slug))
                .map(image_to_like)
        })
        .unwrap_or_else(|| image_to_like(&server.image));

    let chosen_slug = s
        .detail
        .plan_selected_slug
        .clone()
        .unwrap_or_else(|| server.size_slug.clone());
    let selected_size = s
        .fleet
        .sizes
        .iter()
        .find(|z| z.slug == chosen_slug)
        .unwrap_or(&server.size);
    let selected_like = size_to_like(selected_size);
    let current_like = size_to_like(&server.size);

    let public_ips: Vec<String> = server
        .networks
        .v4
        .iter()
        .filter(|n| n.r#type == NetworkType::Public)
        .map(|n| n.ip_address.clone())
        .collect();
    let secondary_ips: Vec<String> = public_ips.iter().skip(1).cloned().collect();

    let cur_opts = server.selected_size_options.as_ref();
    let cur_ip_count = cur_opts
        .map(|o| o.ipv4_addresses.max(0) as u64)
        .unwrap_or(public_ips.len() as u64);
    let ip_count = s.detail.plan_ip_count.unwrap_or(cur_ip_count);
    let daily_bk = s
        .detail
        .plan_daily_backups
        .unwrap_or_else(|| cur_opts.map(|o| o.daily_backups.max(0) as u64).unwrap_or(0));
    let weekly_bk = s.detail.plan_weekly_backups.unwrap_or_else(|| {
        cur_opts
            .map(|o| o.weekly_backups.max(0) as u64)
            .unwrap_or(0)
    });
    let monthly_bk = s.detail.plan_monthly_backups.unwrap_or_else(|| {
        cur_opts
            .map(|o| o.monthly_backups.max(0) as u64)
            .unwrap_or(0)
    });
    let offsite_bk = s
        .detail
        .plan_offsite_backups
        .unwrap_or_else(|| cur_opts.map(|o| o.offsite_backups).unwrap_or(false));
    let mem_mb = selected_like.memory;
    let disk_gb = default_disk(&selected_like);
    let size_changed = selected_like.slug != server.size_slug;
    let transfer_tb =
        transfer_for_resize(&selected_like, cur_opts.map(|o| o.transfer), size_changed);

    let tc = tax_code_like(s);
    let new_cost = configured_cost(&ConfiguredCostInput {
        size: &selected_like,
        image: Some(&target_img_like),
        memory_mb: mem_mb,
        disk_gb,
        ip_count,
        daily_backups: daily_bk,
        weekly_backups: weekly_bk,
        monthly_backups: monthly_bk,
        offsite_backups: offsite_bk,
        transfer_tb: Some(transfer_tb),
        licences_monthly: 0.0,
    });
    let old_img_like = image_to_like(&server.image);
    let old_cost = configured_cost(&ConfiguredCostInput {
        size: &current_like,
        image: Some(&old_img_like),
        memory_mb: server.memory.max(0) as u64,
        disk_gb: server.disk.max(0) as u64,
        ip_count: cur_ip_count,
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

    let total_label = match &new_cost {
        Some(nc) => {
            let bt = billing_total(nc.total, tc.as_ref());
            let note = if bt.note.is_empty() {
                "before tax"
            } else {
                bt.note.as_str()
            };
            format!("${:.2}/month ({note})", bt.total)
        }
        None => "— (pricing unavailable)".to_owned(),
    };
    let delta_label = match (&old_cost, &new_cost) {
        (Some(oc), Some(nc)) => {
            let ob = billing_total(oc.total, tc.as_ref()).total;
            let nb = billing_total(nc.total, tc.as_ref()).total;
            let d = nb - ob;
            let basis = tax_basis(tc.as_ref());
            format!(
                "{}${:.2}/month {}",
                if d < 0.0 { "-" } else { "+" },
                d.abs(),
                if basis.is_empty() {
                    "before tax"
                } else {
                    &basis
                }
            )
        }
        _ => "—".to_owned(),
    };

    let current_img_label = server
        .image
        .full_name
        .as_deref()
        .unwrap_or(&server.image.name)
        .to_owned();

    // Keep / reinstall OS toggle
    let os_card = card(p)
        .child(
            row()
                .gap(8.0)
                .center_y()
                .child(
                    action_btn(
                        "plan-keep-os",
                        if keep_image {
                            format!("☑ Continue using {current_img_label}")
                        } else {
                            format!("☐ Continue using {current_img_label}")
                        },
                        p.text,
                        p.surface_alt,
                        p.border,
                        true,
                    )
                    .on_press(|app: &mut AppState| {
                        app.detail.plan_keep_image = !app.detail.plan_keep_image;
                        if app.detail.plan_keep_image {
                            app.detail.plan_new_image_slug = None;
                        }
                    }),
                ),
        )
        .child(if !keep_image {
            let mut img_row = row().w_full().gap(6.0).flex_wrap();
            for img in &s.fleet.images {
                if let Some(slug) = &img.slug {
                    let sl = slug.clone();
                    let active = s.detail.plan_new_image_slug.as_deref() == Some(slug.as_str());
                    img_row = img_row.child(
                        action_btn(
                            format!("plan-img-{slug}"),
                            &img.name,
                            if active { p.danger } else { p.text_muted },
                            if active { p.danger_soft } else { p.surface_alt },
                            if active { p.danger } else { p.border },
                            true,
                        )
                        .on_press(move |app: &mut AppState| {
                            app.detail.plan_new_image_slug = Some(sl.clone());
                        }),
                    );
                }
            }
            col()
                .gap(6.0)
                .child(img_row)
                .child(badge(
                    "Installing a different operating system destroys the server's disks and everything on them.",
                    p.danger,
                    p.danger_soft,
                ))
        } else {
            el()
        });

    // Plan radio table (named by figures via `plan_radio_name`)
    let mut plan_rows = col().w_full().gap(4.0);
    for z in &s.fleet.sizes {
        let zl = size_to_like(z);
        let is_sel = z.slug == selected_like.slug;
        let is_cur = z.slug == server.size_slug;
        let d_gb = default_disk(&zl);
        let price_opt = plan_monthly_price(&zl, Some(&target_img_like), zl.memory, d_gb);
        let radio_lbl = plan_radio_name(
            zl.vcpus,
            zl.vcpu_units.as_deref(),
            zl.transfer,
            zl.memory,
            d_gb,
            price_opt,
        );
        let price_txt = price_opt
            .map(|v| format!("${v:.2}"))
            .unwrap_or_else(|| "—".to_owned());
        let zslug = z.slug.clone();
        plan_rows = plan_rows.child(
            row()
                .key(format!("plan-row-{}", z.slug))
                .role("radio")
                .label(radio_lbl)
                .w_full()
                .px(10.0)
                .py(7.0)
                .gap(10.0)
                .center_y()
                .radius(radius::SM)
                .fill(if is_sel { p.accent_soft } else { p.surface_alt })
                .border(1.0, if is_sel { p.accent } else { p.border_subtle })
                .cursor(rune::Cursor::Pointer)
                .on_press(move |app: &mut AppState| {
                    app.detail.plan_selected_slug = Some(zslug.clone());
                })
                .child(text(if is_sel { "●" } else { "○" }).color(if is_sel {
                    p.accent
                } else {
                    p.text_dim
                }))
                .child(
                    text(format!("{} vCPU", z.vcpus))
                        .w(72.0)
                        .font(type_::LABEL)
                        .color(p.text),
                )
                .child(
                    text(format!("{} GB RAM", z.memory / 1024))
                        .w(86.0)
                        .font(mono_style())
                        .color(p.text),
                )
                .child(
                    text(format!("{d_gb} GB Disk"))
                        .w(88.0)
                        .font(mono_style())
                        .color(p.text),
                )
                .child(
                    text(format!("{:.0} GB Transfer", z.transfer * 1000.0))
                        .grow(1.0)
                        .font(mono_style())
                        .color(p.text_muted),
                )
                .child(if is_cur { pill("Current", p) } else { el() })
                .child(text(price_txt).font(mono_style()).color(p.text)),
        );
    }

    // Secondary IPv4 release checkboxes
    let mut ip_release_col = col().w_full().gap(4.0);
    if !secondary_ips.is_empty() {
        ip_release_col = ip_release_col.child(
            text("Optional: release/replace secondary IPv4 addresses (triggers irreversible warning)")
                .font(type_::LABEL)
                .color(p.warning),
        );
        for ip in &secondary_ips {
            let ticked = s.detail.plan_release_ips.contains(ip);
            let ip_c = ip.clone();
            ip_release_col = ip_release_col.child(
                action_btn(
                    format!("plan-rel-ip-{ip}"),
                    if ticked {
                        format!("☑ Release {ip}")
                    } else {
                        format!("☐ Release {ip}")
                    },
                    if ticked { p.danger } else { p.text_muted },
                    if ticked { p.danger_soft } else { p.surface_alt },
                    if ticked { p.danger } else { p.border },
                    true,
                )
                .on_press(move |app: &mut AppState| {
                    if let Some(pos) = app.detail.plan_release_ips.iter().position(|x| x == &ip_c) {
                        app.detail.plan_release_ips.remove(pos);
                    } else {
                        app.detail.plan_release_ips.push(ip_c.clone());
                    }
                }),
            );
        }
    }

    let pre_backup_on = s.detail.plan_pre_backup;
    let pre_bk_row = action_btn(
        "plan-pre-backup-toggle",
        if pre_backup_on {
            "☑ Take pre-action backup (free temporary slot)"
        } else {
            "☐ Take pre-action backup before changing plan"
        },
        p.text,
        p.surface_alt,
        p.border,
        true,
    )
    .on_press(|app: &mut AppState| {
        app.detail.plan_pre_backup = !app.detail.plan_pre_backup;
    });

    let tos_ok = s.detail.plan_agreed_tos;
    let tos_row = action_btn(
        "plan-tos-toggle",
        if tos_ok {
            "☑ I agree to the Terms of Service and refund policy."
        } else {
            "☐ I agree to the Terms of Service and refund policy."
        },
        p.text,
        p.surface_alt,
        p.border,
        true,
    )
    .on_press(|app: &mut AppState| {
        app.detail.plan_agreed_tos = !app.detail.plan_agreed_tos;
    });

    let reinstalling = !keep_image && picked_image_slug.is_some();
    let releasing_ips = !s.detail.plan_release_ips.is_empty();
    let unchanged = !size_changed && !reinstalling && !releasing_ips;
    let can_apply = tos_ok && !unchanged;

    let mut changes = Vec::new();
    if size_changed {
        changes.push(FieldChange {
            label: "Plan".to_owned(),
            from: Some(server.size_slug.clone()),
            to: Some(selected_like.slug.clone()),
        });
    }
    if reinstalling {
        changes.push(FieldChange {
            label: "Operating system".to_owned(),
            from: Some(current_img_label),
            to: picked_image_slug.clone(),
        });
    }
    if releasing_ips {
        changes.push(FieldChange {
            label: "Releasing".to_owned(),
            from: Some(s.detail.plan_release_ips.join(", ")),
            to: None,
        });
    }
    if let (Some(oc), Some(nc)) = (&old_cost, &new_cost) {
        changes.push(FieldChange {
            label: "Monthly (before tax)".to_owned(),
            from: Some(format!("${:.2}", oc.total)),
            to: Some(format!("${:.2}", nc.total)),
        });
    }

    let target_slug = selected_like.slug.clone();
    let release_list = s.detail.plan_release_ips.clone();
    let changes_apply = changes.clone();
    let sn_apply = srv_name.clone();
    let picked_img_apply = picked_image_slug.clone();

    let billing_card = card(p)
        .child(text("Billing & Review").font(type_::LABEL).color(p.text))
        .child(
            row()
                .w_full()
                .justify_between()
                .child(text("Monthly Change").font(type_::LABEL).color(p.text_muted))
                .child(text(delta_label).font(mono_style()).color(p.text)),
        )
        .child(
            row()
                .w_full()
                .justify_between()
                .child(text("Monthly Total").font(type_::LABEL).color(p.text_muted))
                .child(text(total_label).font(mono_style()).color(p.text)),
        )
        .child(
            text("All prices are in AUD and before tax unless stated otherwise. Charges are pro-rated from the time the change is applied.")
                .font(type_::LABEL)
                .color(p.text_dim),
        )
        .child(pre_bk_row)
        .child(tos_row)
        .child(
            row()
                .gap(8.0)
                .center_y()
                .child(if can_apply {
                    primary_btn("btn-plan-apply", "Change Plan", p).on_press(
                        move |app: &mut AppState| {
                            let irreversible = reinstalling || !release_list.is_empty();
                            let mut notes = Vec::new();
                            if reinstalling {
                                notes.push(
                                    "Reinstalling destroys the server's disks and everything on them. Take a backup first if anything on it matters."
                                        .to_owned(),
                                );
                            }
                            if !release_list.is_empty() {
                                notes.push(format!(
                                    "Releasing {}. Released addresses go back to the pool and may be assigned to someone else; update DNS and any allow-lists first.",
                                    release_list.join(", ")
                                ));
                            }
                            let req = ConfirmRequest::new("Change Plan", &sn_apply)
                                .profile(app.active_profile_id())
                                .target(ChangeTarget::server(srv_id, &sn_apply))
                                .severity(if irreversible {
                                    Severity::Irreversible
                                } else {
                                    Severity::Destructive
                                })
                                .summary(format!(
                                    "Change plan to {target_slug}. The server restarts to apply it."
                                ))
                                .notes(notes)
                                .changes(changes_apply.clone());
                            let body = ServerActionBody::Resize {
                                size: Some(target_slug.clone()),
                                options: Some(ChangeSizeOptionsRequest {
                                    memory: Some(mem_mb as i32),
                                    disk: Some(disk_gb as i32),
                                    ipv4_addresses: Some(ip_count as i32),
                                    daily_backups: Some(daily_bk as i32),
                                    weekly_backups: Some(weekly_bk as i32),
                                    monthly_backups: Some(monthly_bk as i32),
                                    offsite_backups: Some(offsite_bk),
                                    transfer: Some(transfer_tb),
                                    ipv4_addresses_to_remove: (!release_list.is_empty())
                                        .then(|| release_list.clone()),
                                }),
                                change_image: picked_img_apply.clone().map(|slug| ChangeImage {
                                    image: Some(IntOrString::String(slug)),
                                    options: None,
                                }),
                                change_licenses: None,
                                pre_action_backup: pre_backup_on.then_some(TakeBackup {
                                    backup_id_to_replace: None,
                                    backup_type: Some(BackupSlot::Temporary),
                                    label: None,
                                    replacement_strategy: BackupReplacementStrategy::None,
                                    r#type: "take_backup".to_owned(),
                                }),
                            };
                            app.detail.push_intent(AppIntent::OpenConfirm(
                                req,
                                PendingMutation::ServerAction {
                                    server_id: srv_id,
                                    body: body.into(),
                                    label: "Change Plan".to_owned(),
                                },
                            ));
                        },
                    )
                } else {
                    secondary_btn(
                        "btn-plan-apply-disabled",
                        if unchanged {
                            "No change selected"
                        } else {
                            "Accept the terms to continue"
                        },
                        p,
                    )
                }),
        );

    col()
        .key("detail-change-plan")
        .w_full()
        .gap(12.0)
        .child(os_card)
        .child(
            card(p)
                .child(text("Select Plan").font(type_::LABEL).color(p.text))
                .child(plan_rows)
                .child(ip_release_col),
        )
        .child(billing_card)
}
