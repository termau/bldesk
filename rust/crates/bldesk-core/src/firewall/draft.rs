//! The edits to a server's firewall rule list held on screen until saved.

use serde::{Deserialize, Serialize};

use crate::firewall::rules::{
    ANY_ADDRESS, FirewallRule, MAX_DESCRIPTION, RuleAction, RuleProtocol, is_ipv4_or_range,
};

/// One rule as it is shown and edited.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DraftRow {
    /// Stable while the row is moved about: its place in the list the draft was started from.
    pub key: usize,
    /// The rule as BinaryLane returned it. An untouched row writes this, exactly.
    pub original: FirewallRule,
    pub action: RuleAction,
    pub protocol: RuleProtocol,
    /// One address a line; commas and spaces separate them too.
    pub sources: String,
    pub destinations: String,
    /// One port or range (`start:end`) a line.
    pub ports: String,
    pub description: String,
    /// Taken out of the list when saved. Stays on screen until then so it can be put back.
    pub removed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowField {
    Sources,
    Destinations,
    Ports,
    Description,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RowProblems {
    pub sources: Option<String>,
    pub destinations: Option<String>,
    pub ports: Option<String>,
    pub description: Option<String>,
}

impl RowProblems {
    pub fn is_empty(&self) -> bool {
        self.sources.is_none()
            && self.destinations.is_none()
            && self.ports.is_none()
            && self.description.is_none()
    }

    pub fn get(&self, field: RowField) -> Option<&str> {
        match field {
            RowField::Sources => self.sources.as_deref(),
            RowField::Destinations => self.destinations.as_deref(),
            RowField::Ports => self.ports.as_deref(),
            RowField::Description => self.description.as_deref(),
        }
    }
}

/// What is waiting to be saved.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingChanges {
    pub edited: usize,
    pub removed: usize,
    pub reordered: bool,
}

