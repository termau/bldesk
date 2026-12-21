//! Fleet Firewall Matrix (`FirewallMatrix.tsx`) using `rune_kit::Table` + `scroll_wide(true)`
//! + `frozen_columns(2)` (`Server`, `Audit`).
//!
//! Includes Spike 2 polish fix: widened `Audit` column (`336pt` width / `272pt` min) so audit
//! pills never clip at `1024×680 @ 80%`.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use bldesk_core::api::schema::{FwRule, NetworkType, Server};
use bldesk_core::confirm::{ChangeTarget, ConfirmRequest, DiffLine, DiffLineKind, Severity};
use bldesk_core::firewall::{
    AuditCode, AuditFlag, AuditLevel, CellState, FirewallRule, FirewallRuleLike, Matrix, NetworkV4,
    ServerNetworkInfo, audit_server, build_matrix, describe_firewall_rule, diff_lines,
    public_addresses_of, rule_count, worst_level,
};
use bldesk_core::tags::{ServerGroup, TargetServer, effective_groups, resolve_group, tags_of};
use rune::{Align, El, col, el, row, spacer, text};
use rune_kit::{
    Button, ButtonVariant, Cell, ControlSize, Kit, Select, SelectOption, SelectState, SortDir,
    Switch, Table, TableColumn, TableState, TableStyle,
};

use crate::icons::{UiIcon, ui_icon};
use crate::state::{AppIntent, AppState, PendingMutation};
use crate::theme::{self, ThemePalette};
use crate::views::network::firewall::{FirewallViewState, to_confirm_diff};

struct RuleWrap(FirewallRule);

impl FirewallRuleLike for RuleWrap {
    fn action(&self) -> Option<&str> {
        Some(self.0.action.as_str())
    }
    fn protocol(&self) -> Option<&str> {
        Some(self.0.protocol.as_str())
    }
    fn source_addresses(&self) -> Option<&[String]> {
        Some(&self.0.source_addresses)
    }
    fn destination_addresses(&self) -> Option<&[String]> {
        Some(&self.0.destination_addresses)
    }
    fn destination_ports(&self) -> Option<&[String]> {
        self.0.destination_ports.as_deref()
    }
    fn description(&self) -> Option<&str> {
        self.0.description.as_deref()
    }
}

pub struct FirewallMatrixState {
    pub only_flagged: bool,
    pub group_id: String,
    pub group_select: SelectState,
    pub table: TableState,
    pub sort_col: String,
    pub sort_dir: SortDir,
    pub scroll_x_hint: f32,
    // Copy ruleset wizard
    pub copy_open: bool,
    pub copy_source_id: Option<i64>,
    pub copy_source_select: SelectState,
    pub copy_target_ids: BTreeSet<i64>,
    pub copy_error: Option<String>,
}

impl Default for FirewallMatrixState {
    fn default() -> Self {
        Self {
            only_flagged: false,
            group_id: "all".to_owned(),
            group_select: SelectState::default(),
            table: TableState::new().key("fleet-matrix-table"),
            sort_col: "audit".to_owned(),
            sort_dir: SortDir::Ascending,
            scroll_x_hint: 0.0,
            copy_open: false,
            copy_source_id: None,
            copy_source_select: SelectState::default(),
            copy_target_ids: BTreeSet::new(),
            copy_error: None,
        }
    }
}

pub struct MatrixSnapshot {
    pub scoped_ids: Vec<i64>,
    pub matrix: Matrix,
    pub audits: BTreeMap<i64, Vec<AuditFlag>>,
    pub ssh_open: usize,
    pub db_open: usize,
    pub no_rules: usize,
    pub unreadable: usize,
    pub groups: Vec<ServerGroup>,
}

fn server_net_info(s: &Server) -> ServerNetworkInfo {
    let v4 = s
        .networks
        .v4
        .iter()
        .map(|n| NetworkV4 {
            ip_address: n.ip_address.clone(),
            network_type: match n.r#type {
                NetworkType::Public => "public".to_owned(),
                NetworkType::Private => "private".to_owned(),
            },
        })
        .collect();
    ServerNetworkInfo {
        v4: Some(v4),
        failover_ips: s.failover_ips.clone(),
    }
}

