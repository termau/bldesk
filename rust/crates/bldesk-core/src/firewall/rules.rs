//! What a firewall rule written to BinaryLane must contain, and how a rule is placed in a list.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::firewall::diff::describe_firewall_rule;
use crate::firewall::mpanel::{
    MPANEL_KEYS, NetmaskKind, parse_ipv4_octets, read_netmask, split_mpanel_list,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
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

    pub fn parse_exact(s: &str) -> Option<Self> {
        match s {
            "accept" => Some(RuleAction::Accept),
            "drop" => Some(RuleAction::Drop),
            _ => None,
        }
    }

    pub fn parse_insensitive(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() {
            "accept" => Some(RuleAction::Accept),
            "drop" => Some(RuleAction::Drop),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RuleProtocol {
    All,
    Icmp,
    Tcp,
    Udp,
}

impl RuleProtocol {
    pub fn as_str(self) -> &'static str {
        match self {
            RuleProtocol::All => "all",
            RuleProtocol::Icmp => "icmp",
            RuleProtocol::Tcp => "tcp",
            RuleProtocol::Udp => "udp",
        }
    }

    pub fn parse_exact(s: &str) -> Option<Self> {
        match s {
            "all" => Some(RuleProtocol::All),
            "icmp" => Some(RuleProtocol::Icmp),
            "tcp" => Some(RuleProtocol::Tcp),
            "udp" => Some(RuleProtocol::Udp),
            _ => None,
        }
    }

    pub fn parse_insensitive(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() {
            "all" => Some(RuleProtocol::All),
            "icmp" => Some(RuleProtocol::Icmp),
            "tcp" => Some(RuleProtocol::Tcp),
            "udp" => Some(RuleProtocol::Udp),
            _ => None,
        }
    }
}

/// A firewall rule as BinaryLane's reference defines it (`AdvancedFirewallRule` / `AdvancedFirewallRuleRequest`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FirewallRule {
    pub action: RuleAction,
    pub protocol: RuleProtocol,
    pub source_addresses: Vec<String>,
    pub destination_addresses: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub destination_ports: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

/// A rule as it is built before it is written: destination may still be missing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleDraft {
    pub action: RuleAction,
    pub protocol: RuleProtocol,
    pub source_addresses: Vec<String>,
    pub destination_addresses: Option<Vec<String>>,
    pub destination_ports: Option<Vec<String>>,
    pub description: Option<String>,
}

/// A firewall rule as a template stores it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TemplateRule {
    pub action: RuleAction,
    pub protocol: RuleProtocol,
    pub source_addresses: Vec<String>,
    pub destination_addresses: Vec<String>,
    pub destination_ports: Option<Vec<String>>,
    pub description: Option<String>,
}

pub trait FirewallRuleLike {
    fn action(&self) -> Option<&str>;
    fn protocol(&self) -> Option<&str>;
    fn source_addresses(&self) -> Option<&[String]>;
    fn destination_addresses(&self) -> Option<&[String]>;
    fn destination_ports(&self) -> Option<&[String]>;
    fn description(&self) -> Option<&str>;
}

impl FirewallRuleLike for FirewallRule {
    fn action(&self) -> Option<&str> {
        Some(self.action.as_str())
    }
    fn protocol(&self) -> Option<&str> {
        Some(self.protocol.as_str())
    }
    fn source_addresses(&self) -> Option<&[String]> {
        Some(&self.source_addresses)
    }
    fn destination_addresses(&self) -> Option<&[String]> {
        Some(&self.destination_addresses)
    }
    fn destination_ports(&self) -> Option<&[String]> {
        self.destination_ports.as_deref()
    }
    fn description(&self) -> Option<&str> {
        self.description.as_deref()
    }
}

/// Loose rule representation for diffing/matching partial JSON-like rules.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LooseFirewallRule {
    pub action: Option<String>,
    pub protocol: Option<String>,
    pub source_addresses: Option<Vec<String>>,
    pub destination_addresses: Option<Vec<String>>,
    pub destination_ports: Option<Vec<String>>,
    pub description: Option<String>,
}

