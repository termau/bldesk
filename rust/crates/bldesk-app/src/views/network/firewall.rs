//! Fleet Firewall — single-server rule editor (`FirewallManager.tsx` + `FirewallRulesEditor.tsx`).
//!
//! Uses `rune_kit::SortableList` + `SortableItem::with_handle` for drag-handle reorder,
//! Up/Down buttons, insert-before-catch-all-drop, inline validation, import/export/clone,
//! LCS diff preview, and explicit `Save changes` / `Disable Firewall` -> shared `ConfirmDialog`.

use bldesk_core::api::schema::{
    AdvancedFirewallRuleAction, AdvancedFirewallRuleProtocol, FwRule, FwRuleRequest, Server,
};
use bldesk_core::confirm::{ChangeTarget, ConfirmRequest, DiffLine, DiffLineKind, Severity};
use bldesk_core::firewall::{
    ANY_ADDRESS, DiffLineKind as FwDiffKind, FirewallRule, RuleAction, RuleProtocol,
    describe_firewall_rule, diff_lines, insert_rule, is_ipv4_or_range, mpanel_text,
    read_imported_rules, rule_count, rule_limit_note, rules_allowed, split_list,
};
use rune::tok::type_;
use rune::{Align, Color, Cursor, El, TextEdit, col, el, row, spacer, text};
use rune_kit::{
    Badge, BadgeVariant, Button, ButtonVariant, Callout, CalloutVariant, ControlSize, Kit, Select,
    SelectOption, SelectState, SortableDragPresentation, SortableItem, SortableList, SortableState,
    TextInput,
};

use crate::icons::{UiIcon, ui_icon};
use crate::state::{AppIntent, AppState};
use crate::theme::{self, ThemePalette};
use crate::views::network::firewall_matrix::{self, FirewallMatrixState};

const PROTO_OPTS: [(&str, &str); 4] = [
    ("tcp", "TCP"),
    ("udp", "UDP"),
    ("icmp", "ICMP"),
    ("all", "ALL"),
];

const ACTION_OPTS: [(&str, &str); 2] = [("accept", "Accept"), ("drop", "Drop")];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FirewallMode {
    #[default]
    Server,
    Matrix,
}

pub fn to_confirm_diff(lines: Vec<bldesk_core::firewall::DiffLine>) -> Vec<DiffLine> {
    lines
        .into_iter()
        .map(|l| DiffLine {
            kind: match l.kind {
                FwDiffKind::Same => DiffLineKind::Context,
                FwDiffKind::Add => DiffLineKind::Add,
                FwDiffKind::Remove => DiffLineKind::Remove,
            },
            text: l.text,
        })
        .collect()
}

/// Editable row in the single-server firewall rule editor.
pub struct FwDraftRow {
    pub id: u64,
    pub original: Option<FirewallRule>,
    pub protocol: RuleProtocol,
    pub action: RuleAction,
    pub sources: TextEdit,
    pub destinations: TextEdit,
    pub ports: TextEdit,
    pub description: TextEdit,
    pub proto_select: SelectState,
    pub action_select: SelectState,
    pub removed: bool,
}

impl FwDraftRow {
    pub fn from_rule(id: u64, rule: FirewallRule) -> Self {
        Self {
            id,
            protocol: rule.protocol,
            action: rule.action,
            sources: TextEdit::new(rule.source_addresses.join(", ")),
            destinations: TextEdit::new(rule.destination_addresses.join(", ")),
            ports: TextEdit::new(rule.destination_ports.as_deref().unwrap_or(&[]).join(", ")),
            description: TextEdit::new(rule.description.clone().unwrap_or_default()),
            proto_select: SelectState::default(),
            action_select: SelectState::default(),
            original: Some(rule),
            removed: false,
        }
    }

    pub fn new_blank(id: u64, rule: FirewallRule) -> Self {
        let mut r = Self::from_rule(id, rule);
        r.original = None;
        r
    }

    pub fn to_rule(&self) -> FirewallRule {
        let ports = if self.protocol == RuleProtocol::Icmp {
            None
        } else {
            let list = split_list(&self.ports.text);
            if list.is_empty() { None } else { Some(list) }
        };
        let desc = self.description.text.trim();
        FirewallRule {
            action: self.action,
            protocol: self.protocol,
            source_addresses: split_list(&self.sources.text),
            destination_addresses: split_list(&self.destinations.text),
            destination_ports: ports,
            description: (!desc.is_empty()).then(|| desc.to_owned()),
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
            || cur.description.as_deref().unwrap_or("").trim()
                != orig.description.as_deref().unwrap_or("").trim()
    }

    /// Inline validation error for this row (empty source defaults to `0.0.0.0/0` only on add).
    pub fn validation_problem(&self) -> Option<String> {
        if self.removed {
            return None;
        }
        let mut errs = Vec::new();
        let srcs = split_list(&self.sources.text);
        if srcs.is_empty() {
            errs.push("Source address is required.");
        } else if !srcs.iter().all(|a| is_ipv4_or_range(a)) {
            errs.push("Source must be IPv4 addresses or CIDR ranges.");
        }
        let dsts = split_list(&self.destinations.text);
        if !dsts.is_empty() && !dsts.iter().all(|a| is_ipv4_or_range(a)) {
            errs.push("Destination must be IPv4 addresses or CIDR ranges.");
        }
        if matches!(self.protocol, RuleProtocol::Tcp | RuleProtocol::Udp) {
            let ports = split_list(&self.ports.text);
            if ports.is_empty() {
                errs.push("Destination port(s) are required for TCP/UDP rules.");
            }
        }
        if self.description.text.chars().count() > 250 {
            errs.push("Description must be 250 characters or fewer.");
        }
        (!errs.is_empty()).then(|| errs.join(" "))
    }
}

pub struct FirewallViewState {
    pub mode: FirewallMode,
    pub selected_server_id: Option<i64>,
    pub loaded_server_id: Option<i64>,
    pub base_rules: Vec<FirewallRule>,
    pub rows: Vec<FwDraftRow>,
    pub next_row_id: u64,
    pub show_diff: bool,
    pub sortable: SortableState,
    pub server_select: SelectState,
    // Add rule form
    pub adding: bool,
    pub add_action: RuleAction,
    pub add_protocol: RuleProtocol,
    pub add_action_select: SelectState,
    pub add_proto_select: SelectState,
    pub add_source: TextEdit,
    pub add_dest: TextEdit,
    pub add_ports: TextEdit,
    pub add_desc: TextEdit,
    pub add_error: Option<String>,
    // Import panel
    pub import_open: bool,
    pub import_text: TextEdit,
    pub import_error: Option<String>,
    // Clone panel
    pub clone_open: bool,
    pub clone_target_id: Option<i64>,
    pub clone_target_select: SelectState,
    pub clone_error: Option<String>,
    // Matrix sub-state
    pub matrix: FirewallMatrixState,
    pub last_status: Option<String>,
}

impl Default for FirewallViewState {
    fn default() -> Self {
        Self {
            mode: FirewallMode::Server,
            selected_server_id: None,
            loaded_server_id: None,
            base_rules: Vec::new(),
            rows: Vec::new(),
            next_row_id: 1,
            show_diff: false,
            sortable: SortableState::new(),
            server_select: SelectState::default(),
            adding: false,
            add_action: RuleAction::Accept,
            add_protocol: RuleProtocol::Tcp,
            add_action_select: SelectState::default(),
            add_proto_select: SelectState::default(),
            add_source: TextEdit::new(""),
            add_dest: TextEdit::new(""),
            add_ports: TextEdit::new("22"),
            add_desc: TextEdit::new("Allow SSH"),
            add_error: None,
            import_open: false,
            import_text: TextEdit::new(""),
            import_error: None,
            clone_open: false,
            clone_target_id: None,
            clone_target_select: SelectState::default(),
            clone_error: None,
            matrix: FirewallMatrixState::default(),
            last_status: None,
        }
    }
}

impl FirewallViewState {
    /// Converts API `FwRule` to core `FirewallRule`.
    pub fn api_to_core(r: &FwRule) -> FirewallRule {
        FirewallRule {
            action: match r.action {
                AdvancedFirewallRuleAction::Accept => RuleAction::Accept,
                AdvancedFirewallRuleAction::Drop => RuleAction::Drop,
            },
            protocol: match r.protocol {
                AdvancedFirewallRuleProtocol::All => RuleProtocol::All,
                AdvancedFirewallRuleProtocol::Icmp => RuleProtocol::Icmp,
                AdvancedFirewallRuleProtocol::Tcp => RuleProtocol::Tcp,
                AdvancedFirewallRuleProtocol::Udp => RuleProtocol::Udp,
            },
            source_addresses: r.source_addresses.clone(),
            destination_addresses: r.destination_addresses.clone(),
            destination_ports: r.destination_ports.clone(),
            description: r.description.clone(),
        }
    }

