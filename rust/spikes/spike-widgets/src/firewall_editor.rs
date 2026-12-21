//! Tab 1: Firewall Rule Editor using `rune_kit::SortableList` + `SortableItem::with_handle`.
//!
//! Ordered IPv4 first-match rules edited in place with drag-handle reorder, Up/Down buttons,
//! add/remove/undo row, validation, dirty-state diff preview, and explicit "Save changes".

use rune::{Align, Color, El, TextEdit, col, el, row, spacer, text};
use rune_kit::{
    Badge, BadgeVariant, Button, ButtonVariant, Callout, CalloutVariant, ControlSize, Kit, Select,
    SelectOption, SelectState, SortableDragPresentation, SortableItem, SortableList, SortableState,
    TextInput,
};

use crate::firewall_logic::{
    ANY_ADDRESS, DiffKind, FwRule, Protocol, RuleAction, describe_rule, diff_lines, insert_rule,
    split_list, validate_rule_fields,
};

const PROTO_OPTS: [(&str, &str); 4] = [
    ("tcp", "TCP"),
    ("udp", "UDP"),
    ("icmp", "ICMP"),
    ("all", "ALL"),
];

const ACTION_OPTS: [(&str, &str); 2] = [("accept", "Accept"), ("drop", "Drop")];

pub struct DraftRow {
    pub id: u64,
    pub original: Option<FwRule>,
    pub protocol: Protocol,
    pub action: RuleAction,
    pub sources: TextEdit,
    pub destinations: TextEdit,
    pub ports: TextEdit,
    pub description: TextEdit,
    pub proto_select: SelectState,
    pub action_select: SelectState,
    pub removed: bool,
}

impl DraftRow {
    pub fn from_rule(id: u64, rule: FwRule) -> Self {
        Self {
            id,
            protocol: rule.protocol,
            action: rule.action,
            sources: TextEdit::new(rule.source_addresses.join(", ")),
            destinations: TextEdit::new(rule.destination_addresses.join(", ")),
            ports: TextEdit::new(rule.destination_ports.join(", ")),
            description: TextEdit::new(rule.description.clone()),
            proto_select: SelectState::default(),
            action_select: SelectState::default(),
            original: Some(rule),
            removed: false,
        }
    }

    pub fn new_blank(id: u64, rule: FwRule) -> Self {
        Self {
            id,
            protocol: rule.protocol,
            action: rule.action,
            sources: TextEdit::new(rule.source_addresses.join(", ")),
            destinations: TextEdit::new(rule.destination_addresses.join(", ")),
            ports: TextEdit::new(rule.destination_ports.join(", ")),
            description: TextEdit::new(rule.description.clone()),
            proto_select: SelectState::default(),
            action_select: SelectState::default(),
            original: None,
            removed: false,
        }
    }

    pub fn to_rule(&self) -> FwRule {
        FwRule {
            action: self.action,
            protocol: self.protocol,
            source_addresses: split_list(&self.sources.text),
            destination_addresses: split_list(&self.destinations.text),
            destination_ports: if self.protocol == Protocol::Icmp {
                Vec::new()
            } else {
                split_list(&self.ports.text)
            },
            description: self.description.text.trim().to_owned(),
        }
    }

    pub fn is_added(&self) -> bool {
        self.original.is_none()
    }

    pub fn is_edited(&self) -> bool {
        let Some(orig) = &self.original else {
            return true;
        };
        let cur = self.to_rule();
        cur.action != orig.action
            || cur.protocol != orig.protocol
            || cur.source_addresses != orig.source_addresses
            || cur.destination_addresses != orig.destination_addresses
            || cur.destination_ports != orig.destination_ports
            || cur.description != orig.description.trim()
    }

    pub fn has_problem(&self) -> Option<String> {
        if self.removed {
            return None;
        }
        let problems = validate_rule_fields(
            self.protocol,
            &self.sources.text,
            &self.destinations.text,
            &self.ports.text,
            &self.description.text,
            self.original.as_ref(),
        );
        if problems.is_empty() {
            None
        } else {
            Some(problems.summary())
        }
    }
}

pub struct FirewallEditorState {
    pub saved: Vec<FwRule>,
    pub rows: Vec<DraftRow>,
    pub next_id: u64,
    pub saved_version: u32,
    pub show_diff: bool,
    pub sortable: SortableState,
    pub last_status: Option<String>,
}

