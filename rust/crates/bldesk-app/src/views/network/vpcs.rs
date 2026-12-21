//! Virtual Private Clouds (`VpcManager.tsx`).
//!
//! Lists VPCs (paginated, 20 per page), inspects `GET /v2/vpcs/{id}/members` with assigned VPC IPs,
//! creates VPC (name + CIDR), renames VPC, attaches/detaches servers, and deletes VPC with
//! `Severity::Irreversible` typed confirmation.

use bldesk_core::api::schema::{
    CreateVpcRequest, NetworkType, ServerActionBody, SubmittableActionBody, UpdateVpcRequest,
};
use bldesk_core::confirm::{ChangeTarget, ConfirmRequest, FieldChange, Severity};
use rune::tok::type_;
use rune::{El, TextEdit, col, row, spacer, text};
use rune_kit::{
    Badge, BadgeVariant, Button, ButtonVariant, ControlSize, Kit, Select, SelectOption,
    SelectState, TextInput,
};

use crate::icons::UiIcon;
use crate::state::{AppIntent, AppState, PendingMutation, ServerTab};
use crate::theme::{self, ThemePalette};

const VPCS_PER_PAGE: usize = 20;
const RESTART_NOTE: &str = "A running server is restarted to apply the network change.";

pub struct VpcsViewState {
    pub page: usize,
    pub create_open: bool,
    pub new_name: TextEdit,
    pub new_cidr: TextEdit,
    pub create_error: Option<String>,
    pub renaming_vpc_id: Option<i64>,
    pub rename_text: TextEdit,
    pub attach_vpc_id: Option<i64>,
    pub attach_server_id: Option<i64>,
    pub attach_select: SelectState,
    pub expanded_members: Option<i64>,
}