impl FirewallRuleLike for LooseFirewallRule {
    fn action(&self) -> Option<&str> {
        self.action.as_deref()
    }
    fn protocol(&self) -> Option<&str> {
        self.protocol.as_deref()
    }
    fn source_addresses(&self) -> Option<&[String]> {
        self.source_addresses.as_deref()
    }
    fn destination_addresses(&self) -> Option<&[String]> {
        self.destination_addresses.as_deref()
    }
    fn destination_ports(&self) -> Option<&[String]> {
        self.destination_ports.as_deref()
    }
    fn description(&self) -> Option<&str> {
        self.description.as_deref()
    }
}

/// "1 rule", "3 rules".
pub fn rule_count(n: usize) -> String {
    format!("{n} rule{}", if n == 1 { "" } else { "s" })
}

/// The most rules BinaryLane gives one server.
pub const MAX_RULES: usize = 100;
pub const RULE_LIMIT_NOTE: &str = "Firewall rules are limited to 100 per server.";

/// The most rules a write may leave on a server that has `saved` rules now.
pub fn rules_allowed(saved: usize) -> usize {
    MAX_RULES.max(saved)
}

/// What to say when `saved` rules leave no room for another.
pub fn rule_limit_note(saved: usize) -> String {
    if saved > MAX_RULES {
        format!(
            "{RULE_LIMIT_NOTE} This server has {saved}, so its rules can be kept, edited or removed but not added to."
        )
    } else {
        RULE_LIMIT_NOTE.to_string()
    }
}

/// The destination sent for a rule that names none.
pub const ANY_ADDRESS: &str = "0.0.0.0/0";

/// The reference caps a rule's description at this many characters.
pub const MAX_DESCRIPTION: usize = 250;

/// The one address with a netmask that BLDesk keeps, and only as a destination address in a rule
/// the server already has, unchanged.
pub const PASSED_THROUGH_DESTINATION: &str = "0.0.0.255/0.0.0.255";

/// The rule as it is written: with the destination the reference requires.
pub fn to_rule_request(rule: &RuleDraft) -> FirewallRule {
    let destination_addresses = match &rule.destination_addresses {
        Some(dest) if !dest.is_empty() => dest.clone(),
        _ => vec![ANY_ADDRESS.to_string()],
    };
    FirewallRule {
        action: rule.action,
        protocol: rule.protocol,
        source_addresses: rule.source_addresses.clone(),
        destination_addresses,
        destination_ports: rule.destination_ports.clone(),
        description: rule.description.clone(),
    }
}

/// An IPv4 address or a range in IPv4 CIDR notation.
pub fn is_ipv4_or_range(value: &str) -> bool {
    let trimmed = value.trim();
    match trimmed.split_once('/') {
        Some((addr, bits)) => {
            if bits.is_empty() || bits.len() > 2 || !bits.bytes().all(|b| b.is_ascii_digit()) {
                return false;
            }
            if parse_ipv4_octets(addr).is_none() {
                return false;
            }
            bits.parse::<u8>().is_ok_and(|n| n <= 32)
        }
        None => parse_ipv4_octets(trimmed).is_some(),
    }
}

/// Whether `value` may be a destination address of an imported rule.
pub fn is_destination_address(value: &str) -> bool {
    value == PASSED_THROUGH_DESTINATION || is_ipv4_or_range(value)
}

fn passed_through_new_refusal(at: &str, key: &str) -> String {
    format!(
        "{at}: \"{key}\" has {PASSED_THROUGH_DESTINATION}, which BLDesk keeps only in a rule this server already has, as it is, and does not add to a new or changed rule. Nothing was imported: remove that address from \"{key}\" and import again."
    )
}

fn passed_through_source_refusal(at: &str, key: &str) -> String {
    format!(
        "{at}: \"{key}\" has {PASSED_THROUGH_DESTINATION}, which BLDesk accepts only as a destination address. Nothing was imported: remove that address from \"{key}\" and import again."
    )
}

const MPANEL_ONLY: &[&str] = &["sourceaddr", "destaddr", "destport"];
const BLDESK_ONLY: &[&str] = &[
    "source_addresses",
    "destination_addresses",
    "destination_ports",
];