    /// Converts core `FirewallRule` to strict OpenAPI `FwRuleRequest`.
    pub fn core_to_request(r: &FirewallRule) -> FwRuleRequest {
        FwRuleRequest {
            action: match r.action {
                RuleAction::Accept => AdvancedFirewallRuleAction::Accept,
                RuleAction::Drop => AdvancedFirewallRuleAction::Drop,
            },
            protocol: match r.protocol {
                RuleProtocol::All => AdvancedFirewallRuleProtocol::All,
                RuleProtocol::Icmp => AdvancedFirewallRuleProtocol::Icmp,
                RuleProtocol::Tcp => AdvancedFirewallRuleProtocol::Tcp,
                RuleProtocol::Udp => AdvancedFirewallRuleProtocol::Udp,
            },
            source_addresses: if r.source_addresses.is_empty() {
                vec![ANY_ADDRESS.to_owned()]
            } else {
                r.source_addresses.clone()
            },
            destination_addresses: if r.destination_addresses.is_empty() {
                vec![ANY_ADDRESS.to_owned()]
            } else {
                r.destination_addresses.clone()
            },
            destination_ports: r.destination_ports.clone(),
            description: r.description.clone(),
        }
    }

    /// Ensures the draft rows match the active server when switching servers or loading rules.
    pub fn sync_from_fleet(&mut self, server_id: Option<i64>, api_rules: Option<&[FwRule]>) {
        if self.selected_server_id != server_id {
            self.selected_server_id = server_id;
        }
        let target_changed = self.loaded_server_id != server_id;
        let core_rules: Vec<FirewallRule> = api_rules
            .unwrap_or(&[])
            .iter()
            .map(Self::api_to_core)
            .collect();
        if target_changed || (!self.is_dirty() && self.base_rules != core_rules) {
            self.load_rules(server_id, core_rules);
        }
    }

