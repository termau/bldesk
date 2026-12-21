//! What the magnifier beside a rule's source, destination and ports offers: ready-made values.

use std::collections::BTreeSet;

use crate::firewall::draft::{join_list, split_list};
use crate::firewall::matrix::NetworkV4;
use crate::firewall::rules::{is_ipv4_or_range, RuleAction, RuleProtocol, ANY_ADDRESS};

/// What is read of a server: its name, to label it, and its networks, for its addresses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PickServer {
    pub id: i64,
    pub name: String,
    pub v4: Option<Vec<NetworkV4>>,
}

/// One entry of a magnifier's menu: what it says, and the values it adds to the field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PickChoice {
    pub id: String,
    pub label: String,
    pub values: Vec<String>,
}

fn unique(values: Vec<String>) -> Vec<String> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for v in values {
        if seen.insert(v.clone()) {
            out.push(v);
        }
    }
    out
}

/// The Add form's presets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PresetName {
    Ssh,
    HttpHttps,
    OpenVpn,
    WireGuard,
    DropAll,
}

/// What a preset fills the Add form with: the cells as text, one value to a line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PresetRule {
    pub action: RuleAction,
    pub protocol: RuleProtocol,
    pub ports: String,
    pub source: String,
    pub destination: String,
    pub description: String,
}

/// The rule a preset fills the form with for `server`.
pub fn preset_rule(preset: PresetName, server: Option<&PickServer>) -> PresetRule {
    let own = own_addresses_of(server);
    let destination = if own.is_empty() {
        ANY_ADDRESS.to_string()
    } else {
        join_list(Some(&own))
    };
    let accept = |protocol: RuleProtocol, ports: &str, description: &str| PresetRule {
        action: RuleAction::Accept,
        protocol,
        ports: ports.to_string(),
        source: ANY_ADDRESS.to_string(),
        destination: destination.clone(),
        description: description.to_string(),
    };
    match preset {
        PresetName::Ssh => accept(RuleProtocol::Tcp, "22", "Allow SSH"),
        PresetName::HttpHttps => accept(RuleProtocol::Tcp, "80\n443", "Allow Web HTTP/HTTPS"),
        PresetName::OpenVpn => accept(RuleProtocol::Udp, "1194", "Allow OpenVPN"),
        PresetName::WireGuard => accept(RuleProtocol::Udp, "51820", "Allow WireGuard VPN"),
        PresetName::DropAll => PresetRule {
            action: RuleAction::Drop,
            protocol: RuleProtocol::All,
            ports: String::new(),
            source: ANY_ADDRESS.to_string(),
            destination: ANY_ADDRESS.to_string(),
            description: "Default Drop Inbound".to_string(),
        },
    }
}

/// A choice from a magnifier's menu put into the cell `current`, one value to a line.
pub fn with_choice(current: &str, values: &[&str]) -> String {
    let mut held = split_list(current);
    for v in values {
        if !held.iter().any(|h| h == v) {
            held.push((*v).to_string());
        }
    }
    join_list(Some(&held))
}

/// The public IPv4 addresses on a server's networks (excludes failover IPs).
pub fn public_addresses_of_pick(server: &PickServer) -> Option<Vec<String>> {
    let v4 = server.v4.as_ref()?;
    Some(unique(
        v4.iter()
            .filter(|n| n.network_type == "public" && is_ipv4_or_range(&n.ip_address))
            .map(|n| n.ip_address.clone())
            .collect(),
    ))
}

/// The private IPv4 addresses a server has.
pub fn private_addresses_of(server: &PickServer) -> Option<Vec<String>> {
    let v4 = server.v4.as_ref()?;
    Some(unique(
        v4.iter()
            .filter(|n| n.network_type == "private" && is_ipv4_or_range(&n.ip_address))
            .map(|n| n.ip_address.clone())
            .collect(),
    ))
}