fn mixed_formats(parsed: &[Value]) -> Option<String> {
    let mut first: Option<(usize, &str, bool)> = None;
    for (i, r) in parsed.iter().enumerate() {
        let Some(obj) = r.as_object() else {
            continue;
        };
        let mpanel_key = MPANEL_ONLY.iter().copied().find(|k| obj.contains_key(*k));
        let bldesk_key = BLDESK_ONLY.iter().copied().find(|k| obj.contains_key(*k));
        if let (Some(mk), Some(bk)) = (mpanel_key, bldesk_key) {
            return Some(format!(
                "Rule {} has both \"{mk}\", which is mPanel's format, and \"{bk}\", which is BLDesk's and the API's. Use one format for every rule in the file.",
                i + 1
            ));
        }
        let here = match (mpanel_key, bldesk_key) {
            (Some(mk), None) => Some((i + 1, mk, true)),
            (None, Some(bk)) => Some((i + 1, bk, false)),
            _ => None,
        };
        if let Some((at, key, is_mpanel)) = here {
            match first {
                None => first = Some((at, key, is_mpanel)),
                Some((first_at, first_key, first_is_mpanel)) if first_is_mpanel != is_mpanel => {
                    let (a, b) = if first_is_mpanel {
                        ("mPanel's", "BLDesk's and the API's")
                    } else {
                        ("BLDesk's and the API's", "mPanel's")
                    };
                    return Some(format!(
                        "Rule {at} has \"{key}\", which is {b} format, but Rule {first_at} has \"{first_key}\", which is {a}. Use one format for every rule in the file."
                    ));
                }
                _ => {}
            }
        }
    }
    None
}

fn netmask_refusal(at: &str, key: &str, address: &str) -> String {
    format!(
        "{at}: \"{key}\" has {address}, an address with a netmask that is not a whole CIDR range, so it cannot be written as one (a mask such as 255.255.255.0 can: 192.0.2.0/255.255.255.0 is 192.0.2.0/24). \
The API reference documents only an IPv4 address or a CIDR range, so BLDesk does not import this form (the one exception is {PASSED_THROUGH_DESTINATION}, as a destination address in a rule this server already has). \
Nothing was imported: remove that address from the rule, or replace it with addresses or CIDR ranges, and import again."
    )
}

fn as_string_vec(v: &Value) -> Option<Vec<String>> {
    let arr = v.as_array()?;
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        out.push(item.as_str()?.to_string());
    }
    Some(out)
}

