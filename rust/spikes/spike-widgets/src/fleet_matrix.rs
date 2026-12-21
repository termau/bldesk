//! Tab 2: Dense Fleet Firewall Matrix using `rune_kit::Table` + `frozen_columns(2)` + `scroll_wide`.
//!
//! 12 fictional servers × (Server + Audit + 14+ distinct rule signature columns), horizontal and
//! vertical scrolling, sticky headers, pinned leading columns, sorting, and audit flag badges.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use rune::{Align, El, col, el, row, spacer, text};
use rune_kit::{
    Badge, BadgeVariant, Button, ButtonVariant, Cell, ControlSize, Kit, SortDir, Switch, Table,
    TableColumn, TableState, TableStyle,
};

use crate::firewall_logic::{
    AuditFlag, AuditLevel, CellState, FleetMatrix, audit_server, build_matrix, worst_level,
};
use crate::model::{FixtureServer, account_addresses};

pub struct FleetMatrixState {
    pub servers: Vec<FixtureServer>,
    pub matrix: FleetMatrix,
    pub audits: BTreeMap<u32, Vec<AuditFlag>>,
    pub only_flagged: bool,
    pub table: TableState,
    pub sort_col: String,
    pub sort_dir: SortDir,
    pub order: Vec<usize>,
    pub scroll_x_hint: f32,
}

impl FleetMatrixState {
    pub fn new(servers: Vec<FixtureServer>) -> Self {
        let acct_ips = account_addresses(&servers);
        let pairs: Vec<(u32, Option<&[crate::firewall_logic::FwRule]>)> =
            servers.iter().map(|s| (s.id, s.rules.as_deref())).collect();
        let matrix = build_matrix(&pairs);
        let mut audits = BTreeMap::new();
        for s in &servers {
            let flags = audit_server(s.rules.as_deref(), &acct_ips, &s.public_ips());
            audits.insert(s.id, flags);
        }
        let mut st = Self {
            servers,
            matrix,
            audits,
            only_flagged: false,
            table: TableState::new().key("fleet-matrix-table"),
            sort_col: "audit".to_owned(),
            sort_dir: SortDir::Ascending,
            order: Vec::new(),
            scroll_x_hint: 0.0,
        };
        st.recompute_order();
        st
    }

    pub fn recompute_order(&mut self) {
        let rank = |id: u32| -> u8 {
            match self.audits.get(&id).and_then(|f| worst_level(f)) {
                Some(AuditLevel::Red) => 0,
                Some(AuditLevel::Amber) => 1,
                Some(AuditLevel::Info) => 2,
                None => 3,
            }
        };
        let mut indices: Vec<usize> = (0..self.servers.len())
            .filter(|&i| {
                if !self.only_flagged {
                    return true;
                }
                let id = self.servers[i].id;
                self.audits.get(&id).is_some_and(|f| !f.is_empty())
            })
            .collect();
        let asc = self.sort_dir == SortDir::Ascending;
        indices.sort_by(|&a, &b| {
            let sa = &self.servers[a];
            let sb = &self.servers[b];
            let ord = match self.sort_col.as_str() {
                "server" => sa.name.cmp(sb.name),
                _ => rank(sa.id)
                    .cmp(&rank(sb.id))
                    .then_with(|| sa.name.cmp(sb.name)),
            };
            if asc { ord } else { ord.reverse() }
        });
        self.order = indices;
    }

    pub fn summary(&self) -> (usize, usize, usize) {
        let mut ssh_open = 0;
        let mut db_open = 0;
        let mut no_rules = 0;
        for s in &self.servers {
            let flags = self.audits.get(&s.id).map(Vec::as_slice).unwrap_or(&[]);
            if flags.iter().any(|f| f.code == "ssh-world") {
                ssh_open += 1;
            }
            if flags.iter().any(|f| f.code == "db-world") {
                db_open += 1;
            }
            if flags.iter().any(|f| f.code == "no-rules") {
                no_rules += 1;
            }
        }
        (ssh_open, db_open, no_rules)
    }

    pub fn set_sort(&mut self, col: &str, dir: SortDir) {
        self.sort_col = col.to_owned();
        self.sort_dir = dir;
        self.recompute_order();
    }

    pub fn scroll_x_by(&mut self, delta: f32) -> f32 {
        self.scroll_x_hint = (self.scroll_x_hint + delta).clamp(0.0, 1400.0);
        self.scroll_x_hint
    }

    #[allow(dead_code)]
    pub fn total_columns(&self) -> usize {
        2 + self.matrix.columns.len()
    }
}