impl Default for VpcsViewState {
    fn default() -> Self {
        Self {
            page: 1,
            create_open: false,
            new_name: TextEdit::new(""),
            new_cidr: TextEdit::new("10.240.0.0/16"),
            create_error: None,
            renaming_vpc_id: None,
            rename_text: TextEdit::new(""),
            attach_vpc_id: None,
            attach_server_id: None,
            attach_select: SelectState::default(),
            expanded_members: None,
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
    let st = &state.network.vpcs;
    let vpcs = &state.fleet.vpcs;
    let page_count = vpcs.len().div_ceil(VPCS_PER_PAGE).max(1);
    let current_page = st.page.clamp(1, page_count);
    let start = (current_page - 1) * VPCS_PER_PAGE;
    let end = (start + VPCS_PER_PAGE).min(vpcs.len());

    let right_controls = row()
        .gap(8.0)
        .center_y()
        .shrink()
        .child(
            theme::primary_icon_btn(
                "vpc-create-toggle",
                if st.create_open {
                    UiIcon::X
                } else {
                    UiIcon::Plus
                },
                if st.create_open {
                    "Close"
                } else {
                    "Create VPC"
                },
                p,
            )
            .on_press(|app: &mut AppState| {
                let s = &mut app.network.vpcs;
                s.create_open = !s.create_open;
                s.create_error = None;
            }),
        )
        .child(
            theme::help_link_btn("vpc-help", "vpcs", p).on_press(move |app: &mut AppState| {
                on_intent(app, AppIntent::OpenHelp("vpcs".to_owned()));
            }),
        );

    let header = theme::page_header(
        UiIcon::Network,
        "Virtual Private Clouds (VPCs)",
        Some(vpcs.len().to_string()),
        Some("Isolated layer-2 private networks across BinaryLane data centres."),
        Some(right_controls),
        p,
    )
    .key("vpcs-header");

    let mut page = col()
        .key("vpcs-page")
        .w_full()
        .h_full()
        .min_h(0.0)
        .scroll(rune::ScrollSpec::default())
        .padding(18.0)
        .gap(12.0)
        .fill(p.bg)
        .child(header);

    if st.create_open {
        let mut form = theme::card(p).key("vpc-create-form").gap(8.0).child(
            text("Create Virtual Private Cloud")
                .font(type_::LABEL)
                .color(p.text),
        );
        if let Some(err) = &st.create_error {
            form = form.child(theme::error_banner("Invalid VPC", Some(err), p));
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
                            .child(text("VPC Name").font(k.ty.small).color(p.text_muted))
                            .child(
                                TextInput::new(&st.new_name)
                                    .placeholder("e.g. Production Cluster VPC")
                                    .width(None)
                                    .on_edit(|app: &mut AppState| &mut app.network.vpcs.new_name)
                                    .build(k)
                                    .key("vpc-name-input"),
                            ),
                    )
                    .child(
                        col()
                            .grow(1.0)
                            .min_w(160.0)
                            .gap(2.0)
                            .child(
                                text("Subnet CIDR Range")
                                    .font(k.ty.small)
                                    .color(p.text_muted),
                            )
                            .child(
                                TextInput::new(&st.new_cidr)
                                    .placeholder("10.240.0.0/16")
                                    .width(None)
                                    .on_edit(|app: &mut AppState| &mut app.network.vpcs.new_cidr)
                                    .build(k)
                                    .key("vpc-cidr-input"),
                            ),
                    ),
            )
            .child(
                row()
                    .w_full()
                    .gap(8.0)
                    .justify_end()
                    .child(
                        Button::new("Cancel")
                            .variant(ButtonVariant::Ghost)
                            .control_size(ControlSize::Small)
                            .on_press(|app: &mut AppState| app.network.vpcs.create_open = false)
                            .build(k),
                    )
                    .child(
                        Button::new("Create Network")
                            .variant(ButtonVariant::Contrast)
                            .control_size(ControlSize::Small)
                            .on_press(move |app: &mut AppState| {
                                let name = app.network.vpcs.new_name.text.trim().to_owned();
                                let cidr = app.network.vpcs.new_cidr.text.trim().to_owned();
                                if name.is_empty() {
                                    app.network.vpcs.create_error =
                                        Some("VPC name is required.".to_owned());
                                    return;
                                }
                                if cidr.is_empty() || !cidr.contains('/') {
                                    app.network.vpcs.create_error = Some(
                                        "Enter a valid CIDR range such as 10.240.0.0/16."
                                            .to_owned(),
                                    );
                                    return;
                                }
                                let profile = app.active_profile_id();
                                let req = ConfirmRequest::new("Create VPC", &name)
                                    .profile(profile)
                                    .target(ChangeTarget::new(
                                        bldesk_core::confirm::ChangeTargetKind::Vpc,
                                        None,
                                        &name,
                                    ))
                                    .severity(Severity::Normal)
                                    .changes(vec![FieldChange {
                                        label: "IP range".to_owned(),
                                        from: None,
                                        to: Some(cidr.clone()),
                                    }]);
                                app.network.vpcs.create_open = false;
                                app.network.vpcs.new_name = TextEdit::new("");
                                on_intent(
                                    app,
                                    AppIntent::OpenConfirm(
                                        req,
                                        PendingMutation::CreateVpc {
                                            body: CreateVpcRequest {
                                                name,
                                                ip_range: Some(cidr),
                                                route_entries: None,
                                            },
                                        },
                                    ),
                                );
                            })
                            .build(k)
                            .key("vpc-create-submit"),
                    ),
            );
        page = page.child(form);
    }

    if vpcs.is_empty() {
        return page.child(theme::empty_state(
            "No VPC Networks",
            "Connect multiple virtual servers privately on an isolated 10Gbps backend network.",
            p,
        ));
    }

    for vpc in &vpcs[start..end] {
        let vpc_id = vpc.id;
        let vpc_name = vpc.name.clone();
        let vpc_cidr = vpc.ip_range.clone();
        let vpc_servers: Vec<_> = state
            .fleet
            .servers
            .iter()
            .filter(|s| s.vpc_id == Some(vpc_id))
            .collect();
        let members = state.fleet.vpc_members.get(&vpc_id);
        let attachable: Vec<SelectOption> = state
            .fleet
            .servers
            .iter()
            .filter(|s| s.vpc_id != Some(vpc_id))
            .map(|s| SelectOption::new(s.id.to_string(), format!("{} (#{})", s.name, s.id)))
            .collect();
        let is_renaming = st.renaming_vpc_id == Some(vpc_id);
        let is_attaching = st.attach_vpc_id == Some(vpc_id);
        let is_expanded = st.expanded_members == Some(vpc_id);

        let name_del = vpc_name.clone();
        let name_ren = vpc_name.clone();
        let name_att = vpc_name.clone();

        let mut card = theme::card(p).key(format!("vpc-card-{vpc_id}")).gap(10.0).child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .flex_wrap()
                .child(
                    col()
                        .grow(1.0)
                        .gap(2.0)
                        .child(text(vpc_name.clone()).font(theme::font::CARD_TITLE).color(p.link))
                        .child(
                            text(format!("#{vpc_id} • {vpc_cidr}"))
                                .font(k.ty.mono)
                                .color(p.text_muted),
                        ),
                )
                .child(
                    Button::new(if is_expanded { "Hide members" } else { "Inspect members" })
                        .variant(ButtonVariant::Outline)
                        .control_size(ControlSize::Small)
                        .on_press(move |app: &mut AppState| {
                            let s = &mut app.network.vpcs;
                            if s.expanded_members == Some(vpc_id) {
                                s.expanded_members = None;
                            } else {
                                s.expanded_members = Some(vpc_id);
                                on_intent(app, AppIntent::LoadVpcMembers(vpc_id));
                            }
                        })
                        .build(k)
                        .key(format!("vpc-inspect-{vpc_id}")),
                )
                .child(
                    Button::new("Rename")
                        .variant(ButtonVariant::Outline)
                        .control_size(ControlSize::Small)
                        .on_press(move |app: &mut AppState| {
                            let s = &mut app.network.vpcs;
                            s.renaming_vpc_id = Some(vpc_id);
                            s.rename_text = TextEdit::new(name_ren.clone());
                        })
                        .build(k)
                        .key(format!("vpc-rename-{vpc_id}")),
                )
                .child(
                    Button::new("Attach Server")
                        .variant(ButtonVariant::Outline)
                        .control_size(ControlSize::Small)
                        .disabled(attachable.is_empty())
                        .on_press(move |app: &mut AppState| {
                            let first = app
                                .fleet
                                .servers
                                .iter()
                                .find(|s| s.vpc_id != Some(vpc_id))
                                .map(|s| s.id);
                            let s = &mut app.network.vpcs;
                            s.attach_vpc_id = Some(vpc_id);
                            s.attach_server_id = first;
                        })
                        .build(k)
                        .key(format!("vpc-attach-{vpc_id}")),
                )
                .child(
                    Button::new("Delete VPC")
                        .variant(ButtonVariant::Outline)
                        .control_size(ControlSize::Small)
                        .on_press(move |app: &mut AppState| {
                            let profile = app.active_profile_id();
                            let mut req = ConfirmRequest::new("Delete VPC", &name_del)
                                .profile(profile)
                                .target(ChangeTarget::new(
                                    bldesk_core::confirm::ChangeTargetKind::Vpc,
                                    Some(bldesk_core::confirm::TargetId::Number(vpc_id)),
                                    &name_del,
                                ))
                                .severity(Severity::Irreversible)
                                .summary(
                                    "The private network and its address range are removed. There is no undo.",
                                );
                            req.confirm_label = Some("Delete VPC".to_owned());
                            req.help_slug = Some("vpcs#worked-example".to_owned());
                            on_intent(
                                app,
                                AppIntent::OpenConfirm(
                                    req,
                                    PendingMutation::DeleteVpc { vpc_id },
                                ),
                            );
                        })
                        .build(k)
                        .key(format!("vpc-delete-{vpc_id}")),
                ),
        );

        if is_renaming {
            let old_name = vpc_name.clone();
            card = card.child(
                row()
                    .w_full()
                    .gap(8.0)
                    .center_y()
                    .child(
                        TextInput::new(&st.rename_text)
                            .placeholder("New VPC name")
                            .width(Some(240.0))
                            .on_edit(|app: &mut AppState| &mut app.network.vpcs.rename_text)
                            .build(k)
                            .key(format!("vpc-rename-input-{vpc_id}")),
                    )
                    .child(
                        Button::new("Save name")
                            .variant(ButtonVariant::Contrast)
                            .control_size(ControlSize::Small)
                            .on_press(move |app: &mut AppState| {
                                let new_name = app.network.vpcs.rename_text.text.trim().to_owned();
                                if new_name.is_empty() || new_name == old_name {
                                    app.network.vpcs.renaming_vpc_id = None;
                                    return;
                                }
                                let profile = app.active_profile_id();
                                let req = ConfirmRequest::new("Rename VPC", &old_name)
                                    .profile(profile)
                                    .target(ChangeTarget::new(
                                        bldesk_core::confirm::ChangeTargetKind::Vpc,
                                        Some(bldesk_core::confirm::TargetId::Number(vpc_id)),
                                        &old_name,
                                    ))
                                    .severity(Severity::Normal)
                                    .changes(vec![FieldChange {
                                        label: "Name".to_owned(),
                                        from: Some(old_name.clone()),
                                        to: Some(new_name.clone()),
                                    }]);
                                app.network.vpcs.renaming_vpc_id = None;
                                on_intent(
                                    app,
                                    AppIntent::OpenConfirm(
                                        req,
                                        PendingMutation::UpdateVpc {
                                            vpc_id,
                                            body: UpdateVpcRequest {
                                                name: new_name,
                                                route_entries: None,
                                            },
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
                                app.network.vpcs.renaming_vpc_id = None;
                            })
                            .build(k),
                    ),
            );
        }

        if is_attaching {
            let sel_str = st.attach_server_id.map(|id| id.to_string());
            let picker = Select::options(format!("vpc-attach-sel-{vpc_id}"), attachable)
                .label("Select server")
                .current(sel_str.as_deref())
                .width(240.0)
                .open_state(&st.attach_select, |app: &mut AppState| {
                    &mut app.network.vpcs.attach_select
                })
                .on_choose(|app: &mut AppState, val: &str, _| {
                    app.network.vpcs.attach_server_id = val.parse().ok();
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
                        Button::new(format!("Attach to {name_att}"))
                            .variant(ButtonVariant::Contrast)
                            .control_size(ControlSize::Small)
                            .disabled(st.attach_server_id.is_none())
                            .on_press(move |app: &mut AppState| {
                                let Some(sid) = app.network.vpcs.attach_server_id else {
                                    return;
                                };
                                let sname = app
                                    .fleet
                                    .server(sid)
                                    .map(|s| s.name.clone())
                                    .unwrap_or_else(|| format!("#{sid}"));
                                let profile = app.active_profile_id();
                                let req = ConfirmRequest::new("Attach to VPC", &sname)
                                    .profile(profile)
                                    .target(ChangeTarget::server(sid, &sname))
                                    .severity(Severity::Normal)
                                    .notes(vec![RESTART_NOTE.to_owned()])
                                    .changes(vec![FieldChange {
                                        label: "VPC".to_owned(),
                                        from: None,
                                        to: Some(name_att.clone()),
                                    }]);
                                app.network.vpcs.attach_vpc_id = None;
                                on_intent(
                                    app,
                                    AppIntent::OpenConfirm(
                                        req,
                                        PendingMutation::ServerAction {
                                            server_id: sid,
                                            body: SubmittableActionBody::Spec(
                                                ServerActionBody::ChangeNetwork {
                                                    vpc_id: Some(vpc_id),
                                                },
                                            ),
                                            label: "Attach to VPC".to_owned(),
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
                            .on_press(|app: &mut AppState| app.network.vpcs.attach_vpc_id = None)
                            .build(k),
                    ),
            );
        }

        // Attached servers summary
        card = card.child(
            text(format!("Attached Members ({})", vpc_servers.len()))
                .font(type_::LABEL)
                .color(p.text_muted),
        );
        if vpc_servers.is_empty() {
            card = card.child(
                text("No servers connected to this VPC yet.")
                    .font(k.ty.small)
                    .color(p.text_dim),
            );
        } else {
            for s in vpc_servers {
                let sid = s.id;
                let sname = s.name.clone();
                let priv_ip = s
                    .networks
                    .v4
                    .iter()
                    .find(|n| n.r#type == NetworkType::Private)
                    .map(|n| n.ip_address.as_str())
                    .unwrap_or("Assigning IP…");
                let sname_det = sname.clone();
                card = card.child(
                    row()
                        .w_full()
                        .px(10.0)
                        .py(6.0)
                        .gap(8.0)
                        .center_y()
                        .fill(p.surface_alt)
                        .radius(k.radius.sm)
                        .border(1.0, p.border_subtle)
                        .child(
                            col()
                                .grow(1.0)
                                .gap(1.0)
                                .child(text(sname.clone()).font(type_::LABEL).color(p.link))
                                .child(
                                    text(format!("Private: {priv_ip}"))
                                        .font(k.ty.mono)
                                        .color(p.text_muted),
                                ),
                        )
                        .child(
                            Button::new("Open")
                                .variant(ButtonVariant::Ghost)
                                .control_size(ControlSize::Mini)
                                .on_press(move |app: &mut AppState| {
                                    on_intent(
                                        app,
                                        AppIntent::OpenServer(sid, ServerTab::Network),
                                    );
                                })
                                .build(k),
                        )
                        .child(
                            Button::new("Detach")
                                .variant(ButtonVariant::Outline)
                                .control_size(ControlSize::Mini)
                                .on_press(move |app: &mut AppState| {
                                    let profile = app.active_profile_id();
                                    let mut req =
                                        ConfirmRequest::new("Detach from VPC", &sname_det)
                                            .profile(profile)
                                            .target(ChangeTarget::server(sid, &sname_det))
                                            .severity(Severity::Destructive)
                                            .summary(
                                                "The server leaves its private network and reverts to the default public network. Anything reaching it over its VPC address will stop working.",
                                            )
                                            .notes(vec![RESTART_NOTE.to_owned()]);
                                    req.confirm_label = Some("Detach".to_owned());
                                    on_intent(
                                        app,
                                        AppIntent::OpenConfirm(
                                            req,
                                            PendingMutation::ServerAction {
                                                server_id: sid,
                                                body: SubmittableActionBody::Spec(
                                                    ServerActionBody::ChangeNetwork {
                                                        vpc_id: None,
                                                    },
                                                ),
                                                label: "Detach from VPC".to_owned(),
                                            },
                                        ),
                                    );
                                })
                                .build(k)
                                .key(format!("vpc-detach-{vpc_id}-{sid}")),
                        ),
                );
            }
        }

        // Detailed GET /v2/vpcs/{id}/members inspection panel
        if is_expanded {
            let mut mbox = col()
                .key(format!("vpc-members-{vpc_id}"))
                .w_full()
                .padding(10.0)
                .gap(4.0)
                .fill(p.surface_alt)
                .radius(k.radius.sm)
                .border(1.0, p.border)
                .child(
                    text("VPC Members (GET /v2/vpcs/{id}/members)")
                        .font(k.ty.small_medium)
                        .color(p.text),
                );
            match members {
                Some(list) if !list.is_empty() => {
                    for m in list {
                        let rid = m.resource_id.to_string();
                        let assigned_ip = rid
                            .parse::<i64>()
                            .ok()
                            .and_then(|id| state.fleet.server(id))
                            .and_then(|s| {
                                s.networks
                                    .v4
                                    .iter()
                                    .find(|n| n.r#type == NetworkType::Private)
                                    .map(|n| n.ip_address.clone())
                            })
                            .unwrap_or_else(|| "—".to_owned());
                        mbox = mbox.child(
                            row()
                                .w_full()
                                .gap(8.0)
                                .center_y()
                                .child(
                                    Badge::new(format!("{:?}", m.resource_type))
                                        .variant(BadgeVariant::Neutral)
                                        .build(k),
                                )
                                .child(text(m.name.clone()).font(k.ty.small).color(p.text))
                                .child(spacer())
                                .child(
                                    text(format!("#{rid} · {assigned_ip}"))
                                        .font(k.ty.mono)
                                        .color(p.text_muted),
                                ),
                        );
                    }
                }
                Some(_) => {
                    mbox = mbox.child(
                        text("No members returned for this VPC.")
                            .font(k.ty.small)
                            .color(p.text_dim),
                    );
                }
                None => {
                    mbox = mbox.child(
                        text("Loading member list…")
                            .font(k.ty.small)
                            .color(p.text_muted),
                    );
                }
            }
            card = card.child(mbox);
        }

        page = page.child(card);
    }

    if page_count > 1 {
        page = page.child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .justify_between()
                .child(
                    text(format!("{}–{} of {}", start + 1, end, vpcs.len()))
                        .font(k.ty.small)
                        .color(p.text_muted),
                )
                .child(
                    row()
                        .gap(6.0)
                        .child(
                            Button::new("Previous")
                                .variant(ButtonVariant::Outline)
                                .control_size(ControlSize::Small)
                                .disabled(current_page <= 1)
                                .on_press(|app: &mut AppState| {
                                    app.network.vpcs.page =
                                        app.network.vpcs.page.saturating_sub(1).max(1);
                                })
                                .build(k),
                        )
                        .child(
                            text(format!("{current_page} / {page_count}"))
                                .font(k.ty.mono)
                                .color(p.text_muted),
                        )
                        .child(
                            Button::new("Next")
                                .variant(ButtonVariant::Outline)
                                .control_size(ControlSize::Small)
                                .disabled(current_page >= page_count)
                                .on_press(move |app: &mut AppState| {
                                    app.network.vpcs.page = (current_page + 1).min(page_count);
                                })
                                .build(k),
                        ),
                ),
        );
    }

    page
}