fn read_mpanel_rule(r: &Map<String, Value>, at: &str) -> Result<FirewallRule, String> {
    if let Some(extra) = r.keys().find(|k| !MPANEL_KEYS.contains(&k.as_str())) {
        let allowed = MPANEL_KEYS
            .iter()
            .map(|k| format!("\"{k}\""))
            .collect::<Vec<_>>()
            .join(", ");
        return Err(format!(
            "{at} has \"{extra}\", which BLDesk does not know. Nothing was imported, rather than drop a field that could change what the rule does. mPanel's format has {allowed}."
        ));
    }
    let action = r
        .get("action")
        .and_then(Value::as_str)
        .and_then(RuleAction::parse_insensitive)
        .ok_or_else(|| format!("{at}: \"action\" must be \"ACCEPT\" or \"DROP\"."))?;
    let protocol = r
        .get("protocol")
        .and_then(Value::as_str)
        .and_then(RuleProtocol::parse_insensitive)
        .ok_or_else(|| {
            format!("{at}: \"protocol\" must be \"ALL\", \"ICMP\", \"TCP\" or \"UDP\".")
        })?;

    let items = |key: &str| -> Result<Vec<String>, String> {
        match r.get(key) {
            None | Some(Value::Null) => Ok(Vec::new()),
            Some(Value::String(text)) => {
                let list = split_mpanel_list(text);
                if list.iter().any(|item| item.is_empty()) {
                    return Err(format!(
                        "{at}: \"{key}\" has an empty item between its commas."
                    ));
                }
                Ok(list)
            }
            Some(_) => Err(format!(
                "{at}: \"{key}\" must be text, with the items separated by commas."
            )),
        }
    };

    let addresses = |key: &str, is_dest: bool| -> Result<Vec<String>, String> {
        let read = items(key)?;
        let mut out = Vec::with_capacity(read.len());
        for item in read {
            if item == PASSED_THROUGH_DESTINATION && !is_dest {
                return Err(passed_through_source_refusal(at, key));
            }
            let mask = read_netmask(&item);
            let is_dest_ok = is_dest && is_destination_address(&item);
            if mask == NetmaskKind::Gap && !is_dest_ok {
                return Err(netmask_refusal(at, key, &item));
            }
            let address = match mask {
                NetmaskKind::Cidr(cidr) => cidr,
                _ => item.clone(),
            };
            let valid = if is_dest {
                is_destination_address(&address)
            } else {
                is_ipv4_or_range(&address)
            };
            if !valid {
                return Err(format!(
                    "{at}: \"{key}\" has \"{item}\", which is not an IPv4 address or range, such as 192.0.2.1 or 192.0.2.0/24."
                ));
            }
            out.push(address);
        }
        Ok(out)
    };

    let sources = addresses("sourceaddr", false)?;
    if sources.is_empty() {
        return Err(format!(
            "{at}: \"sourceaddr\" must list at least one address, or 0.0.0.0/0 for any."
        ));
    }
    let destinations = addresses("destaddr", true)?;
    let ports = items("destport")?;
    let description = match r.get("description") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => {
            if s.chars().count() > MAX_DESCRIPTION {
                return Err(format!(
                    "{at}: \"description\" is {} characters; the most BinaryLane accepts is {MAX_DESCRIPTION}.",
                    s.chars().count()
                ));
            }
            if s.is_empty() { None } else { Some(s.clone()) }
        }
        Some(_) => return Err(format!("{at}: \"description\" must be text.")),
    };

    Ok(to_rule_request(&RuleDraft {
        action,
        protocol,
        source_addresses: sources,
        destination_addresses: Some(destinations),
        destination_ports: if ports.is_empty() { None } else { Some(ports) },
        description,
    }))
}

