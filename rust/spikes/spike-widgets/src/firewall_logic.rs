//! Pure IPv4/CIDR validation, firewall draft diffing, first-match exposure analysis,
//! fleet audit flags, and matrix construction.
//!
//! Ported from BLDesk's `firewallRules.ts`, `firewallDraft.ts`, and `firewallMatrix.ts`
//! using fictional RFC 5737 / RFC 1918 fixture data.

use std::collections::{BTreeMap, BTreeSet};

pub const ANY_ADDRESS: &str = "0.0.0.0/0";
pub const MAX_DESCRIPTION: usize = 250;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Protocol {
    Tcp,
    Udp,
    Icmp,
    All,
}

impl Protocol {
    pub fn as_str(self) -> &'static str {
        match self {
            Protocol::Tcp => "tcp",
            Protocol::Udp => "udp",
            Protocol::Icmp => "icmp",
            Protocol::All => "all",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Protocol::Tcp => "TCP",
            Protocol::Udp => "UDP",
            Protocol::Icmp => "ICMP",
            Protocol::All => "ALL",
        }
    }

    pub fn from_str_lossy(s: &str) -> Self {
        match s.to_ascii_lowercase().as_str() {
            "tcp" => Protocol::Tcp,
            "udp" => Protocol::Udp,
            "icmp" => Protocol::Icmp,
            _ => Protocol::All,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RuleAction {
    Accept,
    Drop,
}

impl RuleAction {
    pub fn as_str(self) -> &'static str {
        match self {
            RuleAction::Accept => "accept",
            RuleAction::Drop => "drop",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            RuleAction::Accept => "Accept",
            RuleAction::Drop => "Drop",
        }
    }

    pub fn from_str_lossy(s: &str) -> Self {
        if s.eq_ignore_ascii_case("drop") {
            RuleAction::Drop
        } else {
            RuleAction::Accept
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FwRule {
    pub action: RuleAction,
    pub protocol: Protocol,
    pub source_addresses: Vec<String>,
    pub destination_addresses: Vec<String>,
    pub destination_ports: Vec<String>,
    pub description: String,
}

pub fn split_list(text: &str) -> Vec<String> {
    text.split(|c: char| c.is_whitespace() || c == ',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .collect()
}

pub fn parse_ipv4(text: &str) -> Option<u32> {
    let mut parts = text.trim().split('.');
    let mut out = 0u32;
    for _ in 0..4 {
        let octet = parts.next()?;
        if octet.is_empty() || octet.len() > 3 || !octet.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let val: u32 = octet.parse().ok()?;
        if val > 255 {
            return None;
        }
        out = (out << 8) | val;
    }
    if parts.next().is_some() {
        return None;
    }
    Some(out)
}

pub fn parse_ipv4_range(entry: &str) -> Option<(u32, u32)> {
    let trimmed = entry.trim();
    let mut parts = trimmed.split('/');
    let base = parse_ipv4(parts.next()?)?;
    let prefix = match parts.next() {
        None => 32u32,
        Some(bits) => {
            if parts.next().is_some()
                || bits.is_empty()
                || !bits.bytes().all(|b| b.is_ascii_digit())
            {
                return None;
            }
            let n: u32 = bits.parse().ok()?;
            if n > 32 {
                return None;
            }
            n
        }
    };
    let mask = if prefix == 0 {
        0
    } else {
        u32::MAX << (32 - prefix)
    };
    let first = base & mask;
    let last = first | !mask;
    Some((first, last))
}

pub fn is_ipv4_or_range(entry: &str) -> bool {
    parse_ipv4_range(entry).is_some()
}

pub fn parse_port_range(token: &str) -> Option<(u16, u16)> {
    let s = token.trim();
    let (a, b) = if let Some((l, r)) = s.split_once(':') {
        (l.trim(), Some(r.trim()))
    } else if let Some((l, r)) = s.split_once('-') {
        (l.trim(), Some(r.trim()))
    } else {
        (s, None)
    };
    let first: u16 = a.parse().ok()?;
    let last: u16 = match b {
        Some(r) => r.parse().ok()?,
        None => first,
    };
    if first == 0 || last < first {
        return None;
    }
    Some((first, last))
}

pub fn is_world(addresses: &[String]) -> bool {
    addresses.is_empty() || addresses.iter().any(|a| a.trim() == ANY_ADDRESS)
}

fn names_every_address(addresses: &[String]) -> bool {
    is_world(addresses)
}

fn is_local_block(range: (u32, u32)) -> bool {
    const LOCALS: [&str; 5] = [
        "10.0.0.0/8",
        "172.16.0.0/12",
        "192.168.0.0/16",
        "127.0.0.0/8",
        "169.254.0.0/16",
    ];
    LOCALS.iter().any(|b| {
        let Some((lo, hi)) = parse_ipv4_range(b) else {
            return false;
        };
        lo <= range.0 && range.1 <= hi
    })
}

fn destination_applies(list: &[String], to: Option<u32>) -> bool {
    if names_every_address(list) {
        return true;
    }
    match to {
        None => list
            .iter()
            .filter_map(|a| parse_ipv4_range(a))
            .any(|r| !is_local_block(r)),
        Some(ip) => list
            .iter()
            .filter_map(|a| parse_ipv4_range(a))
            .any(|(lo, hi)| lo <= ip && ip <= hi),
    }
}

fn destinations_cover(outer: &[String], inner: &[String]) -> bool {
    if names_every_address(outer) {
        return true;
    }
    if names_every_address(inner) {
        return false;
    }
    let wide: Vec<(u32, u32)> = outer.iter().filter_map(|a| parse_ipv4_range(a)).collect();
    inner.iter().all(|a| {
        let Some((lo, hi)) = parse_ipv4_range(a) else {
            return false;
        };
        wide.iter().any(|(wlo, whi)| *wlo <= lo && hi <= *whi)
    })
}

type Span = (u16, u16);
const ALL_PORTS: Span = (1, 65535);

fn port_spans(ports: &[String]) -> Vec<Span> {
    if ports.is_empty() {
        return vec![ALL_PORTS];
    }
    let mut out = Vec::new();
    for raw in ports {
        let s = raw.trim().to_ascii_lowercase();
        if s == "*" || s == "all" {
            return vec![ALL_PORTS];
        }
        if let Some(r) = parse_port_range(&s) {
            out.push(r);
        }
    }
    out
}

fn intersect_spans(a: &[Span], b: &[Span]) -> Vec<Span> {
    let mut out = Vec::new();
    for &(alo, ahi) in a {
        for &(blo, bhi) in b {
            let lo = alo.max(blo);
            let hi = ahi.min(bhi);
            if lo <= hi {
                out.push((lo, hi));
            }
        }
    }
    out
}

fn subtract_spans(from: &[Span], cut: &[Span]) -> Vec<Span> {
    let mut rest = from.to_vec();
    for &(clo, chi) in cut {
        let mut next = Vec::new();
        for (lo, hi) in rest {
            if chi < lo || clo > hi {
                next.push((lo, hi));
                continue;
            }
            if lo < clo {
                next.push((lo, clo - 1));
            }
            if hi > chi {
                next.push((chi + 1, hi));
            }
        }
        rest = next;
    }
    rest
}

fn joined_spans(mut spans: Vec<Span>) -> Vec<Span> {
    spans.sort_unstable();
    let mut out: Vec<Span> = Vec::new();
    for (lo, hi) in spans {
        if let Some(last) = out.last_mut()
            && lo <= last.1.saturating_add(1)
        {
            last.1 = last.1.max(hi);
        } else {
            out.push((lo, hi));
        }
    }
    out
}

fn reachable_ports(rules: &[FwRule], protocol: Protocol, to: Option<u32>) -> Vec<Span> {
    let mut open = Vec::new();
    let mut undecided = vec![ALL_PORTS];
    for r in rules {
        if undecided.is_empty() {
            break;
        }
        if r.protocol != Protocol::All && r.protocol != protocol {
            continue;
        }
        if !is_world(&r.source_addresses) || !destination_applies(&r.destination_addresses, to) {
            continue;
        }
        let drops = r.action == RuleAction::Drop;
        if drops && to.is_none() && !names_every_address(&r.destination_addresses) {
            continue;
        }
        let decided = intersect_spans(&undecided, &port_spans(&r.destination_ports));
        if !drops {
            open.extend(decided.iter().copied());
        }
        undecided = subtract_spans(&undecided, &decided);
    }
    open.extend(undecided);
    joined_spans(open)
}

fn world_ports(rules: &[FwRule], public_ips: &[&str], protocols: &[Protocol]) -> Vec<Span> {
    let mut spans = Vec::new();
    for ip_str in public_ips {
        let to = parse_ipv4(ip_str);
        for &p in protocols {
            spans.extend(reachable_ports(rules, p, to));
        }
    }
    joined_spans(spans)
}

fn spans_include(spans: &[Span], port: u16) -> bool {
    spans.iter().any(|&(lo, hi)| lo <= port && port <= hi)
}

pub fn exposes_tcp(rules: &[FwRule], port: u16, public_ips: &[&str]) -> bool {
    spans_include(&world_ports(rules, public_ips, &[Protocol::Tcp]), port)
}

pub fn exposure_label(rules: Option<&[FwRule]>, public_ips: &[&str]) -> String {
    let Some(rules) = rules else {
        return "?".to_owned();
    };
    let open = world_ports(rules, public_ips, &[Protocol::Tcp, Protocol::Udp]);
    if open.is_empty() {
        return "none".to_owned();
    }
    let closed = subtract_spans(&[ALL_PORTS], &open);
    if closed.is_empty() {
        return "all".to_owned();
    }
    let exceptions = closed.len() < open.len();
    let list: Vec<String> = (if exceptions { &closed } else { &open })
        .iter()
        .map(|&(lo, hi)| {
            if lo == hi {
                lo.to_string()
            } else {
                format!("{lo}:{hi}")
            }
        })
        .collect();
    let shown = list.iter().take(4).cloned().collect::<Vec<_>>().join(" ");
    let text = if list.len() > 4 {
        format!("{shown} +{}", list.len() - 4)
    } else {
        shown
    };
    if exceptions {
        format!("all but {text}")
    } else {
        text
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum AuditLevel {
    Red,
    Amber,
    Info,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuditFlag {
    pub level: AuditLevel,
    pub code: &'static str,
    pub text: String,
}

fn catches_all(r: &FwRule) -> bool {
    r.protocol == Protocol::All && r.destination_ports.is_empty() && is_world(&r.source_addresses)
}

pub fn audit_server(
    rules: Option<&[FwRule]>,
    account_ips: &BTreeSet<String>,
    public_ips: &[&str],
) -> Vec<AuditFlag> {
    let Some(rules) = rules else {
        return vec![AuditFlag {
            level: AuditLevel::Amber,
            code: "unreadable",
            text: "Unreadable".to_owned(),
        }];
    };
    if rules.is_empty() {
        return vec![AuditFlag {
            level: AuditLevel::Amber,
            code: "no-rules",
            text: "No rules (all open)".to_owned(),
        }];
    }
    let mut flags = Vec::new();
    let reachable = world_ports(rules, public_ips, &[Protocol::Tcp]);
    const ADMIN: [(u16, &str); 4] = [(22, "SSH"), (3389, "RDP"), (5900, "VNC"), (2375, "Docker")];
    for (port, name) in ADMIN {
        if spans_include(&reachable, port) {
            flags.push(AuditFlag {
                level: AuditLevel::Red,
                code: if port == 22 {
                    "ssh-world"
                } else {
                    "admin-world"
                },
                text: format!("{name} ({port}) open"),
            });
        }
    }
    const DB: [(u16, &str); 4] = [
        (3306, "MySQL"),
        (5432, "Postgres"),
        (6379, "Redis"),
        (27017, "Mongo"),
    ];
    for (port, name) in DB {
        if spans_include(&reachable, port) {
            flags.push(AuditFlag {
                level: AuditLevel::Amber,
                code: "db-world",
                text: format!("{name} ({port}) open"),
            });
        }
    }
    let mut catch_drops: Vec<&FwRule> = Vec::new();
    let mut shadowed = 0usize;
    for r in rules {
        if catch_drops
            .iter()
            .any(|d| destinations_cover(&d.destination_addresses, &r.destination_addresses))
        {
            shadowed += 1;
        } else if r.action == RuleAction::Drop && catches_all(r) {
            catch_drops.push(r);
        }
    }
    if shadowed > 0 {
        flags.push(AuditFlag {
            level: AuditLevel::Amber,
            code: "shadowed",
            text: format!("{shadowed} shadowed"),
        });
    }
    let mut unknown = BTreeSet::new();
    for r in rules {
        for a in &r.source_addresses {
            let t = a.trim();
            if t.is_empty() || t == ANY_ADDRESS {
                continue;
            }
            if let Some(range) = parse_ipv4_range(t)
                && is_local_block(range)
            {
                continue;
            }
            let host = t.split('/').next().unwrap_or(t);
            let single = !t.contains('/') || t.ends_with("/32");
            if single && !account_ips.contains(host) {
                unknown.insert(host.to_owned());
            }
        }
    }
    if !unknown.is_empty() {
        flags.push(AuditFlag {
            level: AuditLevel::Info,
            code: "unknown-address",
            text: format!("{} external IP", unknown.len()),
        });
    }
    flags
}

pub fn worst_level(flags: &[AuditFlag]) -> Option<AuditLevel> {
    flags.iter().map(|f| f.level).min()
}

// ---------------------------------------------------------------------------
// Rule Signature & Matrix
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CellState {
    Accept,
    Drop,
    Mixed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MatrixColumn {
    pub sig: String,
    pub protocol: String,
    pub ports: String,
    pub source: String,
    pub count: usize,
    pub description: Option<String>,
}

#[derive(Clone, Debug)]
pub struct FleetMatrix {
    pub columns: Vec<MatrixColumn>,
    pub cells: BTreeMap<u32, BTreeMap<String, CellState>>,
}

fn norm_ports(ports: &[String]) -> String {
    if ports.is_empty() {
        return "*".to_owned();
    }
    let mut list: Vec<String> = ports
        .iter()
        .map(|p| p.trim().to_owned())
        .filter(|p| !p.is_empty())
        .collect();
    list.sort_by_key(|p| parse_port_range(p).map_or(u16::MAX, |(a, _)| a));
    list.join(",")
}

fn norm_addrs(addrs: &[String]) -> String {
    if is_world(addrs) {
        return "any".to_owned();
    }
    let mut set = BTreeSet::new();
    for a in addrs {
        let t = a.trim().to_ascii_lowercase();
        if !t.is_empty() {
            set.insert(t);
        }
    }
    set.into_iter().collect::<Vec<_>>().join(",")
}

pub fn rule_signature(r: &FwRule) -> String {
    format!(
        "{} {} <- {}",
        r.protocol.as_str(),
        norm_ports(&r.destination_ports),
        norm_addrs(&r.source_addresses)
    )
}

struct MatrixCount {
    count: usize,
    protocol: String,
    ports: String,
    source: String,
    descs: BTreeMap<String, usize>,
}

pub fn build_matrix(rules_by_server: &[(u32, Option<&[FwRule]>)]) -> FleetMatrix {
    let mut counts: BTreeMap<String, MatrixCount> = BTreeMap::new();
    let mut cells: BTreeMap<u32, BTreeMap<String, CellState>> = BTreeMap::new();

    for &(server_id, maybe_rules) in rules_by_server {
        let mut row = BTreeMap::new();
        if let Some(rules) = maybe_rules {
            let mut seen_here = BTreeSet::new();
            for r in rules {
                let sig = rule_signature(r);
                let action = match r.action {
                    RuleAction::Accept => CellState::Accept,
                    RuleAction::Drop => CellState::Drop,
                };
                row.entry(sig.clone())
                    .and_modify(|prev| {
                        if *prev != action {
                            *prev = CellState::Mixed;
                        }
                    })
                    .or_insert(action);
                if seen_here.insert(sig.clone()) {
                    let entry = counts.entry(sig.clone()).or_insert_with(|| MatrixCount {
                        count: 0,
                        protocol: r.protocol.as_str().to_owned(),
                        ports: norm_ports(&r.destination_ports),
                        source: norm_addrs(&r.source_addresses),
                        descs: BTreeMap::new(),
                    });
                    entry.count += 1;
                    let d = r.description.trim();
                    if !d.is_empty() {
                        *entry.descs.entry(d.to_owned()).or_insert(0) += 1;
                    }
                }
            }
        }
        cells.insert(server_id, row);
    }

    let mut columns: Vec<MatrixColumn> = counts
        .into_iter()
        .map(|(sig, mc)| {
            let description = mc.descs.into_iter().max_by_key(|(_, n)| *n).map(|(d, _)| d);
            MatrixColumn {
                sig,
                protocol: mc.protocol,
                ports: mc.ports,
                source: mc.source,
                count: mc.count,
                description,
            }
        })
        .collect();
    columns.sort_by(|a, b| {
        b.count
            .cmp(&a.count)
            .then_with(|| a.protocol.cmp(&b.protocol))
            .then_with(|| a.ports.cmp(&b.ports))
            .then_with(|| a.source.cmp(&b.source))
    });
    FleetMatrix { columns, cells }
}

// ---------------------------------------------------------------------------
// Draft editing, validation, and line diff
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq)]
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

    pub fn summary(&self) -> String {
        [
            self.sources.as_deref(),
            self.destinations.as_deref(),
            self.ports.as_deref(),
            self.description.as_deref(),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" ")
    }
}

pub fn validate_rule_fields(
    protocol: Protocol,
    sources_text: &str,
    dests_text: &str,
    ports_text: &str,
    description: &str,
    original: Option<&FwRule>,
) -> RowProblems {
    let sources = split_list(sources_text);
    let source_err = if sources.is_empty() {
        Some(format!("Enter source IPv4 or {ANY_ADDRESS}."))
    } else {
        sources
            .iter()
            .find(|a| !is_ipv4_or_range(a))
            .map(|bad| format!("\"{bad}\" is not an IPv4 address or CIDR."))
    };

    let dests = split_list(dests_text);
    let dest_err = if dests.is_empty() {
        Some(format!("Enter destination IPv4 or {ANY_ADDRESS}."))
    } else {
        dests
            .iter()
            .find(|a| !is_ipv4_or_range(a))
            .map(|bad| format!("\"{bad}\" is not an IPv4 address or CIDR."))
    };

    let ports = split_list(ports_text);
    let needs_ports = matches!(protocol, Protocol::Tcp | Protocol::Udp)
        && original.is_none_or(|o| o.protocol != protocol || !o.destination_ports.is_empty());
    let port_err = if protocol == Protocol::Icmp && !ports.is_empty() {
        Some("ICMP rules have no ports.".to_owned())
    } else if needs_ports && ports.is_empty() {
        Some("Port(s) required for TCP/UDP.".to_owned())
    } else {
        ports
            .iter()
            .find(|p| parse_port_range(p).is_none())
            .map(|bad| format!("Invalid port \"{bad}\" (use 22 or 8000:9000)."))
    };

    let desc_err = if description.trim().len() > MAX_DESCRIPTION {
        Some(format!(
            "Description exceeds {MAX_DESCRIPTION} chars ({}).",
            description.trim().len()
        ))
    } else {
        None
    };

    RowProblems {
        sources: source_err,
        destinations: dest_err,
        ports: port_err,
        description: desc_err,
    }
}

pub fn describe_rule(r: &FwRule) -> String {
    let ports = if r.destination_ports.is_empty() {
        "*".to_owned()
    } else {
        r.destination_ports.join(",")
    };
    let src = if r.source_addresses.is_empty() {
        ANY_ADDRESS.to_owned()
    } else {
        r.source_addresses.join(",")
    };
    let dst = if r.destination_addresses.is_empty() {
        ANY_ADDRESS.to_owned()
    } else {
        r.destination_addresses.join(",")
    };
    let desc = if r.description.trim().is_empty() {
        String::new()
    } else {
        format!("  # {}", r.description.trim())
    };
    format!(
        "{:<6} {:<4} {:<10} {} -> {}{}",
        r.action.label().to_ascii_uppercase(),
        r.protocol.label(),
        ports,
        src,
        dst,
        desc
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiffKind {
    Same,
    Add,
    Remove,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffLine {
    pub kind: DiffKind,
    pub text: String,
}

/// Simple LCS diff for rule lists so Save previews read clearly.
pub fn diff_lines(before: &[String], after: &[String]) -> Vec<DiffLine> {
    let n = before.len();
    let m = after.len();
    let mut dp = vec![vec![0usize; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            dp[i][j] = if before[i] == after[j] {
                dp[i + 1][j + 1] + 1
            } else {
                dp[i + 1][j].max(dp[i][j + 1])
            };
        }
    }
    let mut out = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < n && j < m {
        if before[i] == after[j] {
            out.push(DiffLine {
                kind: DiffKind::Same,
                text: before[i].clone(),
            });
            i += 1;
            j += 1;
        } else if dp[i + 1][j] >= dp[i][j + 1] {
            out.push(DiffLine {
                kind: DiffKind::Remove,
                text: before[i].clone(),
            });
            i += 1;
        } else {
            out.push(DiffLine {
                kind: DiffKind::Add,
                text: after[j].clone(),
            });
            j += 1;
        }
    }
    while i < n {
        out.push(DiffLine {
            kind: DiffKind::Remove,
            text: before[i].clone(),
        });
        i += 1;
    }
    while j < m {
        out.push(DiffLine {
            kind: DiffKind::Add,
            text: after[j].clone(),
        });
        j += 1;
    }
    out
}

/// Insert a new rule ahead of the first catch-all drop that would swallow it.
pub fn insert_rule(existing: &[FwRule], rule: FwRule) -> Vec<FwRule> {
    let mut next = existing.to_vec();
    if rule.action == RuleAction::Drop && catches_all(&rule) {
        next.push(rule);
        return next;
    }
    if let Some(pos) = next.iter().position(|r| {
        r.action == RuleAction::Drop
            && catches_all(r)
            && destinations_cover(&r.destination_addresses, &rule.destination_addresses)
    }) {
        next.insert(pos, rule);
    } else {
        next.push(rule);
    }
    next
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(
        action: RuleAction,
        proto: Protocol,
        src: &[&str],
        dst: &[&str],
        ports: &[&str],
    ) -> FwRule {
        FwRule {
            action,
            protocol: proto,
            source_addresses: src.iter().map(|s| (*s).to_owned()).collect(),
            destination_addresses: dst.iter().map(|s| (*s).to_owned()).collect(),
            destination_ports: ports.iter().map(|s| (*s).to_owned()).collect(),
            description: String::new(),
        }
    }

    #[test]
    fn first_match_exposure_and_audit() {
        let rules = vec![
            r(
                RuleAction::Accept,
                Protocol::Tcp,
                &["203.0.113.10/32"],
                &["0.0.0.0/0"],
                &["22"],
            ),
            r(
                RuleAction::Accept,
                Protocol::Tcp,
                &["0.0.0.0/0"],
                &["0.0.0.0/0"],
                &["80", "443"],
            ),
            r(
                RuleAction::Drop,
                Protocol::All,
                &["0.0.0.0/0"],
                &["0.0.0.0/0"],
                &[],
            ),
        ];
        assert!(!exposes_tcp(&rules, 22, &["192.0.2.10"]));
        assert!(exposes_tcp(&rules, 443, &["192.0.2.10"]));
        assert_eq!(exposure_label(Some(&rules), &["192.0.2.10"]), "80 443");

        let no_drop = &rules[..2];
        assert!(exposes_tcp(no_drop, 22, &["192.0.2.10"]));
        let flags = audit_server(Some(no_drop), &BTreeSet::new(), &["192.0.2.10"]);
        assert!(flags.iter().any(|f| f.code == "ssh-world"));
    }

    #[test]
    fn ipv4_and_port_validation() {
        assert!(is_ipv4_or_range("192.0.2.1"));
        assert!(is_ipv4_or_range("10.240.0.0/16"));
        assert!(!is_ipv4_or_range("999.0.0.1"));
        assert!(!is_ipv4_or_range("192.0.2.1/33"));
        assert_eq!(parse_port_range("8000:9000"), Some((8000, 9000)));
        assert_eq!(parse_port_range("22"), Some((22, 22)));
        assert_eq!(parse_port_range("0"), None);
    }

    #[test]
    fn insert_before_catch_all_drop() {
        let base = vec![r(
            RuleAction::Drop,
            Protocol::All,
            &["0.0.0.0/0"],
            &["0.0.0.0/0"],
            &[],
        )];
        let ssh = r(
            RuleAction::Accept,
            Protocol::Tcp,
            &["203.0.113.10/32"],
            &["0.0.0.0/0"],
            &["22"],
        );
        let out = insert_rule(&base, ssh);
        assert_eq!(out[0].protocol, Protocol::Tcp);
        assert_eq!(out[1].action, RuleAction::Drop);
    }
}
