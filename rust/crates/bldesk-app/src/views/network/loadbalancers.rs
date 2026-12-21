//! High-Availability Load Balancers (`LoadBalancerManager.tsx`).
//!
//! Lists load balancers, live availability/pricing strictly from `state.fleet.lb_availability`
//! (never hardcoded real prices!), create LB form, forwarding-rule display, health check summary,
//! backend server attach/detach, and delete LB with `Severity::Irreversible` typed confirmation.

use std::collections::BTreeSet;

use bldesk_core::api::schema::{
    CreateLoadBalancerRequest, ForwardingRuleRequest, LoadBalancerRuleProtocol, LoadBalancerStatus,
    NetworkType,
};
use bldesk_core::confirm::{
    ChangeTarget, ChangeTargetKind, ConfirmRequest, FieldChange, Severity, TargetId,
};
use rune::tok::type_;
use rune::{El, TextEdit, col, row, spacer, text};
use rune_kit::{
    Badge, BadgeVariant, Button, ButtonVariant, ControlSize, Kit, Select, SelectOption,
    SelectState, TextInput,
};

use crate::icons::UiIcon;
use crate::state::{AppIntent, AppState, PendingMutation, ServerTab};
use crate::theme::{self, ThemePalette};

pub struct LoadBalancersViewState {
    pub create_open: bool,
    pub lb_name: TextEdit,
    pub lb_region: String,
    pub lb_region_select: SelectState,
    pub entry_protocol: LoadBalancerRuleProtocol,
    pub proto_select: SelectState,
    pub selected_server_ids: BTreeSet<i64>,
    pub create_error: Option<String>,
    pub attach_lb_id: Option<i64>,
    pub attach_server_id: Option<i64>,
    pub attach_select: SelectState,
}

impl Default for LoadBalancersViewState {
    fn default() -> Self {
        Self {
            create_open: false,
            lb_name: TextEdit::new(""),
            lb_region: "anycast".to_owned(),
            lb_region_select: SelectState::default(),
            entry_protocol: LoadBalancerRuleProtocol::Http,
            proto_select: SelectState::default(),
            selected_server_ids: BTreeSet::new(),
            create_error: None,
            attach_lb_id: None,
            attach_server_id: None,
            attach_select: SelectState::default(),
        }
    }
}