/// Check a pasted or uploaded rule list against the API reference and return the rules as they
/// will be written. Accepts either BLDesk's (the API's) format or mPanel's, never mixed.
pub fn read_imported_rules<K: FirewallRuleLike>(
    parsed: &Value,
    saved: usize,
    kept: &[K],
) -> Result<Vec<FirewallRule>, String> {
    let Some(arr) = parsed.as_array() else {
        return Err(
            "Firewall rules configuration must be a JSON array of rule objects.".to_string(),
        );
    };
    if arr.len() > rules_allowed(saved) {
        return Err(format!(
            "The file has {}. {}",
            rule_count(arr.len()),
            rule_limit_note(saved)
        ));
    }
    if let Some(err) = mixed_formats(arr) {
        return Err(err);
    }
    let mpanel = arr.iter().any(|r| {
        r.as_object()
            .is_some_and(|obj| MPANEL_ONLY.iter().any(|k| obj.contains_key(*k)))
    });

    let mut rules = Vec::with_capacity(arr.len());
    for (i, val) in arr.iter().enumerate() {
        let at = format!("Rule {}", i + 1);
        let Some(r) = val.as_object() else {
            return Err(format!("{at} is not a rule object."));
        };
        if mpanel {
            rules.push(read_mpanel_rule(r, &at)?);
            continue;
        }
        let action = r
            .get("action")
            .and_then(Value::as_str)
            .and_then(RuleAction::parse_exact)
            .ok_or_else(|| format!("{at}: \"action\" must be \"accept\" or \"drop\"."))?;
        let protocol = r
            .get("protocol")
            .and_then(Value::as_str)
            .and_then(RuleProtocol::parse_exact)
            .ok_or_else(|| {
                format!("{at}: \"protocol\" must be \"all\", \"icmp\", \"tcp\" or \"udp\".")
            })?;
        let source_addresses = r
            .get("source_addresses")
            .and_then(as_string_vec)
            .filter(|v| !v.is_empty())
            .ok_or_else(|| format!("{at}: \"source_addresses\" must list at least one address."))?;
        if source_addresses
            .iter()
            .any(|a| a == PASSED_THROUGH_DESTINATION)
        {
            return Err(passed_through_source_refusal(&at, "source_addresses"));
        }
        if !source_addresses.iter().all(|a| is_ipv4_or_range(a)) {
            return Err(format!(
                "{at}: \"source_addresses\" must be IPv4 addresses or ranges, such as 192.0.2.1 or 192.0.2.0/24."
            ));
        }
        let destination_addresses = match r.get("destination_addresses") {
            None | Some(Value::Null) => None,
            Some(v) => {
                let list = as_string_vec(v).ok_or_else(|| {
                    format!("{at}: \"destination_addresses\" must be a list of addresses.")
                })?;
                if !list.iter().all(|a| is_destination_address(a)) {
                    return Err(format!(
                        "{at}: \"destination_addresses\" must be IPv4 addresses or ranges, such as 192.0.2.1 or 192.0.2.0/24."
                    ));
                }
                Some(list)
            }
        };
        let destination_ports = match r.get("destination_ports") {
            None | Some(Value::Null) => None,
            Some(v) => {
                let list = as_string_vec(v).ok_or_else(|| {
                    format!("{at}: \"destination_ports\" must be a list of ports, as text.")
                })?;
                if list.iter().any(|p| p.trim().is_empty()) {
                    return Err(format!(
                        "{at}: \"destination_ports\" must be a list of ports, as text."
                    ));
                }
                Some(list)
            }
        };
        let description = match r.get("description") {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) => {
                if s.chars().count() > MAX_DESCRIPTION {
                    return Err(format!(
                        "{at}: \"description\" is {} characters; the most BinaryLane accepts is {MAX_DESCRIPTION}.",
                        s.chars().count()
                    ));
                }
                Some(s.clone())
            }
            Some(_) => return Err(format!("{at}: \"description\" must be text.")),
        };
        rules.push(to_rule_request(&RuleDraft {
            action,
            protocol,
            source_addresses,
            destination_addresses,
            destination_ports,
            description,
        }));
    }

    // Each rule the server has covers one rule of the file, so a copy of it is a new rule.
    let mut unused: HashMap<String, usize> = HashMap::new();
    for k in kept {
        *unused.entry(describe_firewall_rule(k)).or_insert(0) += 1;
    }
    for (i, rule) in rules.iter().enumerate() {
        if !rule
            .destination_addresses
            .iter()
            .any(|a| a == PASSED_THROUGH_DESTINATION)
        {
            continue;
        }
        let key = describe_firewall_rule(rule);
        let left = unused.get(&key).copied().unwrap_or(0);
        if left == 0 {
            return Err(passed_through_new_refusal(
                &format!("Rule {}", i + 1),
                if mpanel {
                    "destaddr"
                } else {
                    "destination_addresses"
                },
            ));
        }
        unused.insert(key, left - 1);
    }

    Ok(rules)
}

fn covers_addresses(
    wider: Option<&[String]>,
    narrower: Option<&[String]>,
    blank_is_any: bool,
) -> bool {
    let Some(w) = wider.filter(|l| !l.is_empty()) else {
        return blank_is_any;
    };
    if w.iter().any(|a| a == ANY_ADDRESS) {
        return true;
    }
    let Some(n) = narrower.filter(|l| !l.is_empty()) else {
        return false;
    };
    n.iter().all(|a| w.contains(a))
}

/// Whether the drop rule `drop` would swallow `rule` if it came first.
pub fn swallows(drop: &dyn FirewallRuleLike, rule: &dyn FirewallRuleLike) -> bool {
    if drop.action() != Some("drop") {
        return false;
    }
    if drop.protocol() != Some("all") && drop.protocol() != rule.protocol() {
        return false;
    }
    let drop_ports = drop.destination_ports().unwrap_or(&[]);
    let rule_ports = rule.destination_ports().unwrap_or(&[]);
    if !drop_ports.is_empty()
        && (rule_ports.is_empty() || !rule_ports.iter().all(|p| drop_ports.contains(p)))
    {
        return false;
    }
    covers_addresses(drop.source_addresses(), rule.source_addresses(), false)
        && covers_addresses(
            drop.destination_addresses(),
            rule.destination_addresses(),
            true,
        )
}