pub fn view<S: 'static>(
    s: &S,
    get: fn(&S) -> &FleetMatrixState,
    get_mut: fn(&mut S) -> &mut FleetMatrixState,
    k: &Kit,
) -> El {
    let st = get(s);
    let c = &k.c;
    let (ssh_open, db_open, no_rules) = st.summary();
    let cols_meta = st.matrix.columns.clone();
    let col_count = cols_meta.len();
    let server_count = st.servers.len();

    let header = row()
        .key("mx-toolbar")
        .w_full()
        .gap(8.0)
        .center_y()
        .flex_wrap()
        .child(
            col()
                .grow(1.0)
                .min_w(180.0)
                .gap(2.0)
                .child(
                    text(format!(
                        "Fleet Firewall Matrix — {server_count} servers × {col_count} rule signatures"
                    ))
                    .font(k.ty.body_medium)
                    .color(c.text_strong)
                    .truncate(),
                )
                .child(
                    text("Server & Audit columns are frozen left (sticky). Scroll horizontally to reach every rule signature.")
                        .font(k.ty.small)
                        .color(c.text_muted)
                        .wrap(),
                ),
        )
        .child(
            Switch::new(st.only_flagged)
                .label("Only flagged")
                .on_toggle(move |app: &mut S| {
                    let st = get_mut(app);
                    st.only_flagged = !st.only_flagged;
                    st.recompute_order();
                })
                .build(k)
                .key("mx-only-flagged"),
        )
        .child(
            Button::new("◀ Scroll")
                .variant(ButtonVariant::Outline)
                .control_size(ControlSize::Small)
                .on_press(move |app: &mut S, tx: &mut rune::Tx| {
                    let x = get_mut(app).scroll_x_by(-240.0);
                    tx.scroll_to_x("fleet-matrix-table/viewport-scroll-area/viewport", x);
                })
                .build(k)
                .key("mx-scroll-left"),
        )
        .child(
            Button::new("Scroll ▶")
                .variant(ButtonVariant::Outline)
                .control_size(ControlSize::Small)
                .on_press(move |app: &mut S, tx: &mut rune::Tx| {
                    let x = get_mut(app).scroll_x_by(240.0);
                    tx.scroll_to_x("fleet-matrix-table/viewport-scroll-area/viewport", x);
                })
                .build(k)
                .key("mx-scroll-right"),
        );

    let chips = row()
        .key("mx-summary-chips")
        .w_full()
        .gap(8.0)
        .center_y()
        .flex_wrap()
        .child(
            Badge::new(format!(
                "{}/{} shown · {} rule cols",
                st.order.len(),
                server_count,
                col_count
            ))
            .variant(BadgeVariant::Neutral)
            .build(k),
        )
        .child(
            Badge::new(format!("SSH open: {ssh_open}"))
                .variant(BadgeVariant::Danger)
                .build(k),
        )
        .child(
            Badge::new(format!("DB open: {db_open}"))
                .variant(BadgeVariant::Warning)
                .build(k),
        )
        .child(
            Badge::new(format!("No rules: {no_rules}"))
                .variant(BadgeVariant::Warning)
                .build(k),
        )
        .child(spacer())
        .child(
            text(format!("scrollX target: {:.0}px", st.scroll_x_hint))
                .font(k.ty.mono)
                .color(c.text_faint),
        );

    let mut table_style = TableStyle::from_kit(k);
    table_style.row_height = 42.0;

    // Build rune_kit::Table with frozen leading Server + Audit columns and wide scrolling.
    let mut t = Table::new(
        move |app: &S| &get(app).table,
        move |app: &mut S| &mut get_mut(app).table,
        move |app: &S| get(app).order.len(),
        move |app: &S, i| {
            let idx = get(app).order[i];
            Cow::Owned(format!("srv-{}", get(app).servers[idx].id))
        },
    )
    .name("Fleet firewall comparison matrix")
    .style(table_style)
    .scroll_wide(true)
    .frozen_columns(2)
    .scroll_bar(true)
    .zebra(true)
    .column(
        TableColumn::new("server", "Server")
            .width(196.0)
            .min(165.0)
            .sortable()
            .row_header(true),
    )
    .column(
        TableColumn::new("audit", "Audit")
            .width(304.0)
            .min(240.0)
            .sortable(),
    );

    for cm in &cols_meta {
        let short_src = if cm.source == "any" {
            "0.0.0.0/0".to_owned()
        } else if cm.source.len() > 13 {
            format!("{}…", &cm.source[..12])
        } else {
            cm.source.clone()
        };
        let title = format!("{} {} ({short_src})", cm.protocol, cm.ports);
        t = t.column(
            TableColumn::new(cm.sig.clone(), title)
                .width(116.0)
                .min(100.0)
                .align(Align::Center),
        );
    }

    let ok_fg = c.success.fg;
    let err_fg = c.danger.fg;
    let warn_fg = c.warning.fg;
    let muted_fg = c.text_faint;
    let info_bg = c.info.bg;
    let info_fg = c.info.fg;
    let warn_bg = c.warning.bg;
    let danger_bg = c.danger.bg;
    let ok_bg = c.success.bg;
    let ty_small = k.ty.small;
    let ty_code = k.ty.mono;
    let r_sm = k.radius.sm;
    let all_sigs: BTreeSet<String> = cols_meta.iter().map(|m| m.sig.clone()).collect();

    let table_el = t
        .cell(move |app: &S, i, col_id| {
            let st = get(app);
            let srv = &st.servers[st.order[i]];
            match col_id {
                "server" => {
                    let ip = srv.public_ip.or(srv.private_ip).unwrap_or("—");
                    let n_rules = srv.rules.as_ref().map_or(0, Vec::len);
                    let level = st.audits.get(&srv.id).and_then(|f| worst_level(f));
                    let dot_color = match level {
                        Some(AuditLevel::Red) => err_fg,
                        Some(AuditLevel::Amber) => warn_fg,
                        _ => ok_fg,
                    };
                    Cell::el(
                        row()
                            .w_full()
                            .gap(6.0)
                            .center_y()
                            .child(
                                el().size(7.0, 7.0)
                                    .radius(4.0)
                                    .fill(dot_color)
                                    .shrink_by(0.0),
                            )
                            .child(
                                col()
                                    .min_w(0.0)
                                    .child(text(srv.name).font(ty_small).truncate())
                                    .child(
                                        text(format!("{ip} · {n_rules}r"))
                                            .font(ty_code)
                                            .color(muted_fg)
                                            .truncate(),
                                    ),
                            ),
                    )
                    .label(format!("{} {ip}", srv.name))
                }
                "audit" => {
                    let flags = st.audits.get(&srv.id).map(Vec::as_slice).unwrap_or(&[]);
                    if flags.is_empty() {
                        return Cell::el(
                            el().px(6.0)
                                .py(2.0)
                                .radius(r_sm)
                                .fill(ok_bg)
                                .child(text("OK").font(ty_small).color(ok_fg)),
                        )
                        .label("No findings");
                    }
                    let mut strip = row().w_full().gap(4.0).center_y();
                    let label_joined = flags
                        .iter()
                        .map(|f| f.text.as_str())
                        .collect::<Vec<_>>()
                        .join(", ");
                    for f in flags.iter().take(2) {
                        let (bg, fg) = match f.level {
                            AuditLevel::Red => (danger_bg, err_fg),
                            AuditLevel::Amber => (warn_bg, warn_fg),
                            AuditLevel::Info => (info_bg, info_fg),
                        };
                        strip =
                            strip.child(el().px(5.0).py(1.0).radius(r_sm).fill(bg).child(
                                text(f.text.clone()).font(ty_small).color(fg).single_line(),
                            ));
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
                    let state = st
                        .matrix
                        .cells
                        .get(&srv.id)
                        .and_then(|row_map| row_map.get(sig))
                        .copied();
                    match state {
                        Some(CellState::Accept) => {
                            Cell::text("✓").mono().color(ok_fg).label("accept")
                        }
                        Some(CellState::Drop) => Cell::text("✕").mono().color(err_fg).label("drop"),
                        Some(CellState::Mixed) => {
                            Cell::text("±").mono().color(warn_fg).label("mixed")
                        }
                        None => Cell::text("·").mono().color(muted_fg).label("absent"),
                    }
                }
                _ => Cell::text("·").muted(),
            }
        })
        .on_sort(move |app: &mut S, col_id, dir, _| {
            get_mut(app).set_sort(col_id, dir);
        })
        .build(s, k)
        .grow(1.0)
        .min_h(0.0);

    let frame = el()
        .key("mx-table-frame")
        .w_full()
        .grow(1.0)
        .min_h(160.0)
        .radius(k.radius.md)
        .fill(c.bg_base)
        .border(1.0, c.border_weak)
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
            text("Widget: rune_kit::Table (scroll_wide + frozen_columns(2) + scroll_bar)")
                .font(k.ty.small)
                .color(c.text_faint),
        );

    col()
        .key("mx-root")
        .w_full()
        .h_full()
        .min_h(0.0)
        .gap(10.0)
        .child(header)
        .child(chips)
        .child(frame)
        .child(legend)
}