pub fn view(
    state: &AppState,
    p: &ThemePalette,
    k: &Kit,
    layer: &mut Vec<El>,
    on_intent: fn(&mut AppState, AppIntent),
) -> El {
    let st = &state.network.load_balancers;
    let lbs = &state.fleet.load_balancers;

    let right_controls = row()
        .gap(8.0)
        .center_y()
        .shrink()
        .child(
            theme::primary_icon_btn(
                "lb-create-toggle",
                if st.create_open {
                    UiIcon::X
                } else {
                    UiIcon::Plus
                },
                if st.create_open {
                    "Close"
                } else {
                    "Deploy Load Balancer"
                },
                p,
            )
            .on_press(|app: &mut AppState| {
                let s = &mut app.network.load_balancers;
                s.create_open = !s.create_open;
                s.create_error = None;
            }),
        )
        .child(
            theme::help_link_btn("lb-help", "loadbalancers", p).on_press(
                move |app: &mut AppState| {
                    on_intent(app, AppIntent::OpenHelp("loadbalancers".to_owned()));
                },
            ),
        );

    let header = theme::page_header(
        UiIcon::Layers,
        "High-Availability Load Balancers",
        Some(lbs.len().to_string()),
        Some("Distribute incoming HTTP/HTTPS traffic across backend virtual servers with health checks."),
        Some(right_controls),
        p,
    )
    .key("lbs-header");

    let mut page = col()
        .key("lbs-page")
        .w_full()
        .h_full()
        .min_h(0.0)
        .scroll(rune::ScrollSpec::default())
        .padding(18.0)
        .gap(12.0)
        .fill(p.bg)
        .child(header);

    // Live availability / pricing strip (never hardcoded!)
    if !state.fleet.lb_availability.is_empty() {
        let mut strip = row()
            .key("lb-availability")
            .w_full()
            .gap(8.0)
            .center_y()
            .flex_wrap()
            .child(
                text("Live availability & pricing (from API, before tax):")
                    .font(k.ty.small)
                    .color(p.text_muted),
            );
        for opt in &state.fleet.lb_availability {
            let scope = if opt.anycast {
                "Global Anycast".to_owned()
            } else {
                opt.regions
                    .as_deref()
                    .map(|r| r.join(", "))
                    .unwrap_or_else(|| "Regional".to_owned())
            };
            strip = strip.child(
                Badge::new(format!(
                    "{scope}: ${:.2}/mo (${:.4}/hr)",
                    opt.price_monthly, opt.price_hourly
                ))
                .variant(BadgeVariant::Accent)
                .build(k),
            );
        }
        page = page.child(strip);
    }

    if st.create_open {
        let mut region_opts = vec![SelectOption::new("anycast", "Global Anycast")];
        for r in &state.fleet.regions {
            region_opts.push(SelectOption::new(
                r.slug.clone(),
                format!("{} ({})", r.name, r.slug.to_ascii_uppercase()),
            ));
        }
        let region_sel = Select::options("lb-create-region", region_opts)
            .label("Region")
            .current(Some(st.lb_region.as_str()))
            .width(200.0)
            .open_state(&st.lb_region_select, |app: &mut AppState| {
                &mut app.network.load_balancers.lb_region_select
            })
            .on_choose(|app: &mut AppState, val: &str, _| {
                app.network.load_balancers.lb_region = val.to_owned();
            })
            .build(k, layer);

        let proto_opts = vec![
            SelectOption::new("http", "HTTP (Port 80)"),
            SelectOption::new("https", "HTTPS (Port 443)"),
        ];
        let proto_cur = match st.entry_protocol {
            LoadBalancerRuleProtocol::Http => "http",
            LoadBalancerRuleProtocol::Https => "https",
        };
        let proto_sel = Select::options("lb-create-proto", proto_opts)
            .label("Default Protocol")
            .current(Some(proto_cur))
            .width(170.0)
            .open_state(&st.proto_select, |app: &mut AppState| {
                &mut app.network.load_balancers.proto_select
            })
            .on_choose(|app: &mut AppState, val: &str, _| {
                app.network.load_balancers.entry_protocol = if val == "https" {
                    LoadBalancerRuleProtocol::Https
                } else {
                    LoadBalancerRuleProtocol::Http
                };
            })
            .build(k, layer);

        let mut backend_row = row().w_full().gap(6.0).flex_wrap();
        for s in &state.fleet.servers {
            let sid = s.id;
            let checked = st.selected_server_ids.contains(&sid);
            backend_row = backend_row.child(
                Button::new(format!("{} {}", if checked { "☑" } else { "☐" }, s.name))
                    .variant(if checked {
                        ButtonVariant::Contrast
                    } else {
                        ButtonVariant::Outline
                    })
                    .control_size(ControlSize::Mini)
                    .on_press(move |app: &mut AppState| {
                        let set = &mut app.network.load_balancers.selected_server_ids;
                        if set.contains(&sid) {
                            set.remove(&sid);
                        } else {
                            set.insert(sid);
                        }
                    })
                    .build(k),
            );
        }

        let mut form = theme::card(p).key("lb-create-form").gap(8.0).child(
            text("Deploy High-Availability Load Balancer")
                .font(type_::LABEL)
                .color(p.text),
        );
        if let Some(err) = &st.create_error {
            form = form.child(theme::error_banner("Invalid load balancer", Some(err), p));
        }
        form = form
            .child(
                row()
                    .w_full()
                    .gap(8.0)
                    .flex_wrap()
                    .child(
                        col()
                            .grow(1.0)
                            .min_w(180.0)
                            .gap(2.0)
                            .child(
                                text("Load Balancer Name / FQDN")
                                    .font(k.ty.small)
                                    .color(p.text_muted),
                            )
                            .child(
                                TextInput::new(&st.lb_name)
                                    .placeholder("e.g. app-lb.production")
                                    .width(None)
                                    .on_edit(|app: &mut AppState| {
                                        &mut app.network.load_balancers.lb_name
                                    })
                                    .build(k)
                                    .key("lb-name-input"),
                            ),
                    )
                    .child(
                        col()
                            .gap(2.0)
                            .child(text("Region").font(k.ty.small).color(p.text_muted))
                            .child(region_sel),
                    )
                    .child(
                        col()
                            .gap(2.0)
                            .child(text("Default Protocol").font(k.ty.small).color(p.text_muted))
                            .child(proto_sel),
                    ),
            )
            .child(
                text("Health check: default HTTP/HTTPS check derived from the selected forwarding rule.")
                    .font(k.ty.small)
                    .color(p.text_dim),
            )
            .child(
                text("Select Initial Pool Servers")
                    .font(k.ty.small)
                    .color(p.text_muted),
            )
            .child(backend_row)
            .child(
                row()
                    .w_full()
                    .gap(8.0)
                    .justify_end()
                    .child(
                        Button::new("Cancel")
                            .variant(ButtonVariant::Ghost)
                            .control_size(ControlSize::Small)
                            .on_press(|app: &mut AppState| {
                                app.network.load_balancers.create_open = false;
                            })
                            .build(k),
                    )
                    .child(
                        Button::new("Provision Load Balancer")
                            .variant(ButtonVariant::Contrast)
                            .control_size(ControlSize::Small)
                            .on_press(move |app: &mut AppState| {
                                let name = app.network.load_balancers.lb_name.text.trim().to_owned();
                                if name.is_empty() {
                                    app.network.load_balancers.create_error = Some(
                                        "Please enter a valid hostname / name for the load balancer."
                                            .to_owned(),
                                    );
                                    return;
                                }
                                let region = if app.network.load_balancers.lb_region == "anycast" {
                                    None
                                } else {
                                    Some(app.network.load_balancers.lb_region.clone())
                                };
                                let proto = app.network.load_balancers.entry_protocol;
                                let sids: Vec<i64> = app
                                    .network
                                    .load_balancers
                                    .selected_server_ids
                                    .iter()
                                    .copied()
                                    .collect();
                                let profile = app.active_profile_id();
                                let req = ConfirmRequest::new("Create load balancer", &name)
                                    .profile(profile)
                                    .target(ChangeTarget::new(
                                        ChangeTargetKind::LoadBalancer,
                                        None,
                                        &name,
                                    ))
                                    .severity(Severity::Normal)
                                    .changes(vec![
                                        FieldChange {
                                            label: "Region".to_owned(),
                                            from: None,
                                            to: Some(
                                                region
                                                    .clone()
                                                    .unwrap_or_else(|| "Global Anycast".to_owned()),
                                            ),
                                        },
                                        FieldChange {
                                            label: "Entry protocol".to_owned(),
                                            from: None,
                                            to: Some(format!("{proto:?}")),
                                        },
                                    ]);
                                app.network.load_balancers.create_open = false;
                                app.network.load_balancers.lb_name = TextEdit::new("");
                                app.network.load_balancers.selected_server_ids.clear();
                                on_intent(
                                    app,
                                    AppIntent::OpenConfirm(
                                        req,
                                        PendingMutation::CreateLoadBalancer {
                                            body: CreateLoadBalancerRequest {
                                                name,
                                                region,
                                                forwarding_rules: Some(vec![ForwardingRuleRequest {
                                                    entry_protocol: proto,
                                                }]),
                                                health_check: None,
                                                server_ids: (!sids.is_empty()).then_some(sids),
                                            },
                                        },
                                    ),
                                );
                            })
                            .build(k)
                            .key("lb-create-submit"),
                    ),
            );
        page = page.child(form);
    }

    if lbs.is_empty() {
        return page.child(theme::empty_state(
            "No Load Balancers Deployed",
            "Create high-availability reverse proxy endpoints to distribute load and perform health monitoring across multiple servers.",
            p,
        ));
    }

    for lb in lbs {
        let lb_id = lb.id;
        let lb_name = lb.name.clone();
        let lb_ip = lb.ip.clone();
        let (status_label, status_fg, status_bg, status_border) = match lb.status {
            LoadBalancerStatus::Active => ("active", p.success, p.success_soft, p.success_border),
            LoadBalancerStatus::New => ("new", p.warning, p.warning_soft, p.warning_border),
            LoadBalancerStatus::Errored => ("errored", p.danger, p.danger_soft, p.danger_border),
        };
        let region_lbl = lb
            .region
            .as_ref()
            .map(|r| r.name.clone())
            .unwrap_or_else(|| "Global Anycast".to_owned());

        let members: Vec<_> = state
            .fleet
            .servers
            .iter()
            .filter(|s| lb.server_ids.contains(&s.id))
            .collect();
        let attachable: Vec<SelectOption> = state
            .fleet
            .servers
            .iter()
            .filter(|s| !lb.server_ids.contains(&s.id))
            .map(|s| SelectOption::new(s.id.to_string(), format!("{} (#{})", s.name, s.id)))
            .collect();

        let lb_name_del = lb_name.clone();
        let lb_name_att = lb_name.clone();
        let lb_ip_copy = lb_ip.clone();

        let mut rules_col = col().grow(1.0).min_w(200.0).gap(6.0).child(
            text("Forwarding Rules & Health Check")
                .font(type_::LABEL)
                .color(p.text_muted),
        );
        for rule in &lb.forwarding_rules {
            let (proto, port) = match rule.entry_protocol {
                LoadBalancerRuleProtocol::Http => ("HTTP", 80),
                LoadBalancerRuleProtocol::Https => ("HTTPS", 443),
            };
            rules_col = rules_col.child(
                row()
                    .w_full()
                    .px(10.0)
                    .py(6.0)
                    .fill(p.surface_alt)
                    .radius(k.radius.sm)
                    .border(1.0, p.border_subtle)
                    .child(
                        text(format!("{proto}:{port}"))
                            .font(k.ty.mono)
                            .color(p.link),
                    )
                    .child(spacer())
                    .child(text("➔").color(p.text_muted))
                    .child(spacer())
                    .child(
                        text(format!("{proto}:{port}"))
                            .font(k.ty.mono)
                            .color(p.text),
                    ),
            );
        }
        rules_col = rules_col.child(
            text(format!(
                "Health check: {:?} {}",
                lb.health_check.protocol, lb.health_check.path
            ))
            .font(k.ty.mono)
            .color(p.text_dim),
        );

        let mut pool_col = col().grow(1.0).min_w(220.0).gap(6.0).child(
            row()
                .w_full()
                .center_y()
                .child(
                    text(format!("Backend Target Pool ({})", members.len()))
                        .font(type_::LABEL)
                        .color(p.text_muted),
                )
                .child(spacer())
                .child(
                    Button::new("+ Add Target")
                        .variant(ButtonVariant::Outline)
                        .control_size(ControlSize::Mini)
                        .disabled(attachable.is_empty())
                        .on_press(move |app: &mut AppState| {
                            let existing = app
                                .fleet
                                .load_balancers
                                .iter()
                                .find(|x| x.id == lb_id)
                                .map(|x| x.server_ids.clone())
                                .unwrap_or_default();
                            let first = app
                                .fleet
                                .servers
                                .iter()
                                .find(|s| !existing.contains(&s.id))
                                .map(|s| s.id);
                            let s = &mut app.network.load_balancers;
                            s.attach_lb_id = Some(lb_id);
                            s.attach_server_id = first;
                        })
                        .build(k),
                ),
        );
        if members.is_empty() {
            pool_col = pool_col.child(
                text("No servers in pool. Traffic will fail health checks.")
                    .font(k.ty.small)
                    .color(p.text_dim),
            );
        } else {
            for s in members {
                let sid = s.id;
                let sname = s.name.clone();
                let sname_rm = sname.clone();
                let lb_name_rm = lb_name.clone();
                let ip = s
                    .networks
                    .v4
                    .iter()
                    .find(|n| n.r#type == NetworkType::Public)
                    .or_else(|| s.networks.v4.first())
                    .map(|n| n.ip_address.as_str())
                    .unwrap_or("—");
                pool_col = pool_col.child(
                    row()
                        .w_full()
                        .px(10.0)
                        .py(6.0)
                        .gap(8.0)
                        .center_y()
                        .fill(p.surface_alt)
                        .radius(k.radius.sm)
                        .border(1.0, p.border_subtle)
                        .child(text(sname.clone()).font(type_::LABEL).color(p.link))
                        .child(text(format!("({ip})")).font(k.ty.mono).color(p.text_muted))
                        .child(spacer())
                        .child(
                            Button::new("Open")
                                .variant(ButtonVariant::Ghost)
                                .control_size(ControlSize::Mini)
                                .on_press(move |app: &mut AppState| {
                                    on_intent(
                                        app,
                                        AppIntent::OpenServer(sid, ServerTab::Overview),
                                    );
                                })
                                .build(k),
                        )
                        .child(
                            Button::new("Remove")
                                .variant(ButtonVariant::Outline)
                                .control_size(ControlSize::Mini)
                                .on_press(move |app: &mut AppState| {
                                    let profile = app.active_profile_id();
                                    let mut req = ConfirmRequest::new(
                                        "Remove from load balancer",
                                        &lb_name_rm,
                                    )
                                    .profile(profile)
                                    .target(ChangeTarget::new(
                                        ChangeTargetKind::LoadBalancer,
                                        Some(TargetId::Number(lb_id)),
                                        &lb_name_rm,
                                    ))
                                    .severity(Severity::Destructive)
                                    .summary(format!(
                                        "{sname_rm} (#{sid}) stops receiving traffic from {lb_name_rm}."
                                    ))
                                    .changes(vec![FieldChange {
                                        label: "Backend".to_owned(),
                                        from: Some(sname_rm.clone()),
                                        to: None,
                                    }]);
                                    req.confirm_label = Some("Remove".to_owned());
                                    on_intent(
                                        app,
                                        AppIntent::OpenConfirm(
                                            req,
                                            PendingMutation::RemoveLoadBalancerServers {
                                                lb_id,
                                                server_ids: vec![sid],
                                            },
                                        ),
                                    );
                                })
                                .build(k),
                        ),
                );
            }
        }

        let mut card = theme::card(p).key(format!("lb-card-{lb_id}")).gap(10.0).child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .flex_wrap()
                .child(
                    col()
                        .grow(1.0)
                        .gap(2.0)
                        .child(
                            row()
                                .gap(8.0)
                                .center_y()
                                .child(
                                    text(lb_name.clone())
                                        .font(theme::font::CARD_TITLE)
                                        .color(p.link),
                                )
                                .child(theme::status_pill(
                                    status_label,
                                    status_fg,
                                    status_bg,
                                    status_border,
                                )),
                        )
                        .child(
                            text(format!("#{lb_id} • Region: {region_lbl}"))
                                .font(k.ty.small)
                                .color(p.text_muted),
                        ),
                )
                .child(
                    theme::secondary_icon_btn(
                        format!("lb-copy-vip-{lb_id}"),
                        UiIcon::Copy,
                        format!("VIP: {lb_ip}"),
                        p,
                    )
                    .on_press(move |app: &mut AppState| {
                        on_intent(
                            app,
                            AppIntent::CopyText {
                                label: "Load balancer VIP".to_owned(),
                                text: lb_ip_copy.clone(),
                            },
                        );
                    }),
                )
                .child(
                    Button::new("Delete Load Balancer")
                        .variant(ButtonVariant::Outline)
                        .control_size(ControlSize::Small)
                        .on_press(move |app: &mut AppState| {
                            let profile = app.active_profile_id();
                            let mut req = ConfirmRequest::new("Delete load balancer", &lb_name_del)
                                .profile(profile)
                                .target(ChangeTarget::new(
                                    ChangeTargetKind::LoadBalancer,
                                    Some(TargetId::Number(lb_id)),
                                    &lb_name_del,
                                ))
                                .severity(Severity::Irreversible)
                                .summary(
                                    "Traffic distribution stops immediately and the load balancer's address is released. There is no undo.",
                                );
                            req.confirm_label = Some("Delete load balancer".to_owned());
                            req.help_slug = Some("loadbalancers#worked-example".to_owned());
                            on_intent(
                                app,
                                AppIntent::OpenConfirm(
                                    req,
                                    PendingMutation::DeleteLoadBalancer { lb_id },
                                ),
                            );
                        })
                        .build(k)
                        .key(format!("lb-delete-{lb_id}")),
                ),
        );

        if st.attach_lb_id == Some(lb_id) {
            let sel_str = st.attach_server_id.map(|id| id.to_string());
            let picker = Select::options(format!("lb-attach-sel-{lb_id}"), attachable)
                .label("Select server")
                .current(sel_str.as_deref())
                .width(240.0)
                .open_state(&st.attach_select, |app: &mut AppState| {
                    &mut app.network.load_balancers.attach_select
                })
                .on_choose(|app: &mut AppState, val: &str, _| {
                    app.network.load_balancers.attach_server_id = val.parse().ok();
                })
                .build(k, layer);
            card = card.child(
                row()
                    .w_full()
                    .gap(8.0)
                    .center_y()
                    .flex_wrap()
                    .child(picker)
                    .child(
                        Button::new("Add Target")
                            .variant(ButtonVariant::Contrast)
                            .control_size(ControlSize::Small)
                            .disabled(st.attach_server_id.is_none())
                            .on_press(move |app: &mut AppState| {
                                let Some(sid) = app.network.load_balancers.attach_server_id else {
                                    return;
                                };
                                let sname = app
                                    .fleet
                                    .server(sid)
                                    .map(|s| s.name.clone())
                                    .unwrap_or_else(|| format!("#{sid}"));
                                let profile = app.active_profile_id();
                                let req = ConfirmRequest::new("Add to load balancer", &lb_name_att)
                                    .profile(profile)
                                    .target(ChangeTarget::new(
                                        ChangeTargetKind::LoadBalancer,
                                        Some(TargetId::Number(lb_id)),
                                        &lb_name_att,
                                    ))
                                    .severity(Severity::Normal)
                                    .changes(vec![FieldChange {
                                        label: "Backend".to_owned(),
                                        from: None,
                                        to: Some(sname),
                                    }]);
                                app.network.load_balancers.attach_lb_id = None;
                                on_intent(
                                    app,
                                    AppIntent::OpenConfirm(
                                        req,
                                        PendingMutation::AddLoadBalancerServers {
                                            lb_id,
                                            server_ids: vec![sid],
                                        },
                                    ),
                                );
                            })
                            .build(k),
                    )
                    .child(
                        Button::new("Cancel")
                            .variant(ButtonVariant::Ghost)
                            .control_size(ControlSize::Small)
                            .on_press(|app: &mut AppState| {
                                app.network.load_balancers.attach_lb_id = None;
                            })
                            .build(k),
                    ),
            );
        }

        card = card.child(
            row()
                .w_full()
                .gap(16.0)
                .flex_wrap()
                .child(rules_col)
                .child(pool_col),
        );
        page = page.child(card);
    }

    page
}