/// Every IPv4 address a server has, public ones first.
pub fn own_addresses_of(server: Option<&PickServer>) -> Vec<String> {
    let Some(s) = server else {
        return Vec::new();
    };
    let mut all = public_addresses_of_pick(s).unwrap_or_default();
    all.extend(private_addresses_of(s).unwrap_or_default());
    unique(all)
}

/// The choices for a source or destination on `server`'s firewall, in the order mPanel lists them.
pub fn address_choices_for(server: Option<&PickServer>, servers: &[PickServer]) -> Vec<PickChoice> {
    let mut choices = Vec::new();
    let mut add = |id: String, label: String, values: Vec<String>| {
        if !values.is_empty() {
            choices.push(PickChoice { id, label, values });
        }
    };

    let mut others: Vec<&PickServer> = servers
        .iter()
        .filter(|s| server.is_none_or(|me| s.id != me.id))
        .collect();
    // Plain code-unit / character order by name (capitals before lowercase), tie-break by id.
    others.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.id.cmp(&b.id)));

    let each_public: Vec<Vec<String>> = others
        .iter()
        .map(|s| public_addresses_of_pick(s).unwrap_or_default())
        .collect();
    let each_private: Vec<Vec<String>> = others
        .iter()
        .map(|s| private_addresses_of(s).unwrap_or_default())
        .collect();

    add(
        "any".to_string(),
        "Any address".to_string(),
        vec![ANY_ADDRESS.to_string()],
    );
    let others_all: Vec<String> = others
        .iter()
        .enumerate()
        .flat_map(|(i, _)| {
            each_public[i]
                .iter()
                .chain(each_private[i].iter())
                .cloned()
        })
        .collect();
    add(
        "others-all".to_string(),
        "My Other Addresses".to_string(),
        unique(others_all),
    );
    add(
        "others-public".to_string(),
        "My Other Public Addresses".to_string(),
        unique(each_public.iter().flatten().cloned().collect()),
    );
    add(
        "others-private".to_string(),
        "My Other Private Addresses".to_string(),
        unique(each_private.iter().flatten().cloned().collect()),
    );

    for (i, s) in others.iter().enumerate() {
        let combined = unique(
            each_public[i]
                .iter()
                .chain(each_private[i].iter())
                .cloned()
                .collect(),
        );
        for address in combined {
            add(
                format!("server-{}-{address}", s.id),
                format!("Server: {} ({address})", s.name),
                vec![address],
            );
        }
    }

    let own_pub = server
        .and_then(public_addresses_of_pick)
        .unwrap_or_default();
    let own_priv = server.and_then(private_addresses_of).unwrap_or_default();
    let own_all = own_addresses_of(server);

    add(
        "this-public".to_string(),
        "Server Public Addresses".to_string(),
        own_pub,
    );
    add(
        "this-private".to_string(),
        "Server Private Addresses".to_string(),
        own_priv,
    );
    add(
        "this-all".to_string(),
        "Server All Addresses".to_string(),
        own_all.clone(),
    );
    for a in own_all {
        add(
            format!("this-{a}"),
            format!("Server Address: {a}"),
            vec![a],
        );
    }

    choices
}

/// The choices for a rule's destination ports.
pub fn port_choices() -> Vec<PickChoice> {
    let mk = |id: &str, label: &str, values: &[&str]| PickChoice {
        id: id.to_string(),
        label: label.to_string(),
        values: values.iter().map(|s| (*s).to_string()).collect(),
    };
    vec![
        mk("http-https", "80,443 (HTTP+HTTPS)", &["80", "443"]),
        mk("http", "80 (HTTP)", &["80"]),
        mk("https", "443 (HTTPS)", &["443"]),
        mk("ssh", "22 (SSH)", &["22"]),
        mk("smtp", "25 (SMTP)", &["25"]),
        mk("rdp", "3389 (Remote Desktop)", &["3389"]),
        mk("system", "System ports", &["0:1023"]),
        mk("user", "User ports", &["1024:49151"]),
        mk("dynamic", "Dynamic ports", &["49152:65535"]),
    ]
}