pub fn build_snapshot(state: &AppState) -> MatrixSnapshot {
    let target_servers: Vec<TargetServer> = state
        .fleet
        .servers
        .iter()
        .map(|s| {
            let mut ts = TargetServer::new(s.id, &s.name)
                .with_status(format!("{:?}", s.status).to_ascii_lowercase());
            for n in &s.networks.v4 {
                if n.r#type == NetworkType::Public {
                    ts = ts.with_public_ip(&n.ip_address);
                }
            }
            ts
        })
        .collect();

    let groups = effective_groups(&[], &state.tags);
    let mx = &state.network.firewall.matrix;
    let active_group = groups.iter().find(|g| g.id == mx.group_id);
    let scoped_server_ids: BTreeSet<i64> = if let Some(g) = active_group {
        resolve_group(g, &target_servers, &state.tags)
            .into_iter()
            .map(|t| t.id)
            .collect()
    } else {
        state.fleet.servers.iter().map(|s| s.id).collect()
    };

    let mut account_ips = BTreeSet::new();
    for s in &state.fleet.servers {
        for n in &s.networks.v4 {
            account_ips.insert(n.ip_address.clone());
        }
    }

    let mut core_map: BTreeMap<i64, Option<Vec<RuleWrap>>> = BTreeMap::new();
    let mut audits: BTreeMap<i64, Vec<AuditFlag>> = BTreeMap::new();
    let mut ssh_open = 0;
    let mut db_open = 0;
    let mut no_rules = 0;
    let mut unreadable = 0;

    for s in &state.fleet.servers {
        if !scoped_server_ids.contains(&s.id) {
            continue;
        }
        let opt_api = state.fleet.server_firewalls.get(&s.id);
        let pub_addrs = public_addresses_of(&server_net_info(s));
        match opt_api {
            Some(rules) => {
                let wraps: Vec<RuleWrap> = rules
                    .iter()
                    .map(|r| RuleWrap(FirewallViewState::api_to_core(r)))
                    .collect();
                let flags = audit_server(Some(&wraps), &account_ips, pub_addrs.as_deref());
                if flags.iter().any(|f| f.code == AuditCode::SshWorld) {
                    ssh_open += 1;
                }
                if flags.iter().any(|f| f.code == AuditCode::DbWorld) {
                    db_open += 1;
                }
                if flags.iter().any(|f| f.code == AuditCode::NoRules) {
                    no_rules += 1;
                }
                audits.insert(s.id, flags);
                core_map.insert(s.id, Some(wraps));
            }
            None => {
                let flags = audit_server::<RuleWrap>(None, &account_ips, pub_addrs.as_deref());
                unreadable += 1;
                audits.insert(s.id, flags);
                core_map.insert(s.id, None);
            }
        }
    }

    let matrix = build_matrix(&core_map);

    let mut scoped_ids: Vec<i64> = state
        .fleet
        .servers
        .iter()
        .filter(|s| scoped_server_ids.contains(&s.id))
        .filter(|s| {
            if !mx.only_flagged {
                return true;
            }
            audits.get(&s.id).is_some_and(|f| !f.is_empty())
        })
        .map(|s| s.id)
        .collect();

    let asc = mx.sort_dir == SortDir::Ascending;
    let rank = |id: i64| -> u8 {
        match audits.get(&id).and_then(|f| worst_level(f)) {
            Some(AuditLevel::Red) => 0,
            Some(AuditLevel::Amber) => 1,
            Some(AuditLevel::Info) => 2,
            None => 3,
        }
    };
    scoped_ids.sort_by(|&a, &b| {
        let sa = state.fleet.server(a).map(|s| s.name.as_str()).unwrap_or("");
        let sb = state.fleet.server(b).map(|s| s.name.as_str()).unwrap_or("");
        let ord = match mx.sort_col.as_str() {
            "server" => sa.cmp(sb),
            _ => rank(a).cmp(&rank(b)).then_with(|| sa.cmp(sb)),
        };
        if asc { ord } else { ord.reverse() }
    });

    MatrixSnapshot {
        scoped_ids,
        matrix,
        audits,
        ssh_open,
        db_open,
        no_rules,
        unreadable,
        groups,
    }
}