    pub fn load_rules(&mut self, server_id: Option<i64>, rules: Vec<FirewallRule>) {
        self.selected_server_id = server_id;
        self.loaded_server_id = server_id;
        self.base_rules = rules.clone();
        self.rows = rules
            .into_iter()
            .map(|r| {
                let id = self.next_row_id;
                self.next_row_id += 1;
                FwDraftRow::from_rule(id, r)
            })
            .collect();
        self.show_diff = false;
        self.add_error = None;
        self.import_error = None;
        self.clone_error = None;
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
            .filter(|r| r.validation_problem().is_some())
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

    pub fn next_rules(&self) -> Vec<FirewallRule> {
        self.rows
            .iter()
            .filter(|r| !r.removed)
            .map(FwDraftRow::to_rule)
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

    pub fn discard(&mut self) {
        let base = self.base_rules.clone();
        self.load_rules(self.selected_server_id, base);
        self.last_status = Some("Discarded unsaved edits.".to_owned());
    }

    pub fn apply_preset(&mut self, preset: &str) {
        match preset {
            "ssh" => {
                self.add_action = RuleAction::Accept;
                self.add_protocol = RuleProtocol::Tcp;
                self.add_ports = TextEdit::new("22");
                self.add_source = TextEdit::new("");
                self.add_dest = TextEdit::new("");
                self.add_desc = TextEdit::new("Allow SSH");
            }
            "http_https" => {
                self.add_action = RuleAction::Accept;
                self.add_protocol = RuleProtocol::Tcp;
                self.add_ports = TextEdit::new("80, 443");
                self.add_source = TextEdit::new("");
                self.add_dest = TextEdit::new("");
                self.add_desc = TextEdit::new("Allow HTTP/HTTPS");
            }
            "wireguard" => {
                self.add_action = RuleAction::Accept;
                self.add_protocol = RuleProtocol::Udp;
                self.add_ports = TextEdit::new("51820");
                self.add_source = TextEdit::new("");
                self.add_dest = TextEdit::new("");
                self.add_desc = TextEdit::new("Allow WireGuard");
            }
            "drop_all" => {
                self.add_action = RuleAction::Drop;
                self.add_protocol = RuleProtocol::All;
                self.add_ports = TextEdit::new("");
                self.add_source = TextEdit::new("0.0.0.0/0");
                self.add_dest = TextEdit::new("");
                self.add_desc = TextEdit::new("Default drop");
            }
            _ => {}
        }
        self.add_error = None;
    }

    /// Validates and stages a new rule using `insert_rule` (before any catch-all drop).
    pub fn stage_add_rule(&mut self) -> Result<usize, String> {
        let cur = self.next_rules();
        if cur.len() + 1 > rules_allowed(cur.len()) {
            return Err(rule_limit_note(cur.len()));
        }
        let mut sources = split_list(&self.add_source.text);
        if sources.is_empty() {
            sources.push(ANY_ADDRESS.to_owned());
        }
        if !sources.iter().all(|a| is_ipv4_or_range(a)) {
            return Err(
                "Source must be IPv4 addresses or ranges, such as 192.0.2.1 or 192.0.2.0/24."
                    .to_owned(),
            );
        }
        let mut destinations = split_list(&self.add_dest.text);
        if destinations.is_empty() {
            destinations.push(ANY_ADDRESS.to_owned());
        }
        if !destinations.iter().all(|a| is_ipv4_or_range(a)) {
            return Err(
                "Destination must be IPv4 addresses or ranges, such as 192.0.2.1 or 192.0.2.0/24."
                    .to_owned(),
            );
        }
        let ports = if matches!(self.add_protocol, RuleProtocol::Tcp | RuleProtocol::Udp) {
            let list = split_list(&self.add_ports.text);
            if list.is_empty() {
                return Err("Destination port(s) are required for TCP/UDP rules.".to_owned());
            }
            Some(list)
        } else {
            None
        };
        let desc = self.add_desc.text.trim();
        let new_rule = FirewallRule {
            action: self.add_action,
            protocol: self.add_protocol,
            source_addresses: sources,
            destination_addresses: destinations,
            destination_ports: ports,
            description: (!desc.is_empty()).then(|| desc.to_owned()),
        };
        let cur_all: Vec<FirewallRule> = self.rows.iter().map(FwDraftRow::to_rule).collect();
        let inserted = insert_rule(&cur_all, new_rule.clone());
        let insert_at = inserted
            .iter()
            .position(|r| r == &new_rule)
            .unwrap_or(self.rows.len());
        let id = self.next_row_id;
        self.next_row_id += 1;
        self.rows
            .insert(insert_at, FwDraftRow::new_blank(id, new_rule));
        self.adding = false;
        self.add_error = None;
        self.show_diff = true;
        self.last_status = Some(format!(
            "Added rule draft at position #{}. Press Save changes to apply.",
            insert_at + 1
        ));
        Ok(insert_at)
    }

    pub fn build_save_confirm(
        &self,
        server_id: i64,
        server_name: &str,
        profile_id: &str,
    ) -> Result<(ConfirmRequest, Vec<FwRuleRequest>), String> {
        if self.problem_count() > 0 {
            return Err("Fix the rules marked below before saving.".to_owned());
        }
        let after = self.next_rules();
        let leaves_none = after.is_empty();
        let (_, _, removed, _) = self.pending_counts();
        let before_lines: Vec<String> = self
            .base_rules
            .iter()
            .map(|r| describe_firewall_rule(r))
            .collect();
        let after_lines: Vec<String> = after.iter().map(|r| describe_firewall_rule(r)).collect();
        let diff = to_confirm_diff(diff_lines(&before_lines, &after_lines));
        let summary = if leaves_none {
            format!(
                "Removes every rule. With no rules, BinaryLane's external firewall allows all inbound traffic to {server_name}."
            )
        } else {
            format!(
                "{}. Writes the whole rule list back to the server.",
                self.pending_summary()
            )
        };
        let severity = if leaves_none {
            Severity::Irreversible
        } else if removed > 0 {
            Severity::Destructive
        } else {
            Severity::Normal
        };
        let mut req = ConfirmRequest::new("Save firewall rule changes", server_name)
            .profile(profile_id)
            .target(ChangeTarget::server(server_id, server_name))
            .severity(severity)
            .summary(summary)
            .diff(diff);
        req.confirm_label = Some("Save changes".to_owned());
        req.help_slug = Some(
            if leaves_none {
                "firewall#disable-firewall"
            } else {
                "firewall#edit-reorder-and-remove-rules"
            }
            .to_owned(),
        );
        if leaves_none {
            req.notes = vec![
                "Export the rules first if you may want them back — there is no undo on the BinaryLane side."
                    .to_owned(),
            ];
        }
        let outgoing = after.iter().map(Self::core_to_request).collect();
        Ok((req, outgoing))
    }

    pub fn build_disable_confirm(
        &self,
        server_id: i64,
        server_name: &str,
        profile_id: &str,
    ) -> ConfirmRequest {
        let before_lines: Vec<String> = self
            .base_rules
            .iter()
            .map(|r| describe_firewall_rule(r))
            .collect();
        let diff = to_confirm_diff(diff_lines(&before_lines, &[]));
        let mut req = ConfirmRequest::new("Disable firewall", server_name)
            .profile(profile_id)
            .target(ChangeTarget::server(server_id, server_name))
            .severity(Severity::Irreversible)
            .summary(format!(
                "Removes every rule. With no rules, BinaryLane's external firewall allows all inbound traffic to {server_name}."
            ))
            .notes(vec![
                "Export the rules first if you may want them back — there is no undo on the BinaryLane side."
                    .to_owned(),
            ])
            .diff(diff);
        req.confirm_label = Some("Disable firewall".to_owned());
        req.help_slug = Some("firewall#disable-firewall".to_owned());
        req
    }

    pub fn build_import_confirm(
        &self,
        server_id: i64,
        server_name: &str,
        profile_id: &str,
        json_text: &str,
    ) -> Result<(ConfirmRequest, Vec<FwRuleRequest>), String> {
        let value: serde_json::Value =
            serde_json::from_str(json_text).map_err(|e| format!("Invalid JSON format: {e}"))?;
        let parsed = read_imported_rules(&value, self.base_rules.len(), &self.base_rules)?;
        if parsed.is_empty() && self.base_rules.is_empty() {
            return Err(
                "The file has no rules, and this server has none, so there is nothing to import."
                    .to_owned(),
            );
        }
        let clears_all = parsed.is_empty();
        let before_lines: Vec<String> = self
            .base_rules
            .iter()
            .map(|r| describe_firewall_rule(r))
            .collect();
        let after_lines: Vec<String> = parsed.iter().map(|r| describe_firewall_rule(r)).collect();
        let mut req = ConfirmRequest::new("Import firewall rules", server_name)
            .profile(profile_id)
            .target(ChangeTarget::server(server_id, server_name))
            .severity(if clears_all {
                Severity::Irreversible
            } else {
                Severity::Destructive
            })
            .summary(if clears_all {
                format!(
                    "Replaces the current {} with none. With no rules, BinaryLane's external firewall allows all inbound traffic to {server_name}.",
                    rule_count(self.base_rules.len())
                )
            } else {
                format!(
                    "Replaces the current {} with the {} imported.",
                    rule_count(self.base_rules.len()),
                    parsed.len()
                )
            })
            .diff(to_confirm_diff(diff_lines(&before_lines, &after_lines)));
        req.confirm_label = Some("Import".to_owned());
        if clears_all {
            req.help_slug = Some("firewall#disable-firewall".to_owned());
            req.notes = vec![
                "Export the rules first if you may want them back — there is no undo on the BinaryLane side."
                    .to_owned(),
            ];
        }
        let outgoing = parsed.iter().map(Self::core_to_request).collect();
        Ok((req, outgoing))
    }

    pub fn build_clone_confirm(
        &self,
        source_name: &str,
        target_id: i64,
        target_name: &str,
        target_rules: &[FwRule],
        profile_id: &str,
    ) -> (ConfirmRequest, Vec<FwRuleRequest>) {
        let before_lines: Vec<String> = target_rules
            .iter()
            .map(|r| describe_firewall_rule(&Self::api_to_core(r)))
            .collect();
        let after_lines: Vec<String> = self
            .base_rules
            .iter()
            .map(|r| describe_firewall_rule(r))
            .collect();
        let mut req = ConfirmRequest::new("Clone firewall rules", target_name)
            .profile(profile_id)
            .target(ChangeTarget::server(target_id, target_name))
            .severity(Severity::Destructive)
            .summary(format!(
                "Replaces the {} on {target_name} with the {} from {source_name}.",
                rule_count(target_rules.len()),
                self.base_rules.len()
            ))
            .diff(to_confirm_diff(diff_lines(&before_lines, &after_lines)));
        req.confirm_label = Some("Clone rules".to_owned());
        let outgoing = self.base_rules.iter().map(Self::core_to_request).collect();
        (req, outgoing)
    }

    pub fn export_json(&self) -> String {
        mpanel_text(&self.base_rules)
    }
}

pub fn active_server_id(state: &AppState) -> Option<i64> {
    state
        .network
        .firewall
        .selected_server_id
        .filter(|id| state.fleet.server(*id).is_some())
        .or_else(|| {
            state
                .nav
                .selected_server_id
                .filter(|id| state.fleet.server(*id).is_some())
        })
        .or_else(|| state.fleet.servers.first().map(|s| s.id))
}

pub fn active_server(state: &AppState) -> Option<&Server> {
    active_server_id(state).and_then(|id| state.fleet.server(id))
}

pub fn view(
    state: &AppState,
    p: &ThemePalette,
    k: &Kit,
    layer: &mut Vec<El>,
    on_intent: fn(&mut AppState, AppIntent),
) -> El {
    let fw = &state.network.firewall;
    let mode_switcher = row()
        .gap(0.0)
        .radius(6.0)
        .fill(p.surface)
        .border(1.0, p.border)
        .clip_rounded(6.0)
        .shrink()
        .child(mode_btn(
            "fw-mode-server",
            UiIcon::Server,
            "Server",
            fw.mode == FirewallMode::Server,
            p,
            |app| app.network.firewall.mode = FirewallMode::Server,
        ))
        .child(el().w(1.0).h(26.0).fill(p.border))
        .child(mode_btn(
            "fw-mode-matrix",
            UiIcon::Grid,
            "Fleet matrix",
            fw.mode == FirewallMode::Matrix,
            p,
            |app| app.network.firewall.mode = FirewallMode::Matrix,
        ));

    let right_controls = row()
        .gap(8.0)
        .center_y()
        .shrink()
        .child(mode_switcher)
        .child(theme::help_link_btn("fw-help", "firewall", p).on_press(
            move |app: &mut AppState| {
                on_intent(app, AppIntent::OpenHelp("firewall".to_owned()));
            },
        ));

    let header = theme::page_header(
        UiIcon::Shield,
        "Cloud Network Firewall",
        None,
        Some("Hardware edge packet filtering evaluated before traffic reaches your VM."),
        Some(right_controls),
        p,
    )
    .key("fw-header");

    let mut page = col()
        .key("fw-page")
        .w_full()
        .h_full()
        .min_h(0.0)
        .padding(18.0)
        .gap(12.0)
        .fill(p.bg)
        .child(header);

    match fw.mode {
        FirewallMode::Matrix => {
            page = page.child(firewall_matrix::view(state, p, k, layer, on_intent));
        }
        FirewallMode::Server => {
            page = page.child(view_server_mode(state, p, k, layer, on_intent));
        }
    }
    page
}

fn mode_btn(
    key: &'static str,
    icon: UiIcon,
    label: &'static str,
    active: bool,
    p: &ThemePalette,
    on_press: fn(&mut AppState),
) -> El {
    let bg = if active { p.brand_blue } else { p.surface };
    let fg = if active { Color::WHITE } else { p.text };
    let icon_col = if active { Color::WHITE } else { p.text_muted };
    el().key(key)
        .role("button")
        .label(label)
        .focusable(true)
        .press_on_return()
        .cursor(Cursor::Pointer)
        .px(11.0)
        .py(6.0)
        .fill(bg)
        .hover_fill(if active {
            p.brand_blue_hover
        } else {
            p.surface_alt
        })
        .on_press(on_press)
        .child(
            row()
                .gap(6.0)
                .center_y()
                .child(ui_icon(icon, 13.5, icon_col))
                .child(text(label).font(type_::LABEL).color(fg)),
        )
}

fn view_server_mode(
    state: &AppState,
    p: &ThemePalette,
    k: &Kit,
    layer: &mut Vec<El>,
    on_intent: fn(&mut AppState, AppIntent),
) -> El {
    let Some(srv) = active_server(state) else {
        return theme::empty_state(
            "No servers available",
            "Create or load a server to manage its cloud firewall rules.",
            p,
        );
    };
    let srv_id = srv.id;
    let srv_name = srv.name.clone();
    let fw = &state.network.firewall;
    let dirty = fw.is_dirty();
    let problems = fw.problem_count();
    let can_save = dirty && problems == 0;
    let at_limit = fw.next_rules().len() + 1 > rules_allowed(fw.base_rules.len());

    let server_opts: Vec<SelectOption> = state
        .fleet
        .servers
        .iter()
        .map(|s| SelectOption::new(s.id.to_string(), format!("{} (#{})", s.name, s.id)))
        .collect();
    let server_picker = Select::options("fw-server-picker", server_opts)
        .label("Server")
        .current(Some(srv_id.to_string().as_str()))
        .width(190.0)
        .open_state(&fw.server_select, |app: &mut AppState| {
            &mut app.network.firewall.server_select
        })
        .on_choose(move |app: &mut AppState, val: &str, _| {
            if let Ok(id) = val.parse::<i64>() {
                let rules = app.fleet.server_firewalls.get(&id).cloned();
                app.network
                    .firewall
                    .sync_from_fleet(Some(id), rules.as_deref());
                on_intent(app, AppIntent::RefreshServer(id));
            }
        })
        .build(k, layer);

    let export_name = format!("firewall-rules-{srv_name}.json");
    let srv_name_disable = srv_name.clone();
    let srv_name_save = srv_name.clone();

    let toolbar = row()
        .key("fw-toolbar")
        .w_full()
        .gap(8.0)
        .center_y()
        .flex_wrap()
        .child(server_picker)
        .child(
            theme::secondary_icon_btn("fw-clone-btn", UiIcon::Copy, "Clone", p)
                .opacity(if fw.base_rules.is_empty() || dirty {
                    0.5
                } else {
                    1.0
                })
                .on_press(move |app: &mut AppState| {
                    if app.network.firewall.base_rules.is_empty() || app.network.firewall.is_dirty()
                    {
                        return;
                    }
                    let st = &mut app.network.firewall;
                    st.clone_open = !st.clone_open;
                    st.import_open = false;
                    st.clone_error = None;
                }),
        )
        .child(
            theme::secondary_icon_btn("fw-import-btn", UiIcon::Download, "Import", p)
                .opacity(if dirty { 0.5 } else { 1.0 })
                .on_press(move |app: &mut AppState| {
                    if app.network.firewall.is_dirty() {
                        return;
                    }
                    let st = &mut app.network.firewall;
                    st.import_open = !st.import_open;
                    st.clone_open = false;
                    st.import_error = None;
                }),
        )
        .child(
            theme::secondary_icon_btn("fw-export-btn", UiIcon::ExternalLink, "Export", p)
                .opacity(if fw.base_rules.is_empty() || dirty {
                    0.5
                } else {
                    1.0
                })
                .on_press(move |app: &mut AppState| {
                    if app.network.firewall.base_rules.is_empty() || app.network.firewall.is_dirty()
                    {
                        return;
                    }
                    let json = app.network.firewall.export_json();
                    on_intent(
                        app,
                        AppIntent::ExportFile {
                            suggested_name: export_name.clone(),
                            contents: json.into_bytes(),
                        },
                    );
                }),
        )
        .child(
            theme::primary_icon_btn(
                "fw-add-rule",
                if fw.adding { UiIcon::X } else { UiIcon::Plus },
                if fw.adding { "Close Form" } else { "Add Rule" },
                p,
            )
            .opacity(if (at_limit || dirty) && !fw.adding {
                0.5
            } else {
                1.0
            })
            .on_press(move |app: &mut AppState| {
                let st = &mut app.network.firewall;
                let blocked = (st.next_rules().len() + 1 > rules_allowed(st.base_rules.len())
                    || st.is_dirty())
                    && !st.adding;
                if blocked {
                    return;
                }
                st.adding = !st.adding;
                st.add_error = None;
            }),
        )
        .child(spacer())
        .child(
            Button::new(if fw.show_diff {
                "Hide diff"
            } else {
                "Preview diff"
            })
            .variant(ButtonVariant::Outline)
            .control_size(ControlSize::Small)
            .disabled(!dirty)
            .on_press(|app: &mut AppState| {
                let st = &mut app.network.firewall;
                st.show_diff = !st.show_diff;
            })
            .build(k)
            .key("fw-toggle-diff"),
        )
        .child(
            Button::new("Discard")
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Small)
                .disabled(!dirty)
                .on_press(|app: &mut AppState| app.network.firewall.discard())
                .build(k)
                .key("fw-discard"),
        )
        .child(
            theme::primary_icon_btn("fw-save-changes", UiIcon::Check, "Save changes", p)
                .opacity(if can_save { 1.0 } else { 0.45 })
                .on_press(move |app: &mut AppState| {
                    if !app.network.firewall.is_dirty() || app.network.firewall.problem_count() > 0
                    {
                        return;
                    }
                    let profile = app.active_profile_id();
                    match app
                        .network
                        .firewall
                        .build_save_confirm(srv_id, &srv_name_save, &profile)
                    {
                        Ok((req, rules)) => {
                            on_intent(
                                app,
                                AppIntent::OpenConfirm(
                                    req,
                                    crate::state::PendingMutation::UpdateFirewall {
                                        server_id: srv_id,
                                        rules,
                                    },
                                ),
                            );
                        }
                        Err(e) => app.network.firewall.last_status = Some(e),
                    }
                }),
        )
        .child(
            Button::new("Disable Firewall")
                .variant(ButtonVariant::Outline)
                .control_size(ControlSize::Small)
                .disabled(fw.base_rules.is_empty() || dirty)
                .on_press(move |app: &mut AppState| {
                    let profile = app.active_profile_id();
                    let req = app.network.firewall.build_disable_confirm(
                        srv_id,
                        &srv_name_disable,
                        &profile,
                    );
                    on_intent(
                        app,
                        AppIntent::OpenConfirm(
                            req,
                            crate::state::PendingMutation::UpdateFirewall {
                                server_id: srv_id,
                                rules: Vec::new(),
                            },
                        ),
                    );
                })
                .build(k)
                .key("fw-disable-btn"),
        );

    let mut body = col()
        .key("fw-editor-root")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(10.0)
        .child(toolbar);

    if fw.adding {
        body = body.child(view_add_form(fw, p, k, layer));
    }
    if fw.import_open {
        body = body.child(view_import_panel(
            srv_id,
            srv_name.clone(),
            fw,
            p,
            k,
            on_intent,
        ));
    }
    if fw.clone_open {
        body = body.child(view_clone_panel(
            state,
            srv_id,
            srv_name.clone(),
            fw,
            p,
            k,
            layer,
            on_intent,
        ));
    }

    if dirty || problems > 0 {
        let variant = if problems > 0 {
            CalloutVariant::Danger
        } else {
            CalloutVariant::Warning
        };
        let msg = if problems > 0 {
            format!(
                "Unsaved changes ({}) — {problems} row(s) have validation errors. Fix them before saving.",
                fw.pending_summary()
            )
        } else {
            format!(
                "Unsaved changes: {}. Nothing is applied until you press Save changes.",
                fw.pending_summary()
            )
        };
        body = body.child(
            Callout::new()
                .variant(variant)
                .description(msg)
                .build(k)
                .key("fw-dirty-banner"),
        );
    } else if let Some(status) = &fw.last_status {
        body = body.child(
            Callout::new()
                .variant(CalloutVariant::Info)
                .description(status.clone())
                .build(k)
                .key("fw-status-banner"),
        );
    }

    if fw.show_diff && dirty {
        body = body.child(view_diff_preview(fw, p, k));
    }

    let c = &k.c;
    let total_rows = fw.rows.len();
    let proto_options: Vec<SelectOption> = PROTO_OPTS
        .iter()
        .map(|(id, lbl)| SelectOption::new(*id, *lbl))
        .collect();
    let action_options: Vec<SelectOption> = ACTION_OPTS
        .iter()
        .map(|(id, lbl)| SelectOption::new(*id, *lbl))
        .collect();

    let info_count = if fw.loaded_server_id == Some(srv_id) {
        fw.base_rules.len()
    } else {
        state
            .fleet
            .server_firewalls
            .get(&srv_id)
            .map_or(0, Vec::len)
    };
    let info_line = row()
        .w_full()
        .gap(8.0)
        .center_y()
        .flex_wrap()
        .child(
            text(format!(
                "Evaluated Rules for {srv_name} ({})",
                rule_count(info_count)
            ))
            .font(type_::LABEL)
            .color(p.text),
        )
        .child(
            text("Rules are evaluated sequentially from top to bottom. The first matching rule applies.")
                .font(k.ty.small)
                .color(p.text_muted)
                .min_w(0.0)
                .shrink()
                .wrap(),
        );

    // If the draft editor hasn't been synced for this server yet (e.g. initial scene load),
    // display the live rules from `state.fleet.server_firewalls` immediately instead of "0 rules".
    if fw.loaded_server_id != Some(srv_id) {
        let Some(api_rules) = state
            .fleet
            .server_firewalls
            .get(&srv_id)
            .filter(|r| !r.is_empty())
        else {
            return body.child(info_line).child(theme::empty_state(
                "Firewall Inactive / Open",
                "No external packet filtering rules configured. All inbound traffic is routed directly to the guest OS.",
                p,
            ));
        };
        let mut preview = col()
            .key("fw-live-preview")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .gap(6.0)
            .padding(10.0)
            .radius(k.radius.md)
            .fill(p.surface)
            .border(1.0, p.border)
            .scroll(rune::ScrollSpec::default())
            .child(
                row()
                    .w_full()
                    .px(10.0)
                    .gap(8.0)
                    .center_y()
                    .child(
                        text("ORDER")
                            .font(k.ty.small_medium)
                            .color(c.text_muted)
                            .w(44.0),
                    )
                    .child(
                        text("SOURCE")
                            .font(k.ty.small_medium)
                            .color(c.text_muted)
                            .grow(1.1)
                            .min_w(100.0),
                    )
                    .child(
                        text("DESTINATION")
                            .font(k.ty.small_medium)
                            .color(c.text_muted)
                            .grow(1.1)
                            .min_w(100.0),
                    )
                    .child(
                        text("PORTS")
                            .font(k.ty.small_medium)
                            .color(c.text_muted)
                            .w(80.0),
                    )
                    .child(
                        text("PROTO")
                            .font(k.ty.small_medium)
                            .color(c.text_muted)
                            .w(64.0),
                    )
                    .child(
                        text("ACTION")
                            .font(k.ty.small_medium)
                            .color(c.text_muted)
                            .w(72.0),
                    )
                    .child(
                        text("DESCRIPTION")
                            .font(k.ty.small_medium)
                            .color(c.text_muted)
                            .grow(1.2)
                            .min_w(100.0),
                    )
                    .child(row().w(84.0).justify_end().child(
                        theme::secondary_btn("fw-sync-edit-btn", "Edit rules", p).on_press(
                            move |app: &mut AppState| {
                                let rules = app.fleet.server_firewalls.get(&srv_id).cloned();
                                app.network
                                    .firewall
                                    .sync_from_fleet(Some(srv_id), rules.as_deref());
                            },
                        ),
                    )),
            );
        for (idx, r) in api_rules.iter().enumerate() {
            let core = FirewallViewState::api_to_core(r);
            let ports = core
                .destination_ports
                .as_deref()
                .map(|v| v.join(", "))
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "all".to_owned());
            let act_pill = if core.action == RuleAction::Accept {
                theme::status_pill("accept", p.success, p.success_soft, p.success_border)
            } else {
                theme::status_pill("drop", p.danger, p.danger_soft, p.danger_border)
            };
            preview = preview.child(
                row()
                    .key(format!("fw-preview-row-{idx}"))
                    .w_full()
                    .px(10.0)
                    .py(8.0)
                    .gap(8.0)
                    .center_y()
                    .radius(k.radius.sm)
                    .fill(p.surface_alt)
                    .border(1.0, p.border_subtle)
                    .child(
                        text((idx + 1).to_string())
                            .font(k.ty.mono)
                            .color(p.text)
                            .w(44.0),
                    )
                    .child(
                        text(core.source_addresses.join(", "))
                            .font(k.ty.mono)
                            .color(p.text)
                            .grow(1.1)
                            .min_w(100.0)
                            .truncate(),
                    )
                    .child(
                        text(core.destination_addresses.join(", "))
                            .font(k.ty.mono)
                            .color(p.text_muted)
                            .grow(1.1)
                            .min_w(100.0)
                            .truncate(),
                    )
                    .child(text(ports).font(k.ty.mono).color(p.text).w(80.0).truncate())
                    .child(
                        text(core.protocol.as_str().to_ascii_uppercase())
                            .font(k.ty.mono)
                            .color(p.text)
                            .w(64.0),
                    )
                    .child(el().w(72.0).child(act_pill))
                    .child(
                        text(core.description.unwrap_or_else(|| "—".to_owned()))
                            .font(k.ty.small)
                            .color(p.text_muted)
                            .grow(1.2)
                            .min_w(100.0)
                            .truncate(),
                    )
                    .child(el().w(84.0)),
            );
        }
        return body.child(info_line).child(preview);
    }