impl FirewallEditorState {
    pub fn new(initial: Vec<FwRule>) -> Self {
        let mut next_id = 1u64;
        let rows = initial
            .iter()
            .cloned()
            .map(|r| {
                let id = next_id;
                next_id += 1;
                DraftRow::from_rule(id, r)
            })
            .collect();
        Self {
            saved: initial,
            rows,
            next_id,
            saved_version: 1,
            show_diff: false,
            sortable: SortableState::new(),
            last_status: None,
        }
    }

    pub fn pending_counts(&self) -> (usize, usize, usize, bool) {
        let mut added = 0;
        let mut edited = 0;
        let mut removed = 0;
        let mut kept_orig_ids = Vec::new();
        for r in &self.rows {
            if r.removed {
                if r.original.is_some() {
                    removed += 1;
                }
            } else if r.is_added() {
                added += 1;
            } else {
                kept_orig_ids.push(r.id);
                if r.is_edited() {
                    edited += 1;
                }
            }
        }
        let reordered = kept_orig_ids.windows(2).any(|w| w[0] > w[1]);
        (added, edited, removed, reordered)
    }

    pub fn is_dirty(&self) -> bool {
        let (a, e, r, ord) = self.pending_counts();
        a > 0 || e > 0 || r > 0 || ord
    }

    pub fn problem_count(&self) -> usize {
        self.rows
            .iter()
            .filter(|r| r.has_problem().is_some())
            .count()
    }

    pub fn pending_summary(&self) -> String {
        let (a, e, r, ord) = self.pending_counts();
        let mut parts = Vec::new();
        if a > 0 {
            parts.push(format!("{a} added"));
        }
        if e > 0 {
            parts.push(format!("{e} edited"));
        }
        if r > 0 {
            parts.push(format!("{r} removed"));
        }
        if ord {
            parts.push("order changed".to_owned());
        }
        if parts.is_empty() {
            "No unsaved changes".to_owned()
        } else {
            parts.join(", ")
        }
    }

    pub fn next_rules(&self) -> Vec<FwRule> {
        self.rows
            .iter()
            .filter(|r| !r.removed)
            .map(DraftRow::to_rule)
            .collect()
    }

    pub fn move_row(&mut self, from: usize, to: usize) {
        if from == to || from >= self.rows.len() || to >= self.rows.len() {
            return;
        }
        let item = self.rows.remove(from);
        self.rows.insert(to, item);
        self.last_status = Some(format!("Moved rule from #{} to #{}", from + 1, to + 1));
    }

    pub fn move_row_by_id(&mut self, item_id: &str, to_index: usize) {
        let Ok(num) = item_id
            .strip_prefix("rule-")
            .unwrap_or(item_id)
            .parse::<u64>()
        else {
            return;
        };
        if let Some(from) = self.rows.iter().position(|r| r.id == num) {
            let clamped = to_index.min(self.rows.len().saturating_sub(1));
            self.move_row(from, clamped);
        }
    }

    pub fn add_rule(&mut self) {
        let id = self.next_id;
        self.next_id += 1;
        let new_rule = FwRule {
            action: RuleAction::Accept,
            protocol: Protocol::Tcp,
            source_addresses: vec![ANY_ADDRESS.to_owned()],
            destination_addresses: vec!["192.0.2.11".to_owned()],
            destination_ports: vec!["8443".to_owned()],
            description: "New app port".to_owned(),
        };
        // Insert before any catch-all drop row.
        let cur_rules: Vec<FwRule> = self.rows.iter().map(DraftRow::to_rule).collect();
        let inserted = insert_rule(&cur_rules, new_rule.clone());
        let insert_at = inserted
            .iter()
            .position(|r| r == &new_rule)
            .unwrap_or(self.rows.len());
        self.rows
            .insert(insert_at, DraftRow::new_blank(id, new_rule));
        self.last_status = Some(format!("Added rule draft at position #{}", insert_at + 1));
    }

    pub fn discard(&mut self) {
        let saved = self.saved.clone();
        self.rows = saved
            .into_iter()
            .map(|r| {
                let id = self.next_id;
                self.next_id += 1;
                DraftRow::from_rule(id, r)
            })
            .collect();
        self.show_diff = false;
        self.last_status = Some("Discarded unsaved edits.".to_owned());
    }