/// Builds per-target LCS diffs for the ruleset copy wizard.
pub fn build_copy_plan(
    source_name: &str,
    source_rules: &[FwRule],
    targets: &[(i64, String, Vec<FwRule>)],
    profile_id: &str,
) -> Result<(ConfirmRequest, Vec<PendingMutation>), String> {
    if source_rules.is_empty() {
        return Err(format!(
            "{source_name} has no rules, so copying it would remove every rule on the selected servers. Nothing was changed."
        ));
    }
    if targets.is_empty() {
        return Err("Select at least one target server with readable rules.".to_owned());
    }
    let core_src: Vec<FirewallRule> = source_rules
        .iter()
        .map(FirewallViewState::api_to_core)
        .collect();
    let outgoing: Vec<_> = core_src
        .iter()
        .map(FirewallViewState::core_to_request)
        .collect();
    let after_lines: Vec<String> = core_src.iter().map(|r| describe_firewall_rule(r)).collect();

    let mut combined: Vec<DiffLine> = Vec::new();
    let mut mutations = Vec::new();
    for (tid, tname, trules) in targets {
        let before_lines: Vec<String> = trules
            .iter()
            .map(|r| describe_firewall_rule(&FirewallViewState::api_to_core(r)))
            .collect();
        let d = diff_lines(&before_lines, &after_lines);
        combined.push(DiffLine {
            kind: DiffLineKind::Context,
            text: format!("── {tname} (#{tid}) ──"),
        });
        combined.extend(to_confirm_diff(d));
        mutations.push(PendingMutation::UpdateFirewall {
            server_id: *tid,
            rules: outgoing.clone(),
        });
    }

    let first_id = targets[0].0;
    let first_name = format!(
        "{} server{}",
        targets.len(),
        if targets.len() == 1 { "" } else { "s" }
    );
    let mut req = ConfirmRequest::new("Copy firewall rules", &first_name)
        .profile(profile_id)
        .target(ChangeTarget::server(first_id, &first_name))
        .severity(Severity::Destructive)
        .summary(format!(
            "Replaces the rule list on each selected server with the {} from {source_name}.",
            rule_count(after_lines.len())
        ))
        .notes(vec![
            "Each server is written separately and recorded separately in History, so a failure on one does not affect the others."
                .to_owned(),
        ])
        .diff(combined);
    req.confirm_label = Some(format!(
        "Write to {} server{}",
        targets.len(),
        if targets.len() == 1 { "" } else { "s" }
    ));
    req.help_slug = Some("firewall#copy-a-ruleset".to_owned());
    Ok((req, mutations))
}

