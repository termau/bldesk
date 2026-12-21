//! The text mPanel's Firewall "Import/Export" dialog shows, and BLDesk's reading and writing of it.
//!
//! mPanel writes one JSON array whose rules look like:
//! `{ "sourceaddr": "0.0.0.0/0", "destaddr": "224.0.0.0/4", "destport": "22,80", "action": "DROP", "description": "...", "protocol": "ALL" }`

use serde::{Deserialize, Serialize};

use crate::firewall::rules::FirewallRuleLike;

/// The keys of a rule in mPanel's text, in the order mPanel writes them.
pub const MPANEL_KEYS: &[&str] = &[
    "sourceaddr",
    "destaddr",
    "destport",
    "action",
    "description",
    "protocol",
];

/// One rule in mPanel's text. Field order matches mPanel's exact JSON output.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MpanelRule {
    pub sourceaddr: String,
    pub destaddr: String,
    pub destport: String,
    pub action: String,
    pub description: String,
    pub protocol: String,
}

/// The rules as mPanel's dialog writes them: every field text, addresses and ports joined with
/// commas (no spaces), the two enums in upper case.
pub fn to_mpanel_rules<R: FirewallRuleLike>(rules: &[R]) -> Vec<MpanelRule> {
    rules
        .iter()
        .map(|r| MpanelRule {
            sourceaddr: r.source_addresses().unwrap_or(&[]).join(","),
            destaddr: r.destination_addresses().unwrap_or(&[]).join(","),
            destport: r.destination_ports().unwrap_or(&[]).join(","),
            action: r.action().unwrap_or("").to_uppercase(),
            description: r.description().unwrap_or("").to_string(),
            protocol: r.protocol().unwrap_or("").to_uppercase(),
        })
        .collect()
}

/// The text Export saves: `to_mpanel_rules` pretty-printed with two spaces, with no trailing newline.
pub fn mpanel_text<R: FirewallRuleLike>(rules: &[R]) -> String {
    serde_json::to_string_pretty(&to_mpanel_rules(rules)).unwrap_or_else(|_| "[]".to_string())
}

/// The items of a comma-separated string, each trimmed. A string with nothing in it has none.
pub fn split_mpanel_list(text: &str) -> Vec<String> {
    if text.trim().is_empty() {
        Vec::new()
    } else {
        text.split(',')
            .map(|item| item.trim().to_string())
            .collect()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NetmaskKind {
    None,
    Cidr(String),
    Gap,
}

/// Parse an IPv4 dotted quad strictly: 4 decimal parts of 1..=3 ASCII digits each, each <= 255.
pub(crate) fn parse_ipv4_octets(s: &str) -> Option<[u8; 4]> {
    let parts: Vec<&str> = s.split('.').collect();
    if parts.len() != 4 {
        return None;
    }
    let mut octets = [0u8; 4];
    for (i, part) in parts.iter().enumerate() {
        if part.is_empty() || part.len() > 3 || !part.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let val: u16 = part.parse().ok()?;
        if val > 255 {
            return None;
        }
        octets[i] = val as u8;
    }
    Some(octets)
}

/// An address written with a netmask, `a.b.c.d/e.f.g.h`.
/// - `Cidr` when the mask is a run of ones and then zeros (same range in CIDR notation).
/// - `Gap` when it is not.
/// - `None` for anything that is not an address and a dotted mask.
pub fn read_netmask(value: &str) -> NetmaskKind {
    let trimmed = value.trim();
    let Some((addr, mask)) = trimmed.split_once('/') else {
        return NetmaskKind::None;
    };
    if mask.contains('/') {
        return NetmaskKind::None;
    }
    if parse_ipv4_octets(addr).is_none() {
        return NetmaskKind::None;
    }
    let Some(mask_octets) = parse_ipv4_octets(mask) else {
        return NetmaskKind::None;
    };
    let mask_u32 = u32::from_be_bytes(mask_octets);
    let ones = mask_u32.leading_ones();
    let zeros = mask_u32.trailing_zeros();
    if ones + zeros != 32 {
        return NetmaskKind::Gap;
    }
    NetmaskKind::Cidr(format!("{addr}/{ones}"))
}