    pub fn save(&mut self) -> bool {
        if !self.is_dirty() || self.problem_count() > 0 {
            return false;
        }
        let next = self.next_rules();
        self.saved = next.clone();
        self.rows = next
            .into_iter()
            .map(|r| {
                let id = self.next_id;
                self.next_id += 1;
                DraftRow::from_rule(id, r)
            })
            .collect();
        self.saved_version += 1;
        self.show_diff = false;
        self.last_status = Some(format!(
            "Saved {} rules (revision v{}).",
            self.saved.len(),
            self.saved_version
        ));
        true
    }
}

pub fn view<S: 'static>(
    s: &S,
    get: fn(&S) -> &FirewallEditorState,
    get_mut: fn(&mut S) -> &mut FirewallEditorState,
    k: &Kit,
    layer: &mut Vec<El>,
) -> El {
    let st = get(s);
    let c = &k.c;
    let dirty = st.is_dirty();
    let problems = st.problem_count();
    let can_save = dirty && problems == 0;

    let toolbar = row()
        .key("fw-toolbar")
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
                    text("Firewall Rules — web-syd-01 (192.0.2.11)")
                        .font(k.ty.body_medium)
                        .color(c.text_strong)
                        .truncate(),
                )
                .child(
                    text(format!(
                        "First-match IPv4 order · {} saved rules · rev v{} · drag handle ≡ or use ↑/↓ to reorder",
                        st.saved.len(),
                        st.saved_version
                    ))
                    .font(k.ty.small)
                    .color(c.text_muted)
                    .wrap(),
                ),
        )
        .child(
            Button::new("+ Add rule")
                .control_size(ControlSize::Regular)
                .on_press(move |app: &mut S| get_mut(app).add_rule())
                .build(k)
                .key("fw-add-rule"),
        )
        .child(
            Button::new(if st.show_diff {
                "Hide diff"
            } else {
                "Preview diff"
            })
            .variant(ButtonVariant::Outline)
            .control_size(ControlSize::Regular)
            .disabled(!dirty)
            .on_press(move |app: &mut S| {
                let st = get_mut(app);
                st.show_diff = !st.show_diff;
            })
            .build(k)
            .key("fw-toggle-diff"),
        )
        .child(
            Button::new("Discard")
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Regular)
                .disabled(!dirty)
                .on_press(move |app: &mut S| get_mut(app).discard())
                .build(k)
                .key("fw-discard"),
        )
        .child(
            Button::new("Save changes")
                .variant(ButtonVariant::Contrast)
                .control_size(ControlSize::Regular)
                .disabled(!can_save)
                .on_press(move |app: &mut S| {
                    let _ = get_mut(app).save();
                })
                .build(k)
                .key("fw-save-changes"),
        );

    let mut page = col()
        .key("fw-editor-root")
        .w_full()
        .h_full()
        .min_h(0.0)
        .gap(10.0)
        .child(toolbar);

    if dirty || problems > 0 {
        let variant = if problems > 0 {
            CalloutVariant::Danger
        } else {
            CalloutVariant::Warning
        };
        let msg = if problems > 0 {
            format!(
                "Unsaved changes ({}) — {problems} row(s) have validation errors. Fix them before saving.",
                st.pending_summary()
            )
        } else {
            format!(
                "Unsaved changes: {}. Nothing applies until you click Save changes.",
                st.pending_summary()
            )
        };
        page = page.child(
            Callout::new()
                .variant(variant)
                .description(msg)
                .build(k)
                .key("fw-dirty-banner"),
        );
    } else if let Some(status) = &st.last_status {
        page = page.child(
            Callout::new()
                .variant(CalloutVariant::Info)
                .description(status.clone())
                .build(k)
                .key("fw-status-banner"),
        );
    }

    if st.show_diff && dirty {
        let before: Vec<String> = st.saved.iter().map(describe_rule).collect();
        let after: Vec<String> = st.next_rules().iter().map(describe_rule).collect();
        let diff = diff_lines(&before, &after);
        let mut diff_col = col()
            .key("fw-diff-preview")
            .w_full()
            .gap(2.0)
            .px(12.0)
            .py(10.0)
            .radius(k.radius.md)
            .fill(c.layer_01)
            .border(1.0, c.border_base);
        diff_col = diff_col.child(
            text("Pending rule diff (exact write order)")
                .font(k.ty.small_medium)
                .color(c.text_strong),
        );
        for (idx, line) in diff.iter().enumerate() {
            let (prefix, bg, fg) = match line.kind {
                DiffKind::Same => (" ", Color::TRANSPARENT, c.text_muted),
                DiffKind::Add => ("+", k.alpha(c.success.icon, 0.14), c.success.fg),
                DiffKind::Remove => ("−", k.alpha(c.danger.icon, 0.14), c.danger.fg),
            };
            diff_col = diff_col.child(
                row()
                    .key(format!("diff-{idx}"))
                    .w_full()
                    .px(6.0)
                    .py(2.0)
                    .radius(2.0)
                    .fill(bg)
                    .child(
                        text(format!("{prefix} {}", line.text))
                            .font(k.ty.mono)
                            .color(fg)
                            .wrap(),
                    ),
            );
        }
        page = page.child(diff_col);
    }

    // Column header bar
    let hdr = row()
        .key("fw-col-header")
        .w_full()
        .px(10.0)
        .py(4.0)
        .gap(8.0)
        .center_y()
        .child(
            text("ORDER")
                .font(k.ty.small_medium)
                .color(c.text_muted)
                .w(82.0),
        )
        .child(
            text("SOURCE")
                .font(k.ty.small_medium)
                .color(c.text_muted)
                .grow(1.2)
                .min_w(105.0),
        )
        .child(
            text("DESTINATION")
                .font(k.ty.small_medium)
                .color(c.text_muted)
                .grow(1.0)
                .min_w(95.0),
        )
        .child(
            text("PORTS")
                .font(k.ty.small_medium)
                .color(c.text_muted)
                .w(78.0),
        )
        .child(
            text("PROTO")
                .font(k.ty.small_medium)
                .color(c.text_muted)
                .w(74.0),
        )
        .child(
            text("ACTION")
                .font(k.ty.small_medium)
                .color(c.text_muted)
                .w(82.0),
        )
        .child(
            text("DESCRIPTION")
                .font(k.ty.small_medium)
                .color(c.text_muted)
                .grow(1.2)
                .min_w(100.0),
        )
        .child(text("").w(72.0));

    // Build SortableItem rows with dedicated drag handles so text editing never initiates drag.
    let mut seq = 0usize;
    let total_rows = st.rows.len();
    let proto_options: Vec<SelectOption> = PROTO_OPTS
        .iter()
        .map(|(id, lbl)| SelectOption::new(*id, *lbl))
        .collect();
    let action_options: Vec<SelectOption> = ACTION_OPTS
        .iter()
        .map(|(id, lbl)| SelectOption::new(*id, *lbl))
        .collect();

    let mut items = Vec::with_capacity(total_rows);
    for (idx, r) in st.rows.iter().enumerate() {
        let num_label = if r.removed {
            "–".to_owned()
        } else {
            seq += 1;
            seq.to_string()
        };
        let edited = !r.removed && r.is_edited();
        let added = !r.removed && r.is_added();
        let problem = r.has_problem();
        let row_id = r.id;
        let item_key = format!("rule-{row_id}");

        let border_col = if problem.is_some() {
            c.danger.border
        } else if r.removed {
            c.border_muted
        } else if edited || added {
            c.warning.border
        } else {
            c.border_base
        };
        let bg_col = if r.removed {
            k.alpha(c.layer_01, 0.45)
        } else if edited || added {
            k.alpha(c.warning.bg, 0.30)
        } else {
            c.layer_01
        };

        let proto_trigger = Select::options(format!("fw-proto-{row_id}"), proto_options.clone())
            .label(format!("Rule {num_label} protocol"))
            .current(Some(r.protocol.as_str()))
            .width(74.0)
            .open_state(&r.proto_select, move |app: &mut S| {
                if let Some(rr) = get_mut(app).rows.iter_mut().find(|x| x.id == row_id) {
                    &mut rr.proto_select
                } else {
                    // Unreachable when key is mounted.
                    panic!("missing row {row_id}")
                }
            })
            .on_choose(move |app: &mut S, val: &str, _| {
                if let Some(rr) = get_mut(app).rows.iter_mut().find(|x| x.id == row_id) {
                    rr.protocol = Protocol::from_str_lossy(val);
                    if rr.protocol == Protocol::Icmp {
                        rr.ports.text.clear();
                        rr.ports.set_caret(0);
                    }
                }
            })
            .disabled(r.removed)
            .build(k, layer);

        let action_trigger = Select::options(format!("fw-action-{row_id}"), action_options.clone())
            .label(format!("Rule {num_label} action"))
            .current(Some(r.action.as_str()))
            .width(82.0)
            .open_state(&r.action_select, move |app: &mut S| {
                if let Some(rr) = get_mut(app).rows.iter_mut().find(|x| x.id == row_id) {
                    &mut rr.action_select
                } else {
                    panic!("missing row {row_id}")
                }
            })
            .on_choose(move |app: &mut S, val: &str, _| {
                if let Some(rr) = get_mut(app).rows.iter_mut().find(|x| x.id == row_id) {
                    rr.action = RuleAction::from_str_lossy(val);
                }
            })
            .disabled(r.removed)
            .build(k, layer);

        let src_input = TextInput::new(&r.sources)
            .placeholder(ANY_ADDRESS)
            .width(None)
            .disabled(r.removed)
            .on_edit(move |app: &mut S| {
                let st = get_mut(app);
                &mut st
                    .rows
                    .iter_mut()
                    .find(|x| x.id == row_id)
                    .expect("row")
                    .sources
            })
            .build(k)
            .key(format!("fw-src-{row_id}"));

        let dst_input = TextInput::new(&r.destinations)
            .placeholder(ANY_ADDRESS)
            .width(None)
            .disabled(r.removed)
            .on_edit(move |app: &mut S| {
                let st = get_mut(app);
                &mut st
                    .rows
                    .iter_mut()
                    .find(|x| x.id == row_id)
                    .expect("row")
                    .destinations
            })
            .build(k)
            .key(format!("fw-dst-{row_id}"));

        let ports_input = TextInput::new(&r.ports)
            .placeholder(if r.protocol == Protocol::Icmp {
                "none"
            } else {
                "all"
            })
            .width(Some(78.0))
            .disabled(r.removed || r.protocol == Protocol::Icmp)
            .on_edit(move |app: &mut S| {
                let st = get_mut(app);
                &mut st
                    .rows
                    .iter_mut()
                    .find(|x| x.id == row_id)
                    .expect("row")
                    .ports
            })
            .build(k)
            .key(format!("fw-ports-{row_id}"));

        let desc_input = TextInput::new(&r.description)
            .placeholder("Description")
            .width(None)
            .disabled(r.removed)
            .on_edit(move |app: &mut S| {
                let st = get_mut(app);
                &mut st
                    .rows
                    .iter_mut()
                    .find(|x| x.id == row_id)
                    .expect("row")
                    .description
            })
            .build(k)
            .key(format!("fw-desc-{row_id}"));

        let action_btn = if r.removed {
            Button::new("Undo")
                .variant(ButtonVariant::Outline)
                .control_size(ControlSize::Small)
                .on_press(move |app: &mut S| {
                    if let Some(rr) = get_mut(app).rows.iter_mut().find(|x| x.id == row_id) {
                        rr.removed = false;
                    }
                })
                .build(k)
                .key(format!("fw-undo-{row_id}"))
        } else {
            Button::new("Remove")
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Small)
                .on_press(move |app: &mut S| {
                    if let Some(rr) = get_mut(app).rows.iter_mut().find(|x| x.id == row_id) {
                        rr.removed = true;
                    }
                })
                .build(k)
                .key(format!("fw-rm-{row_id}"))
        };

        let status_badge = if r.removed {
            Some(Badge::new("Removed").variant(BadgeVariant::Danger).build(k))
        } else if added {
            Some(Badge::new("New").variant(BadgeVariant::Accent).build(k))
        } else if edited {
            Some(Badge::new("Edited").variant(BadgeVariant::Warning).build(k))
        } else {
            None
        };

        let row_removed = r.removed;
        let row_opacity = if row_removed { 0.60 } else { 1.0 };
        let desc_clone = r.description.text.clone();
        let problem_clone = problem.clone();
        let is_first = idx == 0;
        let is_last = idx + 1 == total_rows;
        let k_body_medium = k.ty.body_medium;
        let k_mono = k.ty.mono;
        let k_small = k.ty.small;
        let k_rad_sm = k.radius.sm;
        let k_rad_md = k.radius.md;
        let k_layer_02 = c.layer_02;
        let k_border_muted = c.border_muted;
        let k_text_muted = c.text_muted;
        let k_text_strong = c.text_strong;
        let k_danger_fg = c.danger.fg;
        let up_btn = Button::new("↑")
            .variant(ButtonVariant::Ghost)
            .control_size(ControlSize::Mini)
            .disabled(is_first || row_removed)
            .help(format!("Move rule {num_label} up"))
            .on_press(move |app: &mut S| {
                if idx > 0 {
                    get_mut(app).move_row(idx, idx - 1);
                }
            })
            .build(k)
            .key(format!("fw-up-{row_id}"));
        let dn_btn = Button::new("↓")
            .variant(ButtonVariant::Ghost)
            .control_size(ControlSize::Mini)
            .disabled(is_last || row_removed)
            .help(format!("Move rule {num_label} down"))
            .on_press(move |app: &mut S| {
                get_mut(app).move_row(idx, idx + 1);
            })
            .build(k)
            .key(format!("fw-dn-{row_id}"));

        let item = SortableItem::with_handle(
            item_key,
            format!("Rule {num_label} {desc_clone}"),
            move |handle| {
                let grip = handle.bind(
                    row()
                        .key(format!("fw-grip-{row_id}"))
                        .w(24.0)
                        .h(28.0)
                        .center()
                        .radius(k_rad_sm)
                        .fill(k_layer_02)
                        .border(1.0, k_border_muted)
                        .cursor(rune::Cursor::Grab)
                        .child(text("≡").font(k_body_medium).color(k_text_muted)),
                );

                let order_col = row()
                    .w(82.0)
                    .gap(4.0)
                    .center_y()
                    .child(grip)
                    .child(
                        text(num_label.clone())
                            .font(k_mono)
                            .color(k_text_strong)
                            .w(18.0)
                            .align(Align::Center),
                    )
                    .child(col().gap(1.0).child(up_btn).child(dn_btn));

                let mut badge_col = col().w(72.0).gap(3.0).items_end().child(action_btn);
                if let Some(b) = status_badge {
                    badge_col = badge_col.child(b);
                }

                let main_line = row()
                    .w_full()
                    .gap(8.0)
                    .center_y()
                    .child(order_col)
                    .child(el().grow(1.2).min_w(105.0).child(src_input))
                    .child(el().grow(1.0).min_w(95.0).child(dst_input))
                    .child(ports_input)
                    .child(proto_trigger)
                    .child(action_trigger)
                    .child(el().grow(1.2).min_w(100.0).child(desc_input))
                    .child(badge_col);

                let mut card = col()
                    .key(format!("fw-card-{row_id}"))
                    .w_full()
                    .px(10.0)
                    .py(8.0)
                    .gap(4.0)
                    .radius(k_rad_md)
                    .fill(bg_col)
                    .border(1.0, border_col)
                    .opacity(row_opacity)
                    .child(main_line);

                if let Some(err) = problem_clone {
                    card = card.child(text(err).font(k_small).color(k_danger_fg).pl(90.0).wrap());
                }
                card
            },
        )
        .draggable(!row_removed);

        items.push(item);
    }

    let list = SortableList::<S>::new("fw-rules-list")
        .label("Ordered IPv4 firewall rules")
        .items(items)
        .gap(6.0)
        .drag_presentation(SortableDragPresentation::Indicator)
        .scrollable(true)
        .state(&st.sortable, move |app: &mut S| &mut get_mut(app).sortable)
        .on_move(move |app: &mut S, mv| {
            get_mut(app).move_row_by_id(&mv.item_id, mv.to_index);
        })
        .build(k)
        .grow(1.0)
        .min_h(0.0);

    // Wrap horizontally so narrow viewports at 150% zoom can still reach all editor columns!
    let editor_frame = el()
        .key("fw-editor-scroll")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll_x()
        .radius(k.radius.md)
        .fill(c.bg_base)
        .border(1.0, c.border_weak)
        .child(
            col()
                .w_full()
                .min_w(820.0)
                .h_full()
                .min_h(0.0)
                .padding(8.0)
                .gap(4.0)
                .child(hdr)
                .child(list),
        );

    let footer = row()
        .key("fw-footer")
        .w_full()
        .gap(8.0)
        .center_y()
        .child(
            text("Widget: rune_kit::SortableList + SortableItem::with_handle + TextInput + Select (floating overlay layer)")
                .font(k.ty.small)
                .color(c.text_faint)
                .truncate(),
        )
        .child(spacer())
        .child(
            Badge::new(if dirty { "Dirty" } else { "Saved" })
                .variant(if dirty {
                    BadgeVariant::Warning
                } else {
                    BadgeVariant::Success
                })
                .build(k),
        );

    page.child(editor_frame).child(footer)
}