pub fn view(
    state: &AppState,
    p: &ThemePalette,
    k: &Kit,
    layer: &mut Vec<El>,
    on_intent: fn(&mut AppState, AppIntent),
) -> El {
    let snap = build_snapshot(state);
    let mx = &state.network.firewall.matrix;
    let c = &k.c;

    let mut group_opts = vec![SelectOption::new(
        "all",
        format!("All servers ({})", state.fleet.servers.len()),
    )];
    for g in &snap.groups {
        group_opts.push(SelectOption::new(g.id.clone(), format!("@{}", g.name)));
    }
    let group_picker = Select::options("mx-group-filter", group_opts)
        .label("Group / tag filter")
        .current(Some(mx.group_id.as_str()))
        .width(190.0)
        .open_state(&mx.group_select, |app: &mut AppState| {
            &mut app.network.firewall.matrix.group_select
        })
        .on_choose(|app: &mut AppState, val: &str, _| {
            app.network.firewall.matrix.group_id = val.to_owned();
        })
        .build(k, layer);

    let toolbar = row()
        .key("mx-toolbar")
        .w_full()
        .gap(8.0)
        .center_y()
        .flex_wrap()
        .child(group_picker)
        .child(
            theme::secondary_icon_btn("mx-new-group-hint", UiIcon::Plus, "New group", p).on_press(
                move |app: &mut AppState| {
                    on_intent(app, AppIntent::OpenHelp("firewall#fleet-matrix".to_owned()));
                },
            ),
        )
        .child(
            Switch::new(mx.only_flagged)
                .label("Only flagged")
                .on_toggle(|app: &mut AppState| {
                    let st = &mut app.network.firewall.matrix;
                    st.only_flagged = !st.only_flagged;
                })
                .build(k)
                .key("mx-only-flagged"),
        )
        .child(spacer())
        .child(
            theme::secondary_icon_btn("mx-copy-open", UiIcon::Copy, "Copy ruleset…", p)
                .opacity(if state.fleet.servers.len() < 2 {
                    0.5
                } else {
                    1.0
                })
                .on_press(|app: &mut AppState| {
                    if app.fleet.servers.len() < 2 {
                        return;
                    }
                    let st = &mut app.network.firewall.matrix;
                    st.copy_open = !st.copy_open;
                    st.copy_error = None;
                }),
        )
        .child(
            theme::secondary_icon_btn("mx-refresh", UiIcon::Refresh, "Refresh", p).on_press(
                move |app: &mut AppState| {
                    on_intent(app, AppIntent::RefreshFleet);
                },
            ),
        );

    let mut chips = row()
        .key("mx-summary-chips")
        .w_full()
        .gap(8.0)
        .center_y()
        .flex_wrap()
        .child(
            el().px(9.0)
                .py(3.0)
                .radius(6.0)
                .fill(p.surface)
                .border(1.0, p.border)
                .shrink()
                .child(
                    text(format!(
                        "{} server{} · {} distinct rule{}",
                        snap.scoped_ids.len(),
                        if snap.scoped_ids.len() == 1 { "" } else { "s" },
                        snap.matrix.columns.len(),
                        if snap.matrix.columns.len() == 1 {
                            ""
                        } else {
                            "s"
                        }
                    ))
                    .font(theme::font::LABEL)
                    .color(p.text),
                ),
        )
        .child(
            text(format!(
                "{} rule columns — Shift + wheel, drag the bar, or",
                snap.matrix.columns.len()
            ))
            .font(theme::font::SMALL)
            .color(p.text_muted),
        )
        .child(
            Button::new("‹")
                .variant(ButtonVariant::Outline)
                .control_size(ControlSize::Mini)
                .on_press(|app: &mut AppState, tx: &mut rune::Tx| {
                    let x = (app.network.firewall.matrix.scroll_x_hint - 240.0).clamp(0.0, 2000.0);
                    app.network.firewall.matrix.scroll_x_hint = x;
                    tx.scroll_to_x("fleet-matrix-table/viewport-scroll-area/viewport", x);
                })
                .build(k)
                .key("mx-scroll-left"),
        )
        .child(
            Button::new("›")
                .variant(ButtonVariant::Outline)
                .control_size(ControlSize::Mini)
                .on_press(|app: &mut AppState, tx: &mut rune::Tx| {
                    let x = (app.network.firewall.matrix.scroll_x_hint + 240.0).clamp(0.0, 2000.0);
                    app.network.firewall.matrix.scroll_x_hint = x;
                    tx.scroll_to_x("fleet-matrix-table/viewport-scroll-area/viewport", x);
                })
                .build(k)
                .key("mx-scroll-right"),
        )
        .child(
            text("Server and Audit stay put.")
                .font(theme::font::SMALL)
                .color(p.text_muted),
        );
    if snap.ssh_open > 0 {
        chips = chips.child(theme::status_pill(
            format!("SSH open: {}", snap.ssh_open),
            p.danger,
            p.danger_soft,
            p.danger_border,
        ));
    }
    if snap.db_open > 0 {
        chips = chips.child(theme::status_pill(
            format!("DB open: {}", snap.db_open),
            p.warning,
            p.warning_soft,
            p.warning_border,
        ));
    }
    if snap.no_rules > 0 {
        chips = chips.child(theme::status_pill(
            format!("No rules: {}", snap.no_rules),
            p.warning,
            p.warning_soft,
            p.warning_border,
        ));
    }
    if snap.unreadable > 0 {
        chips = chips.child(theme::status_pill(
            format!("{} unreadable", snap.unreadable),
            p.warning,
            p.warning_soft,
            p.warning_border,
        ));
    }

    let mut root = col()
        .key("mx-root")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(10.0)
        .child(toolbar)
        .child(chips);

    if mx.copy_open {
        root = root.child(view_copy_wizard(state, p, k, layer, on_intent));
    }

    // Build Table with scroll_wide(true) + frozen_columns(2) (Server, Audit).
    // Polish fix from Spike 2: widen Audit column to 336pt (min 272pt) so badges never clip at 1024×680 @ 80%.
    let mut table_style = TableStyle::from_kit(k);
    table_style.row_height = 48.0;

    let cols_meta = snap.matrix.columns.clone();
    let order_ids = snap.scoped_ids.clone();
    let all_sigs: BTreeSet<String> = cols_meta.iter().map(|m| m.sig.clone()).collect();
    let audits = snap.audits;
    let cells = snap.matrix.cells;

    let mut t = Table::new(
        |app: &AppState| &app.network.firewall.matrix.table,
        |app: &mut AppState| &mut app.network.firewall.matrix.table,
        {
            let len = order_ids.len();
            move |_: &AppState| len
        },
        {
            let ids = order_ids.clone();
            move |_: &AppState, i| Cow::Owned(format!("mx-srv-{}", ids[i]))
        },
    )
    .name("Fleet firewall comparison matrix")
    .style(table_style)
    .scroll_wide(true)
    .frozen_columns(2)
    .scroll_bar(true)
    .zebra(false)
    .column(
        TableColumn::new("server", "Server")
            .width(204.0)
            .min(176.0)
            .sortable()
            .row_header(true),
    )
    .column(
        TableColumn::new("audit", "Audit")
            .width(336.0)
            .min(272.0)
            .sortable(),
    );

    for cm in &cols_meta {
        let short_src = if cm.source == "any" {
            "any".to_owned()
        } else if cm.source.len() > 16 {
            format!("{}…", &cm.source[..15])
        } else {
            cm.source.clone()
        };
        let title = format!("{} {}  ← {short_src}", cm.protocol, cm.ports);
        t = t.column(
            TableColumn::new(cm.sig.clone(), title)
                .width(148.0)
                .min(124.0)
                .align(Align::Center),
        );
    }

    let ok_fg = c.success.fg;
    let err_fg = c.danger.fg;
    let warn_fg = c.warning.fg;
    let text_fg = p.text;
    let muted_fg = c.text_faint;
    let info_bg = c.info.bg;
    let info_fg = c.info.fg;
    let warn_bg = c.warning.bg;
    let danger_bg = c.danger.bg;
    let ok_bg = c.success.bg;
    let info_border = c.info.border;
    let warn_border = c.warning.border;
    let danger_border = c.danger.border;
    let _ = ok_bg;
    let ty_small = k.ty.small;
    let ty_code = k.ty.mono;
    let ty_label = theme::font::LABEL;

    let table_el = t
        .cell(move |app: &AppState, i, col_id| {
            let sid = order_ids[i];
            let srv = app.fleet.server(sid);
            match col_id {
                "server" => {
                    let name = srv.map(|s| s.name.as_str()).unwrap_or("Unknown");
                    let ip = srv
                        .and_then(|s| s.networks.v4.first())
                        .map(|n| n.ip_address.as_str())
                        .unwrap_or("—");
                    let rules_lbl = app
                        .fleet
                        .server_firewalls
                        .get(&sid)
                        .map(|r| rule_count(r.len()))
                        .unwrap_or_else(|| "unreadable".to_owned());
                    let tags = tags_of(&app.tags, sid);
                    let tag_suffix = if tags.is_empty() {
                        String::new()
                    } else {
                        format!(" · @{}", tags.join(", @"))
                    };
                    let level = audits.get(&sid).and_then(|f| worst_level(f));
                    let dot_color = match level {
                        Some(AuditLevel::Red) => err_fg,
                        Some(AuditLevel::Amber) => warn_fg,
                        _ => ok_fg,
                    };
                    Cell::el(
                        row()
                            .w_full()
                            .gap(7.0)
                            .center_y()
                            .child(theme::status_dot(dot_color, 7.0))
                            .child(
                                col()
                                    .min_w(0.0)
                                    .gap(1.0)
                                    .child(
                                        text(name.to_owned())
                                            .font(ty_label)
                                            .color(text_fg)
                                            .truncate(),
                                    )
                                    .child(
                                        text(format!("{ip} · {rules_lbl}{tag_suffix}"))
                                            .font(ty_code)
                                            .color(muted_fg)
                                            .truncate(),
                                    ),
                            ),
                    )
                    .label(format!("{name} {ip}"))
                }
                "audit" => {
                    let flags = audits.get(&sid).map(Vec::as_slice).unwrap_or(&[]);
                    if flags.is_empty() {
                        return Cell::el(text("no findings").font(ty_small).color(ok_fg))
                            .label("no findings");
                    }
                    let mut strip = row().w_full().gap(5.0).center_y();
                    let label_joined = flags
                        .iter()
                        .map(|f| f.text.as_str())
                        .collect::<Vec<_>>()
                        .join(", ");
                    for f in flags.iter().take(2) {
                        let (fg, bg, border) = match f.level {
                            AuditLevel::Red => (err_fg, danger_bg, danger_border),
                            AuditLevel::Amber => (warn_fg, warn_bg, warn_border),
                            AuditLevel::Info => (info_fg, info_bg, info_border),
                        };
                        strip = strip.child(theme::status_pill(f.text.clone(), fg, bg, border));
                    }
                    if flags.len() > 2 {
                        strip = strip.child(
                            text(format!("+{}", flags.len() - 2))
                                .font(ty_small)
                                .color(muted_fg),
                        );
                    }
                    Cell::el(strip).label(label_joined)
                }
                sig if all_sigs.contains(sig) => {
                    let state = cells
                        .get(&sid)
                        .and_then(|row_map| row_map.get(sig))
                        .copied();
                    match state {
                        Some(CellState::Accept) => {
                            Cell::el(ui_icon(UiIcon::Check, 14.0, ok_fg)).label("accept")
                        }
                        Some(CellState::Drop) => {
                            Cell::el(ui_icon(UiIcon::X, 14.0, err_fg)).label("drop")
                        }
                        Some(CellState::Mixed) => {
                            Cell::text("±").mono().color(warn_fg).label("mixed")
                        }
                        None => Cell::text("·").mono().color(muted_fg).label("absent"),
                    }
                }
                _ => Cell::text("·").muted(),
            }
        })
        .on_sort(|app: &mut AppState, col_id, dir, _| {
            app.network.firewall.matrix.sort_col = col_id.to_owned();
            app.network.firewall.matrix.sort_dir = dir;
        })
        .build(state, k)
        .grow(1.0)
        .min_h(0.0);

    let frame = el()
        .key("mx-table-frame")
        .w_full()
        .grow(1.0)
        .min_h(160.0)
        .radius(k.radius.md)
        .fill(p.surface)
        .border(1.0, p.border)
        .clip_rounded(k.radius.md)
        .child(table_el);

    let legend = row()
        .key("mx-legend")
        .w_full()
        .gap(12.0)
        .center_y()
        .flex_wrap()
        .child(text("✓ accept").font(k.ty.small).color(c.success.fg))
        .child(text("✕ drop").font(k.ty.small).color(c.danger.fg))
        .child(text("± mixed").font(k.ty.small).color(c.warning.fg))
        .child(text("· absent").font(k.ty.small).color(c.text_faint))
        .child(spacer())
        .child(
            text("Server and Audit stay put. Double-click a row to edit that server.")
                .font(k.ty.small)
                .color(c.text_muted),
        );

    root.child(frame).child(legend)
}