/// The list with `rule` placed immediately ahead of the first drop that would swallow it,
/// or last when nothing would.
pub fn insert_rule<T: FirewallRuleLike + Clone>(list: &[T], rule: T) -> Vec<T> {
    let at = list.iter().position(|existing| swallows(existing, &rule));
    let mut out = Vec::with_capacity(list.len() + 1);
    match at {
        None => {
            out.extend_from_slice(list);
            out.push(rule);
        }
        Some(idx) => {
            out.extend_from_slice(&list[..idx]);
            out.push(rule);
            out.extend_from_slice(&list[idx..]);
        }
    }
    out
}

/// Read the firewall rules of a saved template. Lenient for `{{variables}}` in addresses/ports.
pub fn read_template_rules(raw: &Value) -> Result<Vec<TemplateRule>, String> {
    let Some(arr) = raw.as_array() else {
        return Err("Firewall rules must be a list.".to_string());
    };
    let mut rules = Vec::with_capacity(arr.len());
    for (i, val) in arr.iter().enumerate() {
        let at = format!("Firewall rule {}", i + 1);
        let Some(r) = val.as_object() else {
            return Err(format!("{at} is not a rule."));
        };
        let action = r
            .get("action")
            .and_then(Value::as_str)
            .and_then(RuleAction::parse_exact)
            .ok_or_else(|| format!("{at}: action must be accept or drop."))?;
        let protocol = r
            .get("protocol")
            .and_then(Value::as_str)
            .and_then(RuleProtocol::parse_exact)
            .ok_or_else(|| format!("{at}: protocol must be all, icmp, tcp or udp."))?;
        let source_addresses = r
            .get("source_addresses")
            .and_then(as_string_vec)
            .ok_or_else(|| format!("{at}: source_addresses must be a list of addresses."))?;
        let destination_addresses = match r.get("destination_addresses") {
            None | Some(Value::Null) => Vec::new(),
            Some(v) => as_string_vec(v).ok_or_else(|| {
                format!("{at}: destination_addresses must be a list of addresses.")
            })?,
        };
        let destination_ports = match r.get("destination_ports") {
            None | Some(Value::Null) => None,
            Some(v) => Some(as_string_vec(v).ok_or_else(|| {
                format!("{at}: destination_ports must be a list of ports, as text.")
            })?),
        };
        let description = match r.get("description") {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) => Some(s.clone()),
            Some(_) => return Err(format!("{at}: description must be text.")),
        };
        rules.push(TemplateRule {
            action,
            protocol,
            source_addresses,
            destination_addresses,
            destination_ports,
            description,
        });
    }
    Ok(rules)
}

/// BinaryLane's external firewall covers IPv4 only; anything with a colon is IPv6.
pub fn is_ipv6(address: &str) -> bool {
    address.contains(':')
}

/// A template rule with IPv6 addresses left out. Returns `None` if removing IPv6 left no sources
/// when the rule originally had sources.
pub fn without_ipv6(rule: &TemplateRule) -> Option<TemplateRule> {
    let source_addresses: Vec<String> = rule
        .source_addresses
        .iter()
        .filter(|a| !is_ipv6(a))
        .cloned()
        .collect();
    if source_addresses.is_empty() && !rule.source_addresses.is_empty() {
        return None;
    }
    let destination_addresses: Vec<String> = rule
        .destination_addresses
        .iter()
        .filter(|a| !is_ipv6(a))
        .cloned()
        .collect();
    Some(TemplateRule {
        action: rule.action,
        protocol: rule.protocol,
        source_addresses,
        destination_addresses,
        destination_ports: rule.destination_ports.clone(),
        description: rule.description.clone(),
    })
}
