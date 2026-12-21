//! DNS Zones & Domains (`DnsManager.tsx`).
//!
//! Paginated hosted zones list, add domain zone, remove zone (`Severity::Irreversible` typed
//! confirmation + one-click **zone export before removal**!), refresh nameserver cache,
//! records table with type badges, add record (`A`, `AAAA`, `CNAME`, `MX`, `TXT`, `NS` —
//! NO TTL, priority, weight, or port inputs on DNS page per `FEATURES.md`!), delete record.

use bldesk_core::api::schema::{Domain, DomainRecordRequest, DomainRecordType, DomainRequest};
use bldesk_core::confirm::{ChangeTarget, ChangeTargetKind, ConfirmRequest, FieldChange, Severity};
use bldesk_core::firewall::diff::{DnsRecordLike, describe_dns_record};
use rune::tok::{radius, type_};
use rune::{Cursor, El, TextEdit, col, el, row, spacer, text};
use rune_kit::{
    Badge, BadgeVariant, Button, ButtonVariant, ControlSize, Kit, Select, SelectOption,
    SelectState, TextInput,
};

use crate::state::{AppIntent, AppState, PendingMutation};
use crate::theme::{self, ThemePalette};

const DOMAINS_PER_PAGE: usize = 25;
const RECORD_TYPES: [(&str, &str); 6] = [
    ("A", "A (IPv4)"),
    ("AAAA", "AAAA (IPv6)"),
    ("CNAME", "CNAME"),
    ("MX", "MX"),
    ("TXT", "TXT"),
    ("NS", "NS"),
];

pub struct DnsViewState {
    pub search: TextEdit,
    pub domain_page: usize,
    pub selected_domain: Option<String>,
    pub add_zone_open: bool,
    pub new_zone_name: TextEdit,
    pub new_zone_ip: TextEdit,
    pub add_zone_error: Option<String>,
    pub add_record_open: bool,
    pub record_type: DomainRecordType,
    pub record_type_select: SelectState,
    pub record_name: TextEdit,
    pub record_data: TextEdit,
    pub add_record_error: Option<String>,
}

impl Default for DnsViewState {
    fn default() -> Self {
        Self {
            search: TextEdit::new(""),
            domain_page: 1,
            selected_domain: None,
            add_zone_open: false,
            new_zone_name: TextEdit::new(""),
            new_zone_ip: TextEdit::new(""),
            add_zone_error: None,
            add_record_open: false,
            record_type: DomainRecordType::A,
            record_type_select: SelectState::default(),
            record_name: TextEdit::new("@"),
            record_data: TextEdit::new(""),
            add_record_error: None,
        }
    }
}

fn delegation_state(domain: &Domain, local_ns: &[String]) -> Option<bool> {
    if domain.current_nameservers.is_empty() || local_ns.is_empty() {
        return None;
    }
    let local: Vec<String> = local_ns
        .iter()
        .map(|n| n.to_ascii_lowercase().trim_end_matches('.').to_owned())
        .collect();
    Some(
        domain
            .current_nameservers
            .iter()
            .any(|n| local.contains(&n.to_ascii_lowercase().trim_end_matches('.').to_owned())),
    )
}

fn record_type_str(t: DomainRecordType) -> &'static str {
    match t {
        DomainRecordType::A => "A",
        DomainRecordType::AAAA => "AAAA",
        DomainRecordType::CNAME => "CNAME",
        DomainRecordType::MX => "MX",
        DomainRecordType::TXT => "TXT",
        DomainRecordType::NS => "NS",
        DomainRecordType::SRV => "SRV",
        DomainRecordType::CAA => "CAA",
        DomainRecordType::SOA => "SOA",
    }
}

fn parse_allowed_record_type(s: &str) -> DomainRecordType {
    match s {
        "AAAA" => DomainRecordType::AAAA,
        "CNAME" => DomainRecordType::CNAME,
        "MX" => DomainRecordType::MX,
        "TXT" => DomainRecordType::TXT,
        "NS" => DomainRecordType::NS,
        _ => DomainRecordType::A,
    }
}