/// Values typed one to a line. Commas and spaces separate values as well, and blanks are dropped.
pub fn split_list(text: &str) -> Vec<String> {
    text.split(|c: char| c.is_whitespace() || c == ',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .collect()
}

/// A list of values as a cell shows it, one to a line.
pub fn join_list(values: Option<&[String]>) -> String {
    values.map(|v| v.join("\n")).unwrap_or_default()
}

/// The rows for a list of rules, in order, none edited.
pub fn draft_from_rules(rules: &[FirewallRule]) -> Vec<DraftRow> {
    rules
        .iter()
        .enumerate()
        .map(|(key, original)| DraftRow {
            key,
            original: original.clone(),
            action: original.action,
            protocol: original.protocol,
            sources: join_list(Some(&original.source_addresses)),
            destinations: join_list(Some(&original.destination_addresses)),
            ports: join_list(original.destination_ports.as_deref()),
            description: original.description.clone().unwrap_or_default(),
            removed: false,
        })
        .collect()
}

/// Whether any cell now says something other than the rule it started as.
pub fn is_edited(row: &DraftRow) -> bool {
    let o = &row.original;
    row.action != o.action
        || row.protocol != o.protocol
        || split_list(&row.sources) != o.source_addresses
        || split_list(&row.destinations) != o.destination_addresses
        || split_list(&row.ports) != o.destination_ports.as_deref().unwrap_or(&[])
        || row.description.trim() != o.description.as_deref().unwrap_or("").trim()
}

/// The rule a row writes. Untouched rows return `original` verbatim.
pub fn rule_of_row(row: &DraftRow) -> FirewallRule {
    if !is_edited(row) {
        return row.original.clone();
    }
    let ports = split_list(&row.ports);
    let description = row.description.trim();
    FirewallRule {
        action: row.action,
        protocol: row.protocol,
        source_addresses: split_list(&row.sources),
        destination_addresses: split_list(&row.destinations),
        destination_ports: if ports.is_empty() { None } else { Some(ports) },
        description: if description.is_empty() {
            None
        } else {
            Some(description.to_string())
        },
    }
}

/// The list to write: the rows that stay, in the order they are in.
pub fn rules_to_write(rows: &[DraftRow]) -> Vec<FirewallRule> {
    rows.iter()
        .filter(|r| !r.removed)
        .map(rule_of_row)
        .collect()
}

fn address_problem(what: &str, values: &[String]) -> Option<String> {
    if values.is_empty() {
        return Some(format!(
            "Enter at least one {what} address, or {ANY_ADDRESS} for any."
        ));
    }
    if let Some(bad) = values.iter().find(|a| !is_ipv4_or_range(a)) {
        return Some(format!(
            "\"{bad}\" is not an IPv4 address or range, such as 192.0.2.1 or 192.0.2.0/24."
        ));
    }
    None
}

/// What stops an edited row being saved.
pub fn problems_of(row: &DraftRow) -> RowProblems {
    if row.removed || !is_edited(row) {
        return RowProblems::default();
    }
    let mut problems = RowProblems {
        sources: address_problem("source", &split_list(&row.sources)),
        destinations: address_problem("destination", &split_list(&row.destinations)),
        ..RowProblems::default()
    };
    let ports = split_list(&row.ports);
    let o = &row.original;
    let orig_has_ports = o
        .destination_ports
        .as_deref()
        .is_some_and(|p| !p.is_empty());
    let needs_ports = matches!(row.protocol, RuleProtocol::Tcp | RuleProtocol::Udp)
        && (row.protocol != o.protocol || orig_has_ports);
    if row.protocol == RuleProtocol::Icmp && !ports.is_empty() {
        problems.ports = Some("ICMP rules have no ports.".to_string());
    } else if needs_ports && ports.is_empty() {
        problems.ports =
            Some("Destination port(s) are required for TCP and UDP rules.".to_string());
    }
    let desc_len = row.description.trim().chars().count();
    if desc_len > MAX_DESCRIPTION {
        problems.description = Some(format!(
            "The description is {desc_len} characters; the most BinaryLane accepts is {MAX_DESCRIPTION}."
        ));
    }
    problems
}

/// The problems a row shows, hiding a problem in the field currently being typed in.
pub fn shown_problems(problems: &RowProblems, typing: Option<RowField>) -> RowProblems {
    let mut out = problems.clone();
    if let Some(field) = typing {
        match field {
            RowField::Sources => out.sources = None,
            RowField::Destinations => out.destinations = None,
            RowField::Ports => out.ports = None,
            RowField::Description => out.description = None,
        }
    }
    out
}

/// The problem to announce for a field that was left, read when it is said.
pub fn problem_to_say(rows: &[DraftRow], key: usize, field: RowField) -> Option<String> {
    let row = rows.iter().find(|r| r.key == key)?;
    problems_of(row).get(field).map(ToOwned::to_owned)
}

/// The number of rows that cannot be saved as they are.
pub fn rows_with_problems(rows: &[DraftRow]) -> usize {
    rows.iter().filter(|r| !problems_of(r).is_empty()).count()
}

/// What is waiting to be saved: rows edited, rows removed, and whether the kept rows are reordered.
pub fn pending_changes(rows: &[DraftRow]) -> PendingChanges {
    let kept: Vec<&DraftRow> = rows.iter().filter(|r| !r.removed).collect();
    let edited = kept.iter().filter(|r| is_edited(r)).count();
    let removed = rows.len() - kept.len();
    let reordered = kept.windows(2).any(|w| w[1].key < w[0].key);
    PendingChanges {
        edited,
        removed,
        reordered,
    }
}

pub fn has_pending_changes(rows: &[DraftRow]) -> bool {
    let c = pending_changes(rows);
    c.edited > 0 || c.removed > 0 || c.reordered
}

/// Whether a draft still says anything about `rules`, the server's rules as last read.
pub fn draft_applies(base: &[FirewallRule], rows: &[DraftRow], rules: &[FirewallRule]) -> bool {
    has_pending_changes(rows) || same_rules(base, rules)
}

/// "2 rules edited, 1 removed, order changed".
pub fn describe_pending(c: PendingChanges) -> String {
    let mut parts = Vec::new();
    if c.edited > 0 {
        parts.push(format!(
            "{} rule{} edited",
            c.edited,
            if c.edited == 1 { "" } else { "s" }
        ));
    }
    if c.removed > 0 {
        parts.push(format!("{} removed", c.removed));
    }
    if c.reordered {
        parts.push("order changed".to_string());
    }
    parts.join(", ")
}

/// The list with the item at `from` moved to `to`. Out-of-range or unmoved returns a copy as it was.
pub fn move_row<T: Clone>(rows: &[T], from: usize, to: usize) -> Vec<T> {
    let mut next = rows.to_vec();
    if from == to || from >= next.len() || to >= next.len() {
        return next;
    }
    let moved = next.remove(from);
    next.insert(to, moved);
    next
}

/// How long a finger stays still on a rule's handle before the rule lifts.
pub const ROW_HOLD_MS: u64 = 400;

/// Where a rule held at `from` lands if let go at height `y`, given the middle of every row in order.
pub fn drop_index_at(y: f64, middles: &[f64], from: usize) -> usize {
    if middles.is_empty() {
        return 0;
    }
    let above = middles.iter().filter(|&&m| m < y).count() as isize;
    let self_above = middles.get(from).is_some_and(|&m| m < y);
    let to = above - if self_above { 1 } else { 0 };
    to.clamp(0, (middles.len() - 1) as isize) as usize
}

/// The space between rules that a rule held at `from` goes into when dropped to end at `to`.
pub fn drop_gap_at(to: usize, from: usize) -> Option<usize> {
    if to == from {
        None
    } else if to < from {
        Some(to)
    } else {
        Some(to + 1)
    }
}

pub const EDGE_SCROLL_START_PX_S: f64 = 260.0;
pub const EDGE_SCROLL_MAX_PX_S: f64 = 6000.0;

/// The height of the zone at each end of the visible part of the list where a carried rule scrolls it.
pub fn edge_zone(visible_height: f64) -> f64 {
    (visible_height * 0.14).clamp(72.0, 140.0)
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EdgePull {
    pub dir: i8,
    pub depth: f64,
}

/// Which way a carried rule asks the list to scroll, and how far into that end's zone it is.
pub fn edge_pull(y: f64, top: f64, bottom: f64) -> EdgePull {
    let zone = edge_zone(bottom - top);
    if y < top + zone {
        EdgePull {
            dir: -1,
            depth: ((top + zone - y) / zone).min(1.5),
        }
    } else if y > bottom - zone {
        EdgePull {
            dir: 1,
            depth: ((y - (bottom - zone)) / zone).min(1.5),
        }
    } else {
        EdgePull { dir: 0, depth: 0.0 }
    }
}

/// The scroll speed, in pixels a second, after a carried rule has been held in an edge zone for `held_seconds`.
pub fn edge_scroll_speed(held_seconds: f64, depth: f64) -> f64 {
    let nearer = depth.clamp(0.35, 1.0);
    let ramp = EDGE_SCROLL_START_PX_S + 900.0 * held_seconds.max(0.0).powf(1.3);
    (ramp * nearer).min(EDGE_SCROLL_MAX_PX_S)
}

/// Whether two rule lists say the same, rule for rule and in the same order.
pub fn same_rules(a: &[FirewallRule], b: &[FirewallRule]) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b.iter())
            .all(|(x, y)| canonical_rule(x) == canonical_rule(y))
}

fn canonical_rule(
    r: &FirewallRule,
) -> (
    RuleAction,
    RuleProtocol,
    &[String],
    &[String],
    &[String],
    &str,
) {
    (
        r.action,
        r.protocol,
        &r.source_addresses,
        &r.destination_addresses,
        r.destination_ports.as_deref().unwrap_or(&[]),
        r.description.as_deref().unwrap_or("").trim(),
    )
}
