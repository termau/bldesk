//! Fleet-wide firewall matrix and exposure/security audit.
//!
//! BinaryLane's advanced firewall is first-match, stateless, with no implicit deny.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use serde::{Deserialize, Serialize};

use crate::firewall::mpanel::parse_ipv4_octets;
use crate::firewall::rules::FirewallRuleLike;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CellState {
    Accept,
    Drop,
    Mixed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MatrixColumn {
    /// Stable key: protocol + ports + source, independent of action and description.
    pub sig: String,
    pub protocol: String,
    pub ports: String,
    pub source: String,
    /// Servers that have a rule with this signature.
    pub count: usize,
    /// Most common description for the signature, for the header tooltip.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Matrix {
    pub columns: Vec<MatrixColumn>,
    /// serverId -> (sig -> state)
    pub cells: BTreeMap<i64, BTreeMap<String, CellState>>,
}

/// Only `0.0.0.0/0` means any address (or an empty list).
pub fn is_world(addresses: Option<&[String]>) -> bool {
    let Some(list) = addresses.filter(|l| !l.is_empty()) else {
        return true;
    };
    list.iter()
        .any(|a| a.trim().eq_ignore_ascii_case("0.0.0.0/0"))
}

/// Parse a port token like `"22"`, `"8000:9000"`, or `"8000-9000"`.
fn port_range(token: &str) -> Option<(u32, u32)> {
    let s = token.trim();
    if s.is_empty() {
        return None;
    }
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    if i == 0 {
        return None;
    }
    let first: u32 = s[..i].parse().ok()?;
    if i == bytes.len() {
        return Some((first, first));
    }
    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    if i >= bytes.len() || (bytes[i] != b'-' && bytes[i] != b':') {
        return None;
    }
    i += 1;
    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    let start = i;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    if i == start || i != bytes.len() {
        return None;
    }
    let second: u32 = s[start..i].parse().ok()?;
    Some((first, second))
}

fn norm_ports(ports: Option<&[String]>) -> String {
    let Some(list) = ports.filter(|p| !p.is_empty()) else {
        return "*".to_string();
    };
    let mut items: Vec<String> = list
        .iter()
        .map(|p| p.trim())
        .filter(|p| !p.is_empty())
        .map(ToOwned::to_owned)
        .collect();
    items.sort_by_key(|p| port_range(p).map(|(lo, _)| lo).unwrap_or(u32::MAX));
    items.join(",")
}

fn norm_addrs(addrs: Option<&[String]>) -> String {
    let Some(list) = addrs.filter(|a| !a.is_empty()) else {
        return "any".to_string();
    };
    let cleaned: Vec<String> = list
        .iter()
        .map(|a| a.trim().to_ascii_lowercase())
        .filter(|a| !a.is_empty())
        .collect();
    if cleaned.iter().any(|a| a == "0.0.0.0/0") {
        return "any".to_string();
    }
    let set: BTreeSet<String> = cleaned.into_iter().collect();
    set.into_iter().collect::<Vec<_>>().join(",")
}

/// protocol + ports + source; action and description deliberately excluded.
pub fn rule_signature(r: &dyn FirewallRuleLike) -> String {
    let proto = r.protocol().unwrap_or("all").to_ascii_lowercase();
    format!(
        "{proto} {} \u{2190} {}",
        norm_ports(r.destination_ports()),
        norm_addrs(r.source_addresses())
    )
}

pub fn parse_signature(sig: &str) -> (String, String, String) {
    if let Some((left, source)) = sig.split_once(" \u{2190} ")
        && let Some((protocol, ports)) = left.split_once(' ')
    {
        return (protocol.to_string(), ports.to_string(), source.to_string());
    }
    (sig.to_string(), String::new(), String::new())
}

/// Does a port list (e.g. `["22", "8000:9000"]` or none = all) include `port`?
pub fn ports_include(ports: Option<&[String]>, port: u32) -> bool {
    let Some(list) = ports.filter(|p| !p.is_empty()) else {
        return true;
    };
    for p in list {
        let s = p.trim();
        if s.is_empty() {
            continue;
        }
        if s == "*" || s.eq_ignore_ascii_case("all") {
            return true;
        }
        if let Some((lo, hi)) = port_range(s)
            && port >= lo
            && port <= hi
        {
            return true;
        }
    }
    false
}

/// Minimal IPv4 network entry for server address extraction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetworkV4 {
    pub ip_address: String,
    pub network_type: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ServerNetworkInfo {
    pub v4: Option<Vec<NetworkV4>>,
    pub failover_ips: Vec<String>,
}

fn ipv4_u32(text: &str) -> Option<u32> {
    parse_ipv4_octets(text.trim()).map(u32::from_be_bytes)
}

fn ipv4_range(entry: &str) -> Option<(u32, u32)> {
    let mut parts = entry.trim().split('/');
    let base = parts.next()?;
    let bits = parts.next();
    if parts.next().is_some() {
        return None;
    }
    let at = ipv4_u32(base)?;
    let length: u32 = match bits {
        None => 32,
        Some(b) => {
            let t = b.trim();
            if t.is_empty() || !t.bytes().all(|c| c.is_ascii_digit()) {
                return None;
            }
            t.parse().ok()?
        }
    };
    if length > 32 {
        return None;
    }
    if length == 0 {
        return Some((0, u32::MAX));
    }
    let mask = u32::MAX << (32 - length);
    let first = at & mask;
    let last = first | !mask;
    Some((first, last))
}

/// The public IPv4 addresses a server answers on: its public networks and any failover IPs.
/// `None` when its networks were not read.
pub fn public_addresses_of(server: &ServerNetworkInfo) -> Option<Vec<String>> {
    let v4 = server.v4.as_ref()?;
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for addr in v4
        .iter()
        .filter(|n| n.network_type == "public")
        .map(|n| n.ip_address.as_str())
        .chain(server.failover_ips.iter().map(String::as_str))
    {
        if !addr.is_empty() && ipv4_u32(addr).is_some() && seen.insert(addr.to_string()) {
            out.push(addr.to_string());
        }
    }
    Some(out)
}

fn names_every_address(list: Option<&[String]>) -> bool {
    let entries: Vec<&str> = list
        .unwrap_or(&[])
        .iter()
        .map(|a| a.trim())
        .filter(|a| !a.is_empty())
        .collect();
    entries.is_empty() || entries.iter().any(|a| a.eq_ignore_ascii_case("0.0.0.0/0"))
}

const LOCAL_BLOCK_STRS: &[&str] = &[
    "10.0.0.0/8",
    "172.16.0.0/12",
    "192.168.0.0/16",
    "127.0.0.0/8",
    "169.254.0.0/16",
];

fn inside_local(range: (u32, u32)) -> bool {
    LOCAL_BLOCK_STRS
        .iter()
        .any(|block| ipv4_range(block).is_some_and(|(lo, hi)| lo <= range.0 && range.1 <= hi))
}

/// Could a rule that lists these destinations apply to traffic sent to the IPv4 address `to`?
pub fn destination_applies(list: Option<&[String]>, to: Option<&str>) -> bool {
    if names_every_address(list) {
        return true;
    }
    let entries: Vec<&str> = list
        .unwrap_or(&[])
        .iter()
        .map(|a| a.trim())
        .filter(|a| !a.is_empty())
        .collect();
    match to {
        None => entries
            .iter()
            .any(|a| ipv4_range(a).is_some_and(|r| !inside_local(r))),
        Some(addr) => {
            let Some(at) = ipv4_u32(addr) else {
                return false;
            };
            entries
                .iter()
                .any(|a| ipv4_range(a).is_some_and(|(lo, hi)| lo <= at && at <= hi))
        }
    }
}

fn destinations_cover(outer: Option<&[String]>, inner: Option<&[String]>) -> bool {
    if names_every_address(outer) {
        return true;
    }
    if names_every_address(inner) {
        return false;
    }
    let wide_ranges: Vec<Option<(u32, u32)>> = outer
        .unwrap_or(&[])
        .iter()
        .map(|a| a.trim())
        .filter(|a| !a.is_empty())
        .map(ipv4_range)
        .collect();
    inner
        .unwrap_or(&[])
        .iter()
        .map(|a| a.trim())
        .filter(|a| !a.is_empty())
        .all(|a| {
            ipv4_range(a).is_some_and(|(lo, hi)| {
                wide_ranges
                    .iter()
                    .flatten()
                    .any(|&(wlo, whi)| wlo <= lo && hi <= whi)
            })
        })
}

type Span = (u32, u32);
const ALL_PORTS: Span = (1, 65535);

fn port_spans(ports: Option<&[String]>) -> Vec<Span> {
    let Some(list) = ports.filter(|p| !p.is_empty()) else {
        return vec![ALL_PORTS];
    };
    let mut spans = Vec::new();
    for raw in list {
        let s = raw.trim().to_ascii_lowercase();
        if s.is_empty() {
            continue;
        }
        if s == "*" || s == "all" {
            return vec![ALL_PORTS];
        }
        if let Some((lo, hi)) = port_range(&s) {
            let first = lo.max(ALL_PORTS.0);
            let last = hi.min(ALL_PORTS.1);
            if first <= last {
                spans.push((first, last));
            }
        }
    }
    spans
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

fn join_spans(mut spans: Vec<Span>) -> Vec<Span> {
    spans.sort_by_key(|s| s.0);
    let mut out: Vec<Span> = Vec::new();
    for (lo, hi) in spans {
        if let Some(last) = out.last_mut()
            && lo <= last.1.saturating_add(1)
        {
            last.1 = last.1.max(hi);
            continue;
        }
        out.push((lo, hi));
    }
    out
}

fn reachable_ports<R: FirewallRuleLike>(
    rules: &[R],
    protocol: &str,
    to: Option<&str>,
) -> Vec<Span> {
    let mut open = Vec::new();
    let mut undecided = vec![ALL_PORTS];
    for r in rules {
        if undecided.is_empty() {
            break;
        }
        let proto = r.protocol().unwrap_or("all").to_ascii_lowercase();
        if proto != "all" && proto != protocol {
            continue;
        }
        if !is_world(r.source_addresses()) || !destination_applies(r.destination_addresses(), to) {
            continue;
        }
        let drops = r.action().unwrap_or("").eq_ignore_ascii_case("drop");
        if drops && to.is_none() && !names_every_address(r.destination_addresses()) {
            continue;
        }
        let decided = intersect_spans(&undecided, &port_spans(r.destination_ports()));
        if !drops {
            open.extend_from_slice(&decided);
        }
        undecided = subtract_spans(&undecided, &decided);
    }
    open.extend_from_slice(&undecided);
    join_spans(open)
}

fn world_ports<R: FirewallRuleLike>(
    rules: &[R],
    public_addresses: Option<&[String]>,
    protocols: &[&str],
) -> Vec<Span> {
    let mut all = Vec::new();
    match public_addresses {
        None => {
            for &p in protocols {
                all.extend(reachable_ports(rules, p, None));
            }
        }
        Some(addrs) => {
            for addr in addrs {
                for &p in protocols {
                    all.extend(reachable_ports(rules, p, Some(addr.as_str())));
                }
            }
        }
    }
    join_spans(all)
}

fn spans_include(spans: &[Span], port: u32) -> bool {
    spans.iter().any(|&(lo, hi)| lo <= port && port <= hi)
}

/// Does the world reach TCP `port` on this server?
pub fn exposes<R: FirewallRuleLike>(
    rules: Option<&[R]>,
    port: u32,
    public_addresses: Option<&[String]>,
) -> bool {
    let Some(list) = rules else {
        return false;
    };
    spans_include(&world_ports(list, public_addresses, &["tcp"]), port)
}

/// `"22 80 443"` / `"all"` / `"all but 22 3389"` / `"none"` from a server's rule list; `None` = `"?"`.
pub fn exposure_label<R: FirewallRuleLike>(
    rules: Option<&[R]>,
    public_addresses: Option<&[String]>,
) -> String {
    let Some(list) = rules else {
        return "?".to_string();
    };
    let open = world_ports(list, public_addresses, &["tcp", "udp"]);
    if open.is_empty() {
        return "none".to_string();
    }
    let closed = subtract_spans(&[ALL_PORTS], &open);
    if closed.is_empty() {
        return "all".to_string();
    }
    let exceptions = closed.len() < open.len();
    let chosen = if exceptions { &closed } else { &open };
    let named: Vec<String> = chosen
        .iter()
        .map(|&(lo, hi)| {
            if lo == hi {
                lo.to_string()
            } else {
                format!("{lo}:{hi}")
            }
        })
        .collect();
    let shown = named.iter().take(4).cloned().collect::<Vec<_>>().join(" ");
    let text = if named.len() > 4 {
        format!("{shown} +{}", named.len() - 4)
    } else {
        shown
    };
    if exceptions {
        format!("all but {text}")
    } else {
        text
    }
}

pub fn build_matrix<R: FirewallRuleLike>(
    rules_by_server: &BTreeMap<i64, Option<Vec<R>>>,
) -> Matrix {
    let mut counts: HashMap<String, (usize, HashMap<String, usize>)> = HashMap::new();
    let mut cells: BTreeMap<i64, BTreeMap<String, CellState>> = BTreeMap::new();

    for (&server_id, maybe_rules) in rules_by_server {
        let mut row: BTreeMap<String, CellState> = BTreeMap::new();
        if let Some(rules) = maybe_rules {
            let mut seen_here = BTreeSet::new();
            for r in rules {
                let sig = rule_signature(r);
                let action = if r.action().unwrap_or("").eq_ignore_ascii_case("drop") {
                    CellState::Drop
                } else {
                    CellState::Accept
                };
                row.entry(sig.clone())
                    .and_modify(|prev| {
                        if *prev != action {
                            *prev = CellState::Mixed;
                        }
                    })
                    .or_insert(action);
                if seen_here.insert(sig.clone()) {
                    let entry = counts.entry(sig).or_insert_with(|| (0, HashMap::new()));
                    entry.0 += 1;
                    if let Some(d) = r.description().map(str::trim).filter(|s| !s.is_empty()) {
                        *entry.1.entry(d.to_string()).or_insert(0) += 1;
                    }
                }
            }
        }
        cells.insert(server_id, row);
    }

    let mut columns: Vec<MatrixColumn> = counts
        .into_iter()
        .map(|(sig, (count, descriptions))| {
            let (protocol, ports, source) = parse_signature(&sig);
            let description = descriptions
                .into_iter()
                .max_by(|a, b| a.1.cmp(&b.1).then_with(|| b.0.cmp(&a.0)))
                .map(|(d, _)| d);
            MatrixColumn {
                sig,
                protocol,
                ports,
                source,
                count,
                description,
            }
        })
        .collect();

    columns.sort_by(|a, b| {
        b.count
            .cmp(&a.count)
            .then_with(|| a.protocol.cmp(&b.protocol))
            .then_with(|| cmp_numeric(&a.ports, &b.ports))
    });

    Matrix { columns, cells }
}

fn cmp_numeric(a: &str, b: &str) -> std::cmp::Ordering {
    let mut ai = a.as_bytes().iter().peekable();
    let mut bi = b.as_bytes().iter().peekable();
    loop {
        match (ai.peek(), bi.peek()) {
            (None, None) => return std::cmp::Ordering::Equal,
            (None, Some(_)) => return std::cmp::Ordering::Less,
            (Some(_), None) => return std::cmp::Ordering::Greater,
            (Some(&&ac), Some(&&bc)) => {
                if ac.is_ascii_digit() && bc.is_ascii_digit() {
                    let mut an = String::new();
                    while let Some(&&c) = ai.peek() {
                        if c.is_ascii_digit() {
                            an.push(c as char);
                            ai.next();
                        } else {
                            break;
                        }
                    }
                    let mut bn = String::new();
                    while let Some(&&c) = bi.peek() {
                        if c.is_ascii_digit() {
                            bn.push(c as char);
                            bi.next();
                        } else {
                            break;
                        }
                    }
                    let ord = an
                        .parse::<u128>()
                        .unwrap_or(0)
                        .cmp(&bn.parse::<u128>().unwrap_or(0));
                    if ord != std::cmp::Ordering::Equal {
                        return ord;
                    }
                } else {
                    let ord = ac.cmp(&bc);
                    if ord != std::cmp::Ordering::Equal {
                        return ord;
                    }
                    ai.next();
                    bi.next();
                }
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AuditCode {
    NoRules,
    Unreadable,
    SshWorld,
    AdminWorld,
    DbWorld,
    Shadowed,
    UnknownAddress,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AuditLevel {
    Red,
    Amber,
    Info,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditFlag {
    pub code: AuditCode,
    pub level: AuditLevel,
    pub text: String,
}

const ADMIN_PORTS: &[(u32, &str)] = &[
    (22, "SSH"),
    (3389, "RDP"),
    (5900, "VNC"),
    (2375, "Docker API"),
    (2376, "Docker API (TLS)"),
];

const DB_PORTS: &[(u32, &str)] = &[
    (3306, "MySQL"),
    (5432, "PostgreSQL"),
    (6379, "Redis"),
    (27017, "MongoDB"),
    (9200, "Elasticsearch"),
    (11211, "memcached"),
];

fn is_private_or_local(addr: &str) -> bool {
    let a = addr.split('/').next().unwrap_or(addr).to_ascii_lowercase();
    if a == "::1"
        || a.starts_with("10.")
        || a.starts_with("192.168.")
        || a.starts_with("127.")
        || a.starts_with("169.254.")
        || a.starts_with("fc")
        || a.starts_with("fd")
        || a.starts_with("fe80")
    {
        return true;
    }
    if let Some(rest) = a.strip_prefix("172.")
        && let Some((second, _)) = rest.split_once('.')
        && let Ok(n) = second.parse::<u8>()
    {
        return (16..=31).contains(&n);
    }
    false
}

fn catches_all(r: &dyn FirewallRuleLike) -> bool {
    let proto = r.protocol().unwrap_or("all").to_ascii_lowercase();
    proto == "all"
        && r.destination_ports().is_none_or(|p| p.is_empty())
        && is_world(r.source_addresses())
}

/// Flags for one server's rule list.
pub fn audit_server<R: FirewallRuleLike>(
    rules: Option<&[R]>,
    account_addresses: &BTreeSet<String>,
    public_addresses: Option<&[String]>,
) -> Vec<AuditFlag> {
    let Some(list) = rules else {
        return vec![AuditFlag {
            code: AuditCode::Unreadable,
            level: AuditLevel::Amber,
            text: "Rules could not be read".to_string(),
        }];
    };
    if list.is_empty() {
        return vec![AuditFlag {
            code: AuditCode::NoRules,
            level: AuditLevel::Amber,
            text: "No firewall rules \u{2014} everything inbound is allowed".to_string(),
        }];
    }

    let mut flags = Vec::new();
    let reachable = world_ports(list, public_addresses, &["tcp"]);

    for &(port, name) in ADMIN_PORTS {
        if spans_include(&reachable, port) {
            flags.push(AuditFlag {
                code: if port == 22 {
                    AuditCode::SshWorld
                } else {
                    AuditCode::AdminWorld
                },
                level: AuditLevel::Red,
                text: format!("{name} ({port}) open to the world"),
            });
        }
    }
    for &(port, name) in DB_PORTS {
        if spans_include(&reachable, port) {
            flags.push(AuditFlag {
                code: AuditCode::DbWorld,
                level: AuditLevel::Amber,
                text: format!("{name} ({port}) open to the world"),
            });
        }
    }

    let mut catch_all_drops: Vec<&R> = Vec::new();
    let mut shadowed = 0usize;
    for r in list {
        if catch_all_drops
            .iter()
            .any(|drop| destinations_cover(drop.destination_addresses(), r.destination_addresses()))
        {
            shadowed += 1;
        } else if r.action().unwrap_or("").eq_ignore_ascii_case("drop") && catches_all(r) {
            catch_all_drops.push(r);
        }
    }
    if shadowed > 0 {
        flags.push(AuditFlag {
            code: AuditCode::Shadowed,
            level: AuditLevel::Amber,
            text: format!(
                "{shadowed} rule{} after a catch-all drop never match",
                if shadowed == 1 { "" } else { "s" }
            ),
        });
    }

    let mut unknown = Vec::new();
    let mut seen_unknown = BTreeSet::new();
    for r in list {
        for a in r.source_addresses().unwrap_or(&[]) {
            let t = a.trim();
            if t.is_empty() || t.eq_ignore_ascii_case("0.0.0.0/0") || is_private_or_local(t) {
                continue;
            }
            let host = t.split('/').next().unwrap_or(t);
            let single = !t.contains('/') || t.ends_with("/32") || t.ends_with("/128");
            if single && !account_addresses.contains(host) && seen_unknown.insert(host.to_string())
            {
                unknown.push(host.to_string());
            }
        }
    }
    if !unknown.is_empty() {
        let text = if unknown.len() == 1 {
            format!("Allows {} that is not one of your servers", unknown[0])
        } else {
            format!(
                "Allows {} addresses that are not one of your servers",
                unknown.len()
            )
        };
        flags.push(AuditFlag {
            code: AuditCode::UnknownAddress,
            level: AuditLevel::Info,
            text,
        });
    }

    flags
}

pub fn worst_level(flags: &[AuditFlag]) -> Option<AuditLevel> {
    if flags.iter().any(|f| f.level == AuditLevel::Red) {
        Some(AuditLevel::Red)
    } else if flags.iter().any(|f| f.level == AuditLevel::Amber) {
        Some(AuditLevel::Amber)
    } else if !flags.is_empty() {
        Some(AuditLevel::Info)
    } else {
        None
    }
}