    if fw.rows.is_empty() {
        return body.child(info_line).child(theme::empty_state(
            "Firewall Inactive / Open",
            "No external packet filtering rules configured. All inbound traffic is routed directly to the guest OS.",
            p,
        ));
    }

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

    let mut seq = 0usize;
    let mut items = Vec::with_capacity(total_rows);
    for (idx, r) in fw.rows.iter().enumerate() {
        let num_label = if r.removed {
            "–".to_owned()
        } else {
            seq += 1;
            seq.to_string()
        };
        let edited = !r.removed && r.is_edited();
        let added = !r.removed && r.is_added();
        let problem = r.validation_problem();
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
            .open_state(&r.proto_select, move |app: &mut AppState| {
                &mut app
                    .network
                    .firewall
                    .rows
                    .iter_mut()
                    .find(|x| x.id == row_id)
                    .expect("row")
                    .proto_select
            })
            .on_choose(move |app: &mut AppState, val: &str, _| {
                if let Some(rr) = app
                    .network
                    .firewall
                    .rows
                    .iter_mut()
                    .find(|x| x.id == row_id)
                {
                    rr.protocol = RuleProtocol::parse_insensitive(val).unwrap_or(RuleProtocol::Tcp);
                    if rr.protocol == RuleProtocol::Icmp {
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
            .open_state(&r.action_select, move |app: &mut AppState| {
                &mut app
                    .network
                    .firewall
                    .rows
                    .iter_mut()
                    .find(|x| x.id == row_id)
                    .expect("row")
                    .action_select
            })
            .on_choose(move |app: &mut AppState, val: &str, _| {
                if let Some(rr) = app
                    .network
                    .firewall
                    .rows
                    .iter_mut()
                    .find(|x| x.id == row_id)
                {
                    rr.action = RuleAction::parse_insensitive(val).unwrap_or(RuleAction::Accept);
                }
            })
            .disabled(r.removed)
            .build(k, layer);

        let src_input = TextInput::new(&r.sources)
            .placeholder(ANY_ADDRESS)
            .width(None)
            .disabled(r.removed)
            .on_edit(move |app: &mut AppState| {
                &mut app
                    .network
                    .firewall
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
            .on_edit(move |app: &mut AppState| {
                &mut app
                    .network
                    .firewall
                    .rows
                    .iter_mut()
                    .find(|x| x.id == row_id)
                    .expect("row")
                    .destinations
            })
            .build(k)
            .key(format!("fw-dst-{row_id}"));

        let ports_input = TextInput::new(&r.ports)
            .placeholder(if r.protocol == RuleProtocol::Icmp {
                "none"
            } else {
                "all"
            })
            .width(Some(78.0))
            .disabled(r.removed || r.protocol == RuleProtocol::Icmp)
            .on_edit(move |app: &mut AppState| {
                &mut app
                    .network
                    .firewall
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
            .on_edit(move |app: &mut AppState| {
                &mut app
                    .network
                    .firewall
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
                .on_press(move |app: &mut AppState| {
                    if let Some(rr) = app
                        .network
                        .firewall
                        .rows
                        .iter_mut()
                        .find(|x| x.id == row_id)
                    {
                        rr.removed = false;
                    }
                })
                .build(k)
                .key(format!("fw-undo-{row_id}"))
        } else {
            Button::new("Remove")
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Small)
                .on_press(move |app: &mut AppState| {
                    if let Some(rr) = app
                        .network
                        .firewall
                        .rows
                        .iter_mut()
                        .find(|x| x.id == row_id)
                    {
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
            .on_press(move |app: &mut AppState| {
                if idx > 0 {
                    app.network.firewall.move_row(idx, idx - 1);
                }
            })
            .build(k)
            .key(format!("fw-up-{row_id}"));

        let dn_btn = Button::new("↓")
            .variant(ButtonVariant::Ghost)
            .control_size(ControlSize::Mini)
            .disabled(is_last || row_removed)
            .help(format!("Move rule {num_label} down"))
            .on_press(move |app: &mut AppState| {
                app.network.firewall.move_row(idx, idx + 1);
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
                        .cursor(Cursor::Grab)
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

    let list = SortableList::<AppState>::new("fw-rules-list")
        .label("Ordered IPv4 firewall rules")
        .items(items)
        .gap(6.0)
        .drag_presentation(SortableDragPresentation::Indicator)
        .scrollable(true)
        .state(&fw.sortable, |app: &mut AppState| {
            &mut app.network.firewall.sortable
        })
        .on_move(|app: &mut AppState, mv| {
            app.network
                .firewall
                .move_row_by_id(&mv.item_id, mv.to_index);
        })
        .build(k)
        .grow(1.0)
        .min_h(0.0);

    let editor_frame = el()
        .key("fw-editor-scroll")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll_x()
        .radius(k.radius.md)
        .fill(p.surface)
        .border(1.0, p.border)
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

    body.child(info_line).child(editor_frame)
}

fn view_diff_preview(fw: &FirewallViewState, p: &ThemePalette, k: &Kit) -> El {
    let before: Vec<String> = fw
        .base_rules
        .iter()
        .map(|r| describe_firewall_rule(r))
        .collect();
    let after: Vec<String> = fw
        .next_rules()
        .iter()
        .map(|r| describe_firewall_rule(r))
        .collect();
    let diff = diff_lines(&before, &after);
    let mut diff_col = theme::card(p).key("fw-diff-preview").gap(3.0).child(
        text("Pending rule diff (exact write order)")
            .font(type_::LABEL)
            .color(p.text),
    );
    for (idx, line) in diff.iter().enumerate() {
        let (prefix, bg, fg) = match line.kind {
            FwDiffKind::Same => (" ", Color::TRANSPARENT, p.text_muted),
            FwDiffKind::Add => ("+", p.success_soft, p.success),
            FwDiffKind::Remove => ("−", p.danger_soft, p.danger),
        };
        diff_col = diff_col.child(
            row()
                .key(format!("fw-diff-{idx}"))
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
    diff_col
}

fn view_add_form(fw: &FirewallViewState, p: &ThemePalette, k: &Kit, layer: &mut Vec<El>) -> El {
    let proto_opts: Vec<SelectOption> = PROTO_OPTS
        .iter()
        .map(|(id, lbl)| SelectOption::new(*id, *lbl))
        .collect();
    let action_opts: Vec<SelectOption> = ACTION_OPTS
        .iter()
        .map(|(id, lbl)| SelectOption::new(*id, *lbl))
        .collect();

    let mut form = theme::card(p).key("fw-add-form").gap(10.0).child(
        row()
            .w_full()
            .gap(8.0)
            .center_y()
            .flex_wrap()
            .child(
                text("Add Inbound Firewall Rule")
                    .font(type_::LABEL)
                    .color(p.text),
            )
            .child(spacer())
            .child(text("Presets:").font(k.ty.small).color(p.text_muted))
            .child(
                Button::new("SSH (22)")
                    .variant(ButtonVariant::Outline)
                    .control_size(ControlSize::Mini)
                    .on_press(|app: &mut AppState| app.network.firewall.apply_preset("ssh"))
                    .build(k),
            )
            .child(
                Button::new("HTTP/HTTPS")
                    .variant(ButtonVariant::Outline)
                    .control_size(ControlSize::Mini)
                    .on_press(|app: &mut AppState| app.network.firewall.apply_preset("http_https"))
                    .build(k),
            )
            .child(
                Button::new("WireGuard")
                    .variant(ButtonVariant::Outline)
                    .control_size(ControlSize::Mini)
                    .on_press(|app: &mut AppState| app.network.firewall.apply_preset("wireguard"))
                    .build(k),
            )
            .child(
                Button::new("Drop All")
                    .variant(ButtonVariant::Outline)
                    .control_size(ControlSize::Mini)
                    .on_press(|app: &mut AppState| app.network.firewall.apply_preset("drop_all"))
                    .build(k),
            ),
    );

    if let Some(err) = &fw.add_error {
        form = form.child(theme::error_banner("Invalid rule", Some(err), p));
    }

    let proto_sel = Select::options("fw-add-proto", proto_opts)
        .label("Protocol")
        .current(Some(fw.add_protocol.as_str()))
        .width(90.0)
        .open_state(&fw.add_proto_select, |app: &mut AppState| {
            &mut app.network.firewall.add_proto_select
        })
        .on_choose(|app: &mut AppState, val: &str, _| {
            let st = &mut app.network.firewall;
            st.add_protocol = RuleProtocol::parse_insensitive(val).unwrap_or(RuleProtocol::Tcp);
        })
        .build(k, layer);

    let act_sel = Select::options("fw-add-action", action_opts)
        .label("Action")
        .current(Some(fw.add_action.as_str()))
        .width(96.0)
        .open_state(&fw.add_action_select, |app: &mut AppState| {
            &mut app.network.firewall.add_action_select
        })
        .on_choose(|app: &mut AppState, val: &str, _| {
            let st = &mut app.network.firewall;
            st.add_action = RuleAction::parse_insensitive(val).unwrap_or(RuleAction::Accept);
        })
        .build(k, layer);

    form.child(
        row()
            .w_full()
            .gap(8.0)
            .flex_wrap()
            .child(
                col()
                    .grow(1.0)
                    .min_w(130.0)
                    .gap(2.0)
                    .child(text("Source").font(k.ty.small).color(p.text_muted))
                    .child(
                        TextInput::new(&fw.add_source)
                            .placeholder("0.0.0.0/0")
                            .width(None)
                            .on_edit(|app: &mut AppState| &mut app.network.firewall.add_source)
                            .build(k),
                    ),
            )
            .child(
                col()
                    .grow(1.0)
                    .min_w(130.0)
                    .gap(2.0)
                    .child(text("Destination").font(k.ty.small).color(p.text_muted))
                    .child(
                        TextInput::new(&fw.add_dest)
                            .placeholder("0.0.0.0/0")
                            .width(None)
                            .on_edit(|app: &mut AppState| &mut app.network.firewall.add_dest)
                            .build(k),
                    ),
            )
            .child(
                col()
                    .w(100.0)
                    .gap(2.0)
                    .child(
                        text("Destination ports")
                            .font(k.ty.small)
                            .color(p.text_muted),
                    )
                    .child(
                        TextInput::new(&fw.add_ports)
                            .placeholder("22 or 80, 443")
                            .width(Some(100.0))
                            .disabled(matches!(
                                fw.add_protocol,
                                RuleProtocol::Icmp | RuleProtocol::All
                            ))
                            .on_edit(|app: &mut AppState| &mut app.network.firewall.add_ports)
                            .build(k),
                    ),
            )
            .child(
                col()
                    .gap(2.0)
                    .child(text("Protocol").font(k.ty.small).color(p.text_muted))
                    .child(proto_sel),
            )
            .child(
                col()
                    .gap(2.0)
                    .child(text("Action").font(k.ty.small).color(p.text_muted))
                    .child(act_sel),
            )
            .child(
                col()
                    .grow(1.2)
                    .min_w(140.0)
                    .gap(2.0)
                    .child(text("Description").font(k.ty.small).color(p.text_muted))
                    .child(
                        TextInput::new(&fw.add_desc)
                            .placeholder("Description")
                            .width(None)
                            .on_edit(|app: &mut AppState| &mut app.network.firewall.add_desc)
                            .build(k),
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
                    .on_press(|app: &mut AppState| app.network.firewall.adding = false)
                    .build(k),
            )
            .child(
                Button::new("Stage Rule")
                    .variant(ButtonVariant::Contrast)
                    .control_size(ControlSize::Small)
                    .on_press(|app: &mut AppState| {
                        if let Err(e) = app.network.firewall.stage_add_rule() {
                            app.network.firewall.add_error = Some(e);
                        }
                    })
                    .build(k)
                    .key("fw-stage-add"),
            ),
    )
}

fn view_import_panel(
    srv_id: i64,
    srv_name: String,
    fw: &FirewallViewState,
    p: &ThemePalette,
    k: &Kit,
    on_intent: fn(&mut AppState, AppIntent),
) -> El {
    let mut card = theme::card(p)
        .key("fw-import-panel")
        .gap(8.0)
        .child(
            text("Import Firewall Rules JSON")
                .font(type_::LABEL)
                .color(p.text),
        )
        .child(
            text("Reads mPanel's firewall Import/Export JSON or API rule fields (source_addresses, destination_addresses, destination_ports, protocol, action, description).")
                .font(k.ty.small)
                .color(p.text_muted)
                .wrap(),
        )
        .child(
            TextInput::new(&fw.import_text)
                .placeholder(r#"[{"action":"accept","protocol":"tcp","source_addresses":["0.0.0.0/0"],"destination_addresses":["0.0.0.0/0"],"destination_ports":["443"]}]"#)
                .width(None)
                .on_edit(|app: &mut AppState| &mut app.network.firewall.import_text)
                .build(k)
                .key("fw-import-input"),
        );
    if let Some(err) = &fw.import_error {
        card = card.child(theme::error_banner("Import error", Some(err), p));
    }
    card.child(
        row()
            .w_full()
            .gap(8.0)
            .justify_end()
            .child(
                Button::new("Cancel")
                    .variant(ButtonVariant::Ghost)
                    .control_size(ControlSize::Small)
                    .on_press(|app: &mut AppState| app.network.firewall.import_open = false)
                    .build(k),
            )
            .child(
                Button::new("Apply Rules")
                    .variant(ButtonVariant::Contrast)
                    .control_size(ControlSize::Small)
                    .on_press(move |app: &mut AppState| {
                        let profile = app.active_profile_id();
                        let json = app.network.firewall.import_text.text.clone();
                        match app
                            .network
                            .firewall
                            .build_import_confirm(srv_id, &srv_name, &profile, &json)
                        {
                            Ok((req, rules)) => {
                                app.network.firewall.import_open = false;
                                on_intent(
                                    app,
                                    AppIntent::OpenConfirm(
                                        req,
                                        crate::state::PendingMutation::UpdateFirewall {
                                            server_id: srv_id,
                                            rules,
                                        },
                                    ),
                                );
                            }
                            Err(e) => app.network.firewall.import_error = Some(e),
                        }
                    })
                    .build(k)
                    .key("fw-import-apply"),
            ),
    )
}

#[allow(clippy::too_many_arguments)]
fn view_clone_panel(
    state: &AppState,
    srv_id: i64,
    srv_name: String,
    fw: &FirewallViewState,
    p: &ThemePalette,
    k: &Kit,
    layer: &mut Vec<El>,
    on_intent: fn(&mut AppState, AppIntent),
) -> El {
    let target_opts: Vec<SelectOption> = state
        .fleet
        .servers
        .iter()
        .filter(|s| s.id != srv_id)
        .map(|s| SelectOption::new(s.id.to_string(), format!("{} (#{})", s.name, s.id)))
        .collect();
    let sel_id = fw.clone_target_id.map(|id| id.to_string());
    let picker = Select::options("fw-clone-target", target_opts)
        .label("Destination Server")
        .placeholder("Select a server…")
        .current(sel_id.as_deref())
        .width(240.0)
        .open_state(&fw.clone_target_select, |app: &mut AppState| {
            &mut app.network.firewall.clone_target_select
        })
        .on_choose(|app: &mut AppState, val: &str, _| {
            app.network.firewall.clone_target_id = val.parse().ok();
            app.network.firewall.clone_error = None;
        })
        .build(k, layer);

    let mut card = theme::card(p)
        .key("fw-clone-panel")
        .gap(8.0)
        .child(
            text("Clone Rules to Another Server")
                .font(type_::LABEL)
                .color(p.text),
        )
        .child(
            text(format!(
                "This will overwrite the destination server's firewall rules with the {} from {srv_name}.",
                rule_count(fw.base_rules.len())
            ))
            .font(k.ty.small)
            .color(p.text_muted),
        )
        .child(picker);

    if let Some(err) = &fw.clone_error {
        card = card.child(theme::error_banner("Clone failed", Some(err), p));
    }

    card.child(
        row()
            .w_full()
            .gap(8.0)
            .justify_end()
            .child(
                Button::new("Cancel")
                    .variant(ButtonVariant::Ghost)
                    .control_size(ControlSize::Small)
                    .on_press(|app: &mut AppState| app.network.firewall.clone_open = false)
                    .build(k),
            )
            .child(
                Button::new("Review Clone Diff")
                    .variant(ButtonVariant::Contrast)
                    .control_size(ControlSize::Small)
                    .disabled(fw.clone_target_id.is_none())
                    .on_press(move |app: &mut AppState| {
                        let Some(target_id) = app.network.firewall.clone_target_id else {
                            return;
                        };
                        let Some(target_rules) =
                            app.fleet.server_firewalls.get(&target_id).cloned()
                        else {
                            app.network.firewall.clone_error = Some(
                                "Couldn't read the target server's firewall rules yet. Nothing was changed."
                                    .to_owned(),
                            );
                            return;
                        };
                        let target_name = app
                            .fleet
                            .server(target_id)
                            .map(|s| s.name.clone())
                            .unwrap_or_else(|| format!("#{target_id}"));
                        let profile = app.active_profile_id();
                        let (req, outgoing) = app.network.firewall.build_clone_confirm(
                            &srv_name,
                            target_id,
                            &target_name,
                            &target_rules,
                            &profile,
                        );
                        app.network.firewall.clone_open = false;
                        on_intent(
                            app,
                            AppIntent::OpenConfirm(
                                req,
                                crate::state::PendingMutation::UpdateFirewall {
                                    server_id: target_id,
                                    rules: outgoing,
                                },
                            ),
                        );
                    })
                    .build(k)
                    .key("fw-clone-submit"),
            ),
    )
}