fn view_copy_wizard(
    state: &AppState,
    p: &ThemePalette,
    k: &Kit,
    layer: &mut Vec<El>,
    on_intent: fn(&mut AppState, AppIntent),
) -> El {
    let mx = &state.network.firewall.matrix;
    let src_opts: Vec<SelectOption> = state
        .fleet
        .servers
        .iter()
        .map(|s| {
            let lbl = match state.fleet.server_firewalls.get(&s.id) {
                Some(r) => format!("{} ({})", s.name, rule_count(r.len())),
                None => format!("{} (unreadable)", s.name),
            };
            SelectOption::new(s.id.to_string(), lbl)
        })
        .collect();
    let src_str = mx.copy_source_id.map(|id| id.to_string());
    let src_picker = Select::options("mx-copy-source", src_opts)
        .label("Source server")
        .placeholder("choose a source…")
        .current(src_str.as_deref())
        .width(220.0)
        .open_state(&mx.copy_source_select, |app: &mut AppState| {
            &mut app.network.firewall.matrix.copy_source_select
        })
        .on_choose(|app: &mut AppState, val: &str, _| {
            let id = val.parse().ok();
            let st = &mut app.network.firewall.matrix;
            st.copy_source_id = id;
            if let Some(sid) = id {
                st.copy_target_ids.remove(&sid);
            }
            st.copy_error = None;
        })
        .build(k, layer);

    let mut targets_row = row().w_full().gap(6.0).flex_wrap();
    for s in &state.fleet.servers {
        if Some(s.id) == mx.copy_source_id {
            continue;
        }
        let sid = s.id;
        let readable = state.fleet.server_firewalls.contains_key(&sid);
        let checked = mx.copy_target_ids.contains(&sid);
        targets_row = targets_row.child(
            Button::new(format!(
                "{} {}{}",
                if checked { "☑" } else { "☐" },
                s.name,
                if readable { "" } else { " (unreadable)" }
            ))
            .variant(if checked {
                ButtonVariant::Contrast
            } else {
                ButtonVariant::Outline
            })
            .control_size(ControlSize::Mini)
            .disabled(!readable)
            .on_press(move |app: &mut AppState| {
                let set = &mut app.network.firewall.matrix.copy_target_ids;
                if set.contains(&sid) {
                    set.remove(&sid);
                } else {
                    set.insert(sid);
                }
            })
            .build(k),
        );
    }

    let mut card = theme::card(p)
        .key("mx-copy-panel")
        .gap(8.0)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .flex_wrap()
                .child(
                    text("Copy the rules of")
                        .font(k.ty.small)
                        .color(p.text_muted),
                )
                .child(src_picker)
                .child(text("to:").font(k.ty.small).color(p.text_muted)),
        )
        .child(targets_row);

    if let Some(err) = &mx.copy_error {
        card = card.child(theme::error_banner("Copy ruleset", Some(err), p));
    }

    let target_count = mx.copy_target_ids.len();
    card.child(
        row()
            .w_full()
            .gap(8.0)
            .child(
                Button::new(format!(
                    "Review diff for {target_count} server{}…",
                    if target_count == 1 { "" } else { "s" }
                ))
                .variant(ButtonVariant::Contrast)
                .control_size(ControlSize::Small)
                .disabled(mx.copy_source_id.is_none() || target_count == 0)
                .on_press(move |app: &mut AppState| {
                    let Some(src_id) = app.network.firewall.matrix.copy_source_id else {
                        return;
                    };
                    let Some(src_rules) = app.fleet.server_firewalls.get(&src_id).cloned() else {
                        app.network.firewall.matrix.copy_error =
                            Some("Source server rules could not be read.".to_owned());
                        return;
                    };
                    let src_name = app
                        .fleet
                        .server(src_id)
                        .map(|s| s.name.clone())
                        .unwrap_or_else(|| format!("#{src_id}"));
                    let targets: Vec<(i64, String, Vec<FwRule>)> = app
                        .network
                        .firewall
                        .matrix
                        .copy_target_ids
                        .iter()
                        .filter_map(|&tid| {
                            let tr = app.fleet.server_firewalls.get(&tid)?.clone();
                            let tname = app
                                .fleet
                                .server(tid)
                                .map(|s| s.name.clone())
                                .unwrap_or_else(|| format!("#{tid}"));
                            Some((tid, tname, tr))
                        })
                        .collect();
                    let profile = app.active_profile_id();
                    match build_copy_plan(&src_name, &src_rules, &targets, &profile) {
                        Ok((req, mut muts)) => {
                            if let Some(first) = muts.drain(..).next() {
                                app.network.firewall.matrix.copy_open = false;
                                on_intent(app, AppIntent::OpenConfirm(req, first));
                            }
                        }
                        Err(e) => app.network.firewall.matrix.copy_error = Some(e),
                    }
                })
                .build(k)
                .key("mx-copy-review"),
            )
            .child(
                Button::new("Close")
                    .variant(ButtonVariant::Ghost)
                    .control_size(ControlSize::Small)
                    .on_press(|app: &mut AppState| {
                        app.network.firewall.matrix.copy_open = false;
                    })
                    .build(k),
            ),
    )
}