/// Builds a zone file export string (prefers API `zone_file` if non-empty, otherwise synthesizes
/// BIND-style lines from loaded records).
pub fn export_zone_file(state: &AppState, domain_name: &str) -> String {
    if let Some(d) = state.fleet.domains.iter().find(|d| d.name == domain_name)
        && !d.zone_file.trim().is_empty()
    {
        return d.zone_file.clone();
    }
    let mut out = format!("; Zone export for {domain_name}\n$ORIGIN {domain_name}.\n");
    if let Some(recs) = state.fleet.domain_records.get(domain_name) {
        for r in recs {
            let data = r.data.as_deref().unwrap_or("");
            out.push_str(&format!(
                "{}\t{}\tIN\t{}\t{}\n",
                r.name,
                r.ttl,
                record_type_str(r.r#type),
                data
            ));
        }
    }
    out
}

pub fn view(
    state: &AppState,
    p: &ThemePalette,
    k: &Kit,
    layer: &mut Vec<El>,
    on_intent: fn(&mut AppState, AppIntent),
) -> El {
    let st = &state.network.dns;
    let q = st.search.text.trim().to_ascii_lowercase();
    let filtered: Vec<&Domain> = state
        .fleet
        .domains
        .iter()
        .filter(|d| q.is_empty() || d.name.to_ascii_lowercase().contains(&q))
        .collect();
    let page_count = filtered.len().div_ceil(DOMAINS_PER_PAGE).max(1);
    let current_page = st.domain_page.clamp(1, page_count);
    let start = (current_page - 1) * DOMAINS_PER_PAGE;
    let end = (start + DOMAINS_PER_PAGE).min(filtered.len());

    let selected_domain = st
        .selected_domain
        .clone()
        .filter(|name| state.fleet.domains.iter().any(|d| d.name == *name))
        .or_else(|| filtered.first().map(|d| d.name.clone()));

    let header = row()
        .key("dns-header")
        .w_full()
        .gap(10.0)
        .center_y()
        .flex_wrap()
        .child(
            theme::section_header(
                "DNS Zones & Domains",
                Some("Manage authoritative DNS records across anycast nameservers with instant propagation."),
                p,
            )
            .grow(1.0)
            .min_w(200.0),
        )
        .child(
            Button::new("Flush DNS Cache")
                .variant(ButtonVariant::Outline)
                .control_size(ControlSize::Small)
                .on_press(move |app: &mut AppState| {
                    on_intent(
                        app,
                        AppIntent::StatusToast(
                            "Requested BinaryLane nameserver cache refresh.".to_owned(),
                        ),
                    );
                    on_intent(app, AppIntent::RefreshFleet);
                })
                .build(k)
                .key("dns-flush-cache"),
        )
        .child(
            Button::new(if st.add_zone_open {
                "Close"
            } else {
                "+ Add Zone"
            })
            .variant(ButtonVariant::Contrast)
            .control_size(ControlSize::Small)
            .on_press(|app: &mut AppState| {
                let s = &mut app.network.dns;
                s.add_zone_open = !s.add_zone_open;
                s.add_zone_error = None;
            })
            .build(k)
            .key("dns-add-zone-toggle"),
        )
        .child(
            theme::help_link_btn("dns-help", "dns", p).on_press(move |app: &mut AppState| {
                on_intent(app, AppIntent::OpenHelp("dns".to_owned()));
            }),
        );

    let mut page = col()
        .key("dns-page")
        .w_full()
        .h_full()
        .min_h(0.0)
        .padding(18.0)
        .gap(12.0)
        .fill(p.bg)
        .child(header);

    if st.add_zone_open {
        let mut form = theme::card(p).key("dns-add-zone-form").gap(8.0).child(
            text("Add Hosted Domain Zone")
                .font(type_::LABEL)
                .color(p.text),
        );
        if let Some(err) = &st.add_zone_error {
            form = form.child(theme::error_banner("Invalid domain", Some(err), p));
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
                            .child(text("Domain name").font(k.ty.small).color(p.text_muted))
                            .child(
                                TextInput::new(&st.new_zone_name)
                                    .placeholder("example.com")
                                    .width(None)
                                    .on_edit(|app: &mut AppState| {
                                        &mut app.network.dns.new_zone_name
                                    })
                                    .build(k)
                                    .key("dns-zone-name-input"),
                            ),
                    )
                    .child(
                        col()
                            .grow(1.0)
                            .min_w(160.0)
                            .gap(2.0)
                            .child(
                                text("Initial IPv4 (optional)")
                                    .font(k.ty.small)
                                    .color(p.text_muted),
                            )
                            .child(
                                TextInput::new(&st.new_zone_ip)
                                    .placeholder("203.0.113.10")
                                    .width(None)
                                    .on_edit(|app: &mut AppState| &mut app.network.dns.new_zone_ip)
                                    .build(k)
                                    .key("dns-zone-ip-input"),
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
                            .on_press(|app: &mut AppState| app.network.dns.add_zone_open = false)
                            .build(k),
                    )
                    .child(
                        Button::new("Add Zone")
                            .variant(ButtonVariant::Contrast)
                            .control_size(ControlSize::Small)
                            .on_press(move |app: &mut AppState| {
                                let name = app.network.dns.new_zone_name.text.trim().to_owned();
                                let ip = app.network.dns.new_zone_ip.text.trim().to_owned();
                                if name.is_empty() || !name.contains('.') {
                                    app.network.dns.add_zone_error = Some(
                                        "Enter a valid domain name such as example.com.".to_owned(),
                                    );
                                    return;
                                }
                                let profile = app.active_profile_id();
                                let req = ConfirmRequest::new("Add domain zone", &name)
                                    .profile(profile)
                                    .target(ChangeTarget::new(
                                        ChangeTargetKind::Domain,
                                        None,
                                        &name,
                                    ))
                                    .severity(Severity::Normal)
                                    .changes(vec![FieldChange {
                                        label: "Domain".to_owned(),
                                        from: None,
                                        to: Some(name.clone()),
                                    }]);
                                app.network.dns.add_zone_open = false;
                                app.network.dns.new_zone_name = TextEdit::new("");
                                app.network.dns.new_zone_ip = TextEdit::new("");
                                on_intent(
                                    app,
                                    AppIntent::OpenConfirm(
                                        req,
                                        PendingMutation::CreateDomain {
                                            body: DomainRequest {
                                                name,
                                                ip_address: (!ip.is_empty()).then_some(ip),
                                            },
                                        },
                                    ),
                                );
                            })
                            .build(k)
                            .key("dns-zone-submit"),
                    ),
            );
        page = page.child(form);
    }

    // Two-column layout: zone list | records panel
    let mut zone_list = col()
        .key("dns-zones-col")
        .w(260.0)
        .min_w(200.0)
        .h_full()
        .min_h(0.0)
        .radius(radius::MD)
        .fill(p.surface)
        .border(1.0, p.border)
        .child(
            el().w_full()
                .padding(8.0)
                .border_sides([0.0, 0.0, 1.0, 0.0], p.border_subtle)
                .child(
                    TextInput::new(&st.search)
                        .placeholder("Filter domains...")
                        .width(None)
                        .on_edit(|app: &mut AppState| &mut app.network.dns.search)
                        .build(k)
                        .key("dns-zone-search"),
                ),
        );

    let mut list_body = col()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(rune::ScrollSpec::default());
    if filtered.is_empty() {
        list_body = list_body.child(
            el().padding(16.0).child(
                text("No DNS zones found")
                    .font(k.ty.small)
                    .color(p.text_muted),
            ),
        );
    } else {
        for domain in &filtered[start..end] {
            let dname = domain.name.clone();
            let is_sel = selected_domain.as_deref() == Some(dname.as_str());
            let del_state = delegation_state(domain, &state.fleet.local_nameservers);
            let mut item = row()
                .key(format!("dns-zone-{dname}"))
                .role("button")
                .label(dname.clone())
                .focusable(true)
                .press_on_return()
                .cursor(Cursor::Pointer)
                .w_full()
                .px(12.0)
                .py(9.0)
                .gap(6.0)
                .center_y()
                .fill(if is_sel {
                    p.accent_soft
                } else {
                    rune::Color::TRANSPARENT
                })
                .border_sides([0.0, 0.0, 1.0, 0.0], p.border_subtle)
                .hover_fill(p.hover)
                .on_press(move |app: &mut AppState| {
                    app.network.dns.selected_domain = Some(dname.clone());
                    on_intent(app, AppIntent::LoadDomainRecords(dname.clone()));
                })
                .child(
                    text(domain.name.clone())
                        .font(k.ty.mono)
                        .color(if is_sel { p.accent } else { p.text })
                        .truncate()
                        .grow(1.0),
                );
            if let Some(is_local) = del_state {
                item = item.child(
                    Badge::new(if is_local { "Live" } else { "Not in use" })
                        .variant(if is_local {
                            BadgeVariant::Success
                        } else {
                            BadgeVariant::Warning
                        })
                        .build(k),
                );
            }
            list_body = list_body.child(item);
        }
    }
    zone_list = zone_list.child(list_body);

    if page_count > 1 {
        zone_list = zone_list.child(
            row()
                .w_full()
                .padding(8.0)
                .gap(6.0)
                .center_y()
                .justify_between()
                .border_sides([1.0, 0.0, 0.0, 0.0], p.border_subtle)
                .child(
                    Button::new("‹")
                        .variant(ButtonVariant::Outline)
                        .control_size(ControlSize::Mini)
                        .disabled(current_page <= 1)
                        .on_press(|app: &mut AppState| {
                            app.network.dns.domain_page =
                                app.network.dns.domain_page.saturating_sub(1).max(1);
                        })
                        .build(k),
                )
                .child(
                    text(format!("{current_page} / {page_count}"))
                        .font(k.ty.mono)
                        .color(p.text_muted),
                )
                .child(
                    Button::new("›")
                        .variant(ButtonVariant::Outline)
                        .control_size(ControlSize::Mini)
                        .disabled(current_page >= page_count)
                        .on_press(move |app: &mut AppState| {
                            app.network.dns.domain_page = (current_page + 1).min(page_count);
                        })
                        .build(k),
                ),
        );
    }

    let records_panel = if let Some(domain_name) = selected_domain {
        let records = state
            .fleet
            .domain_records
            .get(&domain_name)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let dname_export = domain_name.clone();
        let dname_rm = domain_name.clone();
        let dname_add = domain_name.clone();
        let rec_count = records.len();
        let web_url = format!("https://home.binarylane.com.au/domain/{}", domain_name);

        let mut panel = col()
            .key("dns-records-panel")
            .grow(1.0)
            .min_w(0.0)
            .h_full()
            .min_h(0.0)
            .radius(radius::MD)
            .fill(p.surface)
            .border(1.0, p.border)
            .child(
                row()
                    .w_full()
                    .padding(12.0)
                    .gap(8.0)
                    .center_y()
                    .flex_wrap()
                    .border_sides([0.0, 0.0, 1.0, 0.0], p.border_subtle)
                    .child(
                        col()
                            .grow(1.0)
                            .gap(1.0)
                            .child(
                                text(domain_name.clone())
                                    .font(type_::TITLE)
                                    .color(p.text),
                            )
                            .child(
                                text(format!(
                                    "{rec_count} record{} configured",
                                    if rec_count == 1 { "" } else { "s" }
                                ))
                                .font(k.ty.small)
                                .color(p.text_muted),
                            ),
                    )
                    .child(
                        Button::new("Export zone")
                            .variant(ButtonVariant::Outline)
                            .control_size(ControlSize::Small)
                            .on_press(move |app: &mut AppState| {
                                let zone = export_zone_file(app, &dname_export);
                                on_intent(
                                    app,
                                    AppIntent::ExportFile {
                                        suggested_name: format!("{dname_export}.zone"),
                                        contents: zone.into_bytes(),
                                    },
                                );
                            })
                            .build(k)
                            .key("dns-export-zone"),
                    )
                    .child(
                        Button::new("Remove DNS hosting")
                            .variant(ButtonVariant::Outline)
                            .control_size(ControlSize::Small)
                            .on_press(move |app: &mut AppState| {
                                let profile = app.active_profile_id();
                                let mut req =
                                    ConfirmRequest::new("Remove DNS hosting", &dname_rm)
                                        .profile(profile)
                                        .target(ChangeTarget::new(
                                            ChangeTargetKind::Domain,
                                            None,
                                            &dname_rm,
                                        ))
                                        .severity(Severity::Irreversible)
                                        .summary(format!(
                                            "Deletes the DNS zone for {dname_rm} and all {rec_count} record{} in it.",
                                            if rec_count == 1 { "" } else { "s" }
                                        ))
                                        .notes(vec![
                                            "There is no undo. BinaryLane keeps no copy of a deleted zone, so export the zone file first if you may want it back."
                                                .to_owned(),
                                        ])
                                        .extra_action(
                                            "Export zone file first",
                                            format!("export-zone:{dname_rm}"),
                                        );
                                req.confirm_label = Some("Remove DNS hosting".to_owned());
                                req.help_slug = Some("dns#worked-example".to_owned());
                                on_intent(
                                    app,
                                    AppIntent::OpenConfirm(
                                        req,
                                        PendingMutation::DeleteDomain {
                                            domain_name: dname_rm.clone(),
                                        },
                                    ),
                                );
                            })
                            .build(k)
                            .key("dns-remove-zone"),
                    )
                    .child(
                        Button::new("+ Add Record")
                            .variant(ButtonVariant::Contrast)
                            .control_size(ControlSize::Small)
                            .on_press(|app: &mut AppState| {
                                let s = &mut app.network.dns;
                                s.add_record_open = !s.add_record_open;
                                s.add_record_error = None;
                            })
                            .build(k)
                            .key("dns-add-record-toggle"),
                    ),
            )
            .child(
                row()
                    .w_full()
                    .px(12.0)
                    .py(6.0)
                    .gap(6.0)
                    .center_y()
                    .flex_wrap()
                    .fill(p.surface_alt)
                    .border_sides([0.0, 0.0, 1.0, 0.0], p.border_subtle)
                    .child(
                        text("Managed on the web: Registrant details · Domain lock · Renew domain · Cancel registration · Domain password (AuthCode)")
                            .font(k.ty.small)
                            .color(p.text_muted)
                            .min_w(0.0)
                            .shrink()
                            .wrap(),
                    )
                    .child(spacer())
                    .child(
                        Button::new("Open in mPanel")
                            .variant(ButtonVariant::Ghost)
                            .control_size(ControlSize::Mini)
                            .on_press(move |app: &mut AppState| {
                                on_intent(app, AppIntent::OpenExternalUrl(web_url.clone()));
                            })
                            .build(k),
                    ),
            );

        // Add record form: A, AAAA, CNAME, MX, TXT, NS ONLY — no TTL/priority/weight/port inputs
        // per FEATURES.md spec!
        if st.add_record_open {
            let type_opts: Vec<SelectOption> = RECORD_TYPES
                .iter()
                .map(|(v, lbl)| SelectOption::new(*v, *lbl))
                .collect();
            let type_sel = Select::options("dns-rec-type", type_opts)
                .label("Record Type")
                .current(Some(record_type_str(st.record_type)))
                .width(130.0)
                .open_state(&st.record_type_select, |app: &mut AppState| {
                    &mut app.network.dns.record_type_select
                })
                .on_choose(|app: &mut AppState, val: &str, _| {
                    app.network.dns.record_type = parse_allowed_record_type(val);
                })
                .build(k, layer);

            let mut form = col()
                .key("dns-add-record-form")
                .w_full()
                .padding(12.0)
                .gap(8.0)
                .fill(p.surface_alt)
                .border_sides([0.0, 0.0, 1.0, 0.0], p.border_subtle);
            if let Some(err) = &st.add_record_error {
                form = form.child(theme::error_banner("Invalid record", Some(err), p));
            }
            form = form
                .child(
                    row()
                        .w_full()
                        .gap(8.0)
                        .flex_wrap()
                        .child(
                            col()
                                .gap(2.0)
                                .child(text("Record Type").font(k.ty.small).color(p.text_muted))
                                .child(type_sel),
                        )
                        .child(
                            col()
                                .grow(1.0)
                                .min_w(120.0)
                                .gap(2.0)
                                .child(
                                    text("Host / Subdomain")
                                        .font(k.ty.small)
                                        .color(p.text_muted),
                                )
                                .child(
                                    TextInput::new(&st.record_name)
                                        .placeholder("@ or www")
                                        .width(None)
                                        .on_edit(|app: &mut AppState| {
                                            &mut app.network.dns.record_name
                                        })
                                        .build(k)
                                        .key("dns-rec-name"),
                                ),
                        )
                        .child(
                            col()
                                .grow(1.5)
                                .min_w(160.0)
                                .gap(2.0)
                                .child(text("Target / Value").font(k.ty.small).color(p.text_muted))
                                .child(
                                    TextInput::new(&st.record_data)
                                        .placeholder("e.g. 203.0.113.10 or hostname.example")
                                        .width(None)
                                        .on_edit(|app: &mut AppState| {
                                            &mut app.network.dns.record_data
                                        })
                                        .build(k)
                                        .key("dns-rec-data"),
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
                                .on_press(|app: &mut AppState| {
                                    app.network.dns.add_record_open = false;
                                })
                                .build(k),
                        )
                        .child(
                            Button::new("Save Record")
                                .variant(ButtonVariant::Contrast)
                                .control_size(ControlSize::Small)
                                .on_press(move |app: &mut AppState| {
                                    let name = app.network.dns.record_name.text.trim().to_owned();
                                    let data = app.network.dns.record_data.text.trim().to_owned();
                                    let rtype = app.network.dns.record_type;
                                    if name.is_empty() || data.is_empty() {
                                        app.network.dns.add_record_error =
                                            Some("Host and target value are required.".to_owned());
                                        return;
                                    }
                                    let profile = app.active_profile_id();
                                    let req = ConfirmRequest::new("Add DNS record", &dname_add)
                                        .profile(profile)
                                        .target(ChangeTarget::new(
                                            ChangeTargetKind::Domain,
                                            None,
                                            &dname_add,
                                        ))
                                        .severity(Severity::Normal)
                                        .changes(vec![FieldChange {
                                            label: format!("{} {name}", record_type_str(rtype)),
                                            from: None,
                                            to: Some(data.clone()),
                                        }]);
                                    app.network.dns.add_record_open = false;
                                    app.network.dns.record_name = TextEdit::new("@");
                                    app.network.dns.record_data = TextEdit::new("");
                                    on_intent(
                                        app,
                                        AppIntent::OpenConfirm(
                                            req,
                                            PendingMutation::CreateDomainRecord {
                                                domain_name: dname_add.clone(),
                                                body: DomainRecordRequest {
                                                    r#type: rtype,
                                                    name,
                                                    data,
                                                    ttl: None,
                                                    priority: None,
                                                    weight: None,
                                                    port: None,
                                                    flags: None,
                                                    tag: None,
                                                },
                                            },
                                        ),
                                    );
                                })
                                .build(k)
                                .key("dns-rec-save"),
                        ),
                );
            panel = panel.child(form);
        }

        let mut tbl = col()
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .scroll(rune::ScrollSpec::default());
        if records.is_empty() {
            tbl = tbl.child(
                el().padding(24.0).center().child(
                    text("No custom DNS records in this zone yet.")
                        .font(k.ty.small)
                        .color(p.text_muted),
                ),
            );
        } else {
            tbl = tbl.child(
                row()
                    .w_full()
                    .px(12.0)
                    .py(7.0)
                    .gap(10.0)
                    .fill(p.surface_alt)
                    .border_sides([0.0, 0.0, 1.0, 0.0], p.border_subtle)
                    .child(
                        text("Type")
                            .font(k.ty.small_medium)
                            .color(p.text_muted)
                            .w(64.0),
                    )
                    .child(
                        text("Name")
                            .font(k.ty.small_medium)
                            .color(p.text_muted)
                            .w(140.0),
                    )
                    .child(
                        text("Target / Data")
                            .font(k.ty.small_medium)
                            .color(p.text_muted)
                            .grow(1.0),
                    )
                    .child(
                        text("TTL")
                            .font(k.ty.small_medium)
                            .color(p.text_muted)
                            .w(56.0),
                    )
                    .child(text("").w(68.0)),
            );
            for r in records {
                let rid = r.id;
                let rname = r.name.clone();
                let rtype = record_type_str(r.r#type);
                let rdata = r.data.clone().unwrap_or_default();
                let dname_del = domain_name.clone();
                let desc = describe_dns_record(&DnsRecordLike {
                    record_type: Some(rtype),
                    name: Some(&rname),
                    data: Some(&rdata),
                    priority: r.priority.map(i64::from),
                    ttl: Some(i64::from(r.ttl)),
                });
                let rname_del = rname.clone();
                tbl = tbl.child(
                    row()
                        .key(format!("dns-rec-{rid}"))
                        .w_full()
                        .px(12.0)
                        .py(8.0)
                        .gap(10.0)
                        .center_y()
                        .border_sides([0.0, 0.0, 1.0, 0.0], p.border_subtle)
                        .child(
                            el().w(64.0).child(
                                Badge::new(rtype).variant(BadgeVariant::Accent).build(k),
                            ),
                        )
                        .child(
                            text(rname)
                                .font(k.ty.mono)
                                .color(p.text)
                                .w(140.0)
                                .truncate(),
                        )
                        .child(
                            text(rdata)
                                .font(k.ty.mono)
                                .color(p.text_muted)
                                .grow(1.0)
                                .wrap(),
                        )
                        .child(
                            text(r.ttl.to_string())
                                .font(k.ty.mono)
                                .color(p.text_dim)
                                .w(56.0),
                        )
                        .child(
                            Button::new("Delete")
                                .variant(ButtonVariant::Outline)
                                .control_size(ControlSize::Mini)
                                .on_press(move |app: &mut AppState| {
                                    let profile = app.active_profile_id();
                                    let mut req =
                                        ConfirmRequest::new("Delete DNS record", &dname_del)
                                            .profile(profile)
                                            .target(ChangeTarget::new(
                                                ChangeTargetKind::Domain,
                                                None,
                                                &dname_del,
                                            ))
                                            .severity(Severity::Destructive)
                                            .summary(format!(
                                                "Removes the {rtype} record for \"{rname_del}\". Resolvers keep the old answer until its TTL expires."
                                            ))
                                            .changes(vec![FieldChange {
                                                label: format!("{rtype} {rname_del}"),
                                                from: Some(desc.clone()),
                                                to: None,
                                            }]);
                                    req.confirm_label = Some("Delete record".to_owned());
                                    on_intent(
                                        app,
                                        AppIntent::OpenConfirm(
                                            req,
                                            PendingMutation::DeleteDomainRecord {
                                                domain_name: dname_del.clone(),
                                                record_id: rid,
                                            },
                                        ),
                                    );
                                })
                                .build(k)
                                .key(format!("dns-del-rec-{rid}")),
                        ),
                );
            }
        }
        panel.child(tbl)
    } else {
        theme::empty_state(
            "Select a domain zone",
            "Select a domain zone on the left to manage records.",
            p,
        )
        .grow(1.0)
    };

    page.child(
        row()
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .gap(12.0)
            .child(zone_list)
            .child(records_panel),
    )
}
