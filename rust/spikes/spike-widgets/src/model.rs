//! Shared fictional fixtures for `spike-widgets`.
//!
//! Uses only RFC 5737 TEST-NET addresses (`192.0.2.x`, `198.51.100.x`, `203.0.113.x`)
//! and RFC 1918 private addresses (`10.240.x.x`). Contains zero real prices, tokens,
//! API endpoints, or internal references.

use std::collections::BTreeSet;

use crate::firewall_logic::{FwRule, Protocol, RuleAction};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Power {
    On,
    Off,
}

#[derive(Clone, Debug)]
pub struct FixtureVpc {
    pub id: u32,
    pub name: &'static str,
    pub cidr: &'static str,
}

#[derive(Clone, Debug)]
pub struct FixtureLb {
    pub id: u32,
    pub name: &'static str,
    pub ip: &'static str,
    pub status: &'static str,
    pub protocols: &'static [&'static str],
    pub server_ids: &'static [u32],
    pub region: &'static str,
    pub vpc_id: Option<u32>,
}

#[derive(Clone, Debug)]
pub struct FixtureServer {
    pub id: u32,
    pub name: &'static str,
    pub region: &'static str,
    pub power: Power,
    pub vpc_id: Option<u32>,
    pub public_ip: Option<&'static str>,
    pub private_ip: Option<&'static str>,
    pub vcpus: usize,
    pub disk_gb: u32,
    pub rules: Option<Vec<FwRule>>,
}

impl FixtureServer {
    pub fn public_ips(&self) -> Vec<&'static str> {
        self.public_ip.into_iter().collect()
    }
}

fn rule(
    action: RuleAction,
    protocol: Protocol,
    src: &[&str],
    dst: &[&str],
    ports: &[&str],
    desc: &str,
) -> FwRule {
    FwRule {
        action,
        protocol,
        source_addresses: src.iter().map(|s| (*s).to_owned()).collect(),
        destination_addresses: dst.iter().map(|s| (*s).to_owned()).collect(),
        destination_ports: ports.iter().map(|s| (*s).to_owned()).collect(),
        description: desc.to_owned(),
    }
}

pub fn fixture_vpcs() -> Vec<FixtureVpc> {
    vec![
        FixtureVpc {
            id: 1,
            name: "prod-core",
            cidr: "10.240.0.0/16",
        },
        FixtureVpc {
            id: 2,
            name: "data-tier",
            cidr: "10.241.0.0/16",
        },
        FixtureVpc {
            id: 3,
            name: "sandbox-empty",
            cidr: "10.242.0.0/16",
        },
    ]
}

pub fn fixture_lbs() -> Vec<FixtureLb> {
    vec![
        FixtureLb {
            id: 10,
            name: "edge-https-lb",
            ip: "198.51.100.10",
            status: "active",
            protocols: &["HTTPS", "HTTP"],
            server_ids: &[1, 2, 3],
            region: "Sydney",
            vpc_id: Some(1),
        },
        FixtureLb {
            id: 11,
            name: "api-mesh-lb",
            ip: "198.51.100.20",
            status: "active",
            protocols: &["HTTPS"],
            server_ids: &[4, 5],
            region: "Melbourne",
            vpc_id: Some(1),
        },
    ]
}

pub fn default_editor_rules() -> Vec<FwRule> {
    vec![
        rule(
            RuleAction::Accept,
            Protocol::Tcp,
            &["203.0.113.10/32", "203.0.113.11/32"],
            &["192.0.2.11"],
            &["22"],
            "Allow SSH from office bastion",
        ),
        rule(
            RuleAction::Accept,
            Protocol::Tcp,
            &["0.0.0.0/0"],
            &["192.0.2.11"],
            &["80", "443"],
            "Public HTTP and HTTPS",
        ),
        rule(
            RuleAction::Accept,
            Protocol::Tcp,
            &["10.240.0.0/16"],
            &["10.240.1.11"],
            &["8080"],
            "VPC app health & upstream",
        ),
        rule(
            RuleAction::Accept,
            Protocol::Udp,
            &["0.0.0.0/0"],
            &["192.0.2.11"],
            &["51820"],
            "WireGuard mesh tunnel",
        ),
        rule(
            RuleAction::Accept,
            Protocol::Tcp,
            &["10.240.0.0/16"],
            &["10.240.1.11"],
            &["9100"],
            "Internal metrics scrape",
        ),
        rule(
            RuleAction::Accept,
            Protocol::Icmp,
            &["0.0.0.0/0"],
            &["0.0.0.0/0"],
            &[],
            "Allow ICMP echo ping",
        ),
        rule(
            RuleAction::Drop,
            Protocol::All,
            &["0.0.0.0/0"],
            &["0.0.0.0/0"],
            &[],
            "Catch-all drop inbound",
        ),
    ]
}

pub fn fixture_servers() -> Vec<FixtureServer> {
    let any = &["0.0.0.0/0"];
    let office = &["203.0.113.10/32"];
    let vpc1 = &["10.240.0.0/16"];
    let vpc2 = &["10.241.0.0/16"];

    let web_rules = vec![
        rule(
            RuleAction::Accept,
            Protocol::Tcp,
            office,
            any,
            &["22"],
            "SSH bastion",
        ),
        rule(RuleAction::Accept, Protocol::Tcp, any, any, &["80"], "HTTP"),
        rule(
            RuleAction::Accept,
            Protocol::Tcp,
            any,
            any,
            &["443"],
            "HTTPS",
        ),
        rule(
            RuleAction::Accept,
            Protocol::Tcp,
            vpc1,
            any,
            &["9100"],
            "Node metrics",
        ),
        rule(RuleAction::Accept, Protocol::Icmp, any, any, &[], "Ping"),
        rule(
            RuleAction::Drop,
            Protocol::All,
            any,
            any,
            &[],
            "Default drop",
        ),
    ];

    let web_open_ssh = vec![
        rule(
            RuleAction::Accept,
            Protocol::Tcp,
            any,
            any,
            &["22"],
            "SSH open",
        ),
        rule(RuleAction::Accept, Protocol::Tcp, any, any, &["80"], "HTTP"),
        rule(
            RuleAction::Accept,
            Protocol::Tcp,
            any,
            any,
            &["443"],
            "HTTPS",
        ),
        rule(
            RuleAction::Accept,
            Protocol::Udp,
            any,
            any,
            &["51820"],
            "WireGuard",
        ),
        rule(RuleAction::Accept, Protocol::Icmp, any, any, &[], "Ping"),
        rule(
            RuleAction::Drop,
            Protocol::All,
            any,
            any,
            &[],
            "Default drop",
        ),
    ];

    let api_rules = vec![
        rule(
            RuleAction::Accept,
            Protocol::Tcp,
            office,
            any,
            &["22"],
            "SSH bastion",
        ),
        rule(
            RuleAction::Accept,
            Protocol::Tcp,
            any,
            any,
            &["443"],
            "HTTPS API",
        ),
        rule(
            RuleAction::Accept,
            Protocol::Tcp,
            vpc1,
            any,
            &["8080"],
            "Internal RPC",
        ),
        rule(
            RuleAction::Accept,
            Protocol::Tcp,
            vpc2,
            any,
            &["5432"],
            "DB pool",
        ),
        rule(
            RuleAction::Accept,
            Protocol::Tcp,
            vpc1,
            any,
            &["6379"],
            "Cache client",
        ),
        rule(
            RuleAction::Accept,
            Protocol::Tcp,
            vpc1,
            any,
            &["9100"],
            "Node metrics",
        ),
        rule(
            RuleAction::Drop,
            Protocol::All,
            any,
            any,
            &[],
            "Default drop",
        ),
    ];

    let db_private = vec![
        rule(
            RuleAction::Accept,
            Protocol::Tcp,
            vpc1,
            any,
            &["5432"],
            "Postgres VPC",
        ),
        rule(
            RuleAction::Accept,
            Protocol::Tcp,
            vpc2,
            any,
            &["5432"],
            "Replication",
        ),
        rule(
            RuleAction::Accept,
            Protocol::Tcp,
            vpc1,
            any,
            &["9100"],
            "Metrics",
        ),
        rule(
            RuleAction::Drop,
            Protocol::All,
            any,
            any,
            &[],
            "Default drop",
        ),
    ];

    let db_exposed = vec![
        rule(
            RuleAction::Accept,
            Protocol::Tcp,
            office,
            any,
            &["22"],
            "SSH bastion",
        ),
        rule(
            RuleAction::Accept,
            Protocol::Tcp,
            any,
            any,
            &["5432"],
            "Postgres public",
        ),
        rule(
            RuleAction::Accept,
            Protocol::Tcp,
            any,
            any,
            &["3306"],
            "Legacy MySQL",
        ),
        rule(
            RuleAction::Drop,
            Protocol::All,
            any,
            any,
            &[],
            "Default drop",
        ),
    ];

    let shadowed_rules = vec![
        rule(
            RuleAction::Accept,
            Protocol::Tcp,
            office,
            any,
            &["22"],
            "SSH bastion",
        ),
        rule(RuleAction::Accept, Protocol::Tcp, any, any, &["80"], "HTTP"),
        rule(
            RuleAction::Drop,
            Protocol::All,
            any,
            any,
            &[],
            "Default drop",
        ),
        rule(
            RuleAction::Accept,
            Protocol::Tcp,
            any,
            any,
            &["8443"],
            "Dead rule",
        ),
    ];

    let docker_exposed = vec![
        rule(
            RuleAction::Accept,
            Protocol::Tcp,
            any,
            any,
            &["22"],
            "SSH open",
        ),
        rule(
            RuleAction::Accept,
            Protocol::Tcp,
            any,
            any,
            &["2375"],
            "Docker daemon",
        ),
        rule(
            RuleAction::Accept,
            Protocol::Tcp,
            any,
            any,
            &["6379"],
            "Redis",
        ),
        rule(
            RuleAction::Drop,
            Protocol::All,
            any,
            any,
            &[],
            "Default drop",
        ),
    ];

    vec![
        FixtureServer {
            id: 1,
            name: "web-syd-01",
            region: "Sydney",
            power: Power::On,
            vpc_id: Some(1),
            public_ip: Some("192.0.2.11"),
            private_ip: Some("10.240.1.11"),
            vcpus: 4,
            disk_gb: 80,
            rules: Some(web_rules.clone()),
        },
        FixtureServer {
            id: 2,
            name: "web-syd-02",
            region: "Sydney",
            power: Power::On,
            vpc_id: Some(1),
            public_ip: Some("192.0.2.12"),
            private_ip: Some("10.240.1.12"),
            vcpus: 4,
            disk_gb: 80,
            rules: Some(web_rules.clone()),
        },
        FixtureServer {
            id: 3,
            name: "web-bne-01",
            region: "Brisbane",
            power: Power::On,
            vpc_id: Some(1),
            public_ip: Some("192.0.2.13"),
            private_ip: Some("10.240.2.13"),
            vcpus: 2,
            disk_gb: 60,
            rules: Some(web_open_ssh),
        },
        FixtureServer {
            id: 4,
            name: "api-mel-01",
            region: "Melbourne",
            power: Power::On,
            vpc_id: Some(1),
            public_ip: Some("192.0.2.21"),
            private_ip: Some("10.240.3.21"),
            vcpus: 4,
            disk_gb: 120,
            rules: Some(api_rules.clone()),
        },
        FixtureServer {
            id: 5,
            name: "api-mel-02",
            region: "Melbourne",
            power: Power::On,
            vpc_id: Some(1),
            public_ip: Some("192.0.2.22"),
            private_ip: Some("10.240.3.22"),
            vcpus: 4,
            disk_gb: 120,
            rules: Some(shadowed_rules),
        },
        FixtureServer {
            id: 6,
            name: "db-syd-primary",
            region: "Sydney",
            power: Power::On,
            vpc_id: Some(2),
            public_ip: None,
            private_ip: Some("10.241.1.10"),
            vcpus: 8,
            disk_gb: 320,
            rules: Some(db_private.clone()),
        },
        FixtureServer {
            id: 7,
            name: "db-mel-replica",
            region: "Melbourne",
            power: Power::On,
            vpc_id: Some(2),
            public_ip: None,
            private_ip: Some("10.241.2.10"),
            vcpus: 8,
            disk_gb: 320,
            rules: Some(db_private),
        },
        FixtureServer {
            id: 8,
            name: "cache-bne-01",
            region: "Brisbane",
            power: Power::On,
            vpc_id: Some(2),
            public_ip: None,
            private_ip: Some("10.241.3.15"),
            vcpus: 2,
            disk_gb: 40,
            rules: Some(vec![
                rule(
                    RuleAction::Accept,
                    Protocol::Tcp,
                    vpc1,
                    any,
                    &["6379"],
                    "Redis VPC",
                ),
                rule(
                    RuleAction::Accept,
                    Protocol::Tcp,
                    vpc1,
                    any,
                    &["9100"],
                    "Metrics",
                ),
                rule(
                    RuleAction::Drop,
                    Protocol::All,
                    any,
                    any,
                    &[],
                    "Default drop",
                ),
            ]),
        },
        FixtureServer {
            id: 9,
            name: "worker-syd-01",
            region: "Sydney",
            power: Power::On,
            vpc_id: Some(1),
            public_ip: Some("192.0.2.31"),
            private_ip: Some("10.240.1.31"),
            vcpus: 4,
            disk_gb: 100,
            rules: Some(vec![
                rule(
                    RuleAction::Accept,
                    Protocol::Tcp,
                    office,
                    any,
                    &["22"],
                    "SSH bastion",
                ),
                rule(
                    RuleAction::Accept,
                    Protocol::Udp,
                    any,
                    any,
                    &["51820"],
                    "WireGuard",
                ),
                rule(
                    RuleAction::Accept,
                    Protocol::Tcp,
                    vpc1,
                    any,
                    &["8080"],
                    "Queue push",
                ),
                rule(
                    RuleAction::Drop,
                    Protocol::All,
                    any,
                    any,
                    &[],
                    "Default drop",
                ),
            ]),
        },
        FixtureServer {
            id: 10,
            name: "analytics-old",
            region: "Sydney",
            power: Power::On,
            vpc_id: None,
            public_ip: Some("192.0.2.40"),
            private_ip: None,
            vcpus: 2,
            disk_gb: 160,
            rules: Some(db_exposed),
        },
        FixtureServer {
            id: 11,
            name: "staging-box",
            region: "Brisbane",
            power: Power::Off,
            vpc_id: None,
            public_ip: Some("192.0.2.41"),
            private_ip: None,
            vcpus: 2,
            disk_gb: 50,
            rules: Some(Vec::new()),
        },
        FixtureServer {
            id: 12,
            name: "runner-legacy",
            region: "Melbourne",
            power: Power::On,
            vpc_id: None,
            public_ip: Some("192.0.2.42"),
            private_ip: None,
            vcpus: 4,
            disk_gb: 100,
            rules: Some(docker_exposed),
        },
    ]
}

pub fn account_addresses(servers: &[FixtureServer]) -> BTreeSet<String> {
    let mut set = BTreeSet::new();
    for s in servers {
        if let Some(ip) = s.public_ip {
            set.insert(ip.to_owned());
        }
        if let Some(ip) = s.private_ip {
            set.insert(ip.to_owned());
        }
    }
    set
}

// ---------------------------------------------------------------------------
// Real bundled help pages (compiled straight from worktree docs/help/*.md)
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct HelpDoc {
    pub slug: &'static str,
    pub group: &'static str,
    pub title: String,
    pub summary: String,
    pub keywords: Vec<String>,
    pub body: String,
    pub headings: Vec<(u8, String)>,
}

const RAW_HELP_PAGES: &[(&str, &str, &str)] = &[
    (
        "getting-started",
        "Getting started",
        include_str!("../../../../docs/help/getting-started.md"),
    ),
    (
        "firewall",
        "Fleet",
        include_str!("../../../../docs/help/firewall.md"),
    ),
    ("map", "Fleet", include_str!("../../../../docs/help/map.md")),
    (
        "terminal",
        "Fleet",
        include_str!("../../../../docs/help/terminal.md"),
    ),
    (
        "vpcs",
        "Fleet",
        include_str!("../../../../docs/help/vpcs.md"),
    ),
    (
        "palette",
        "Reference",
        include_str!("../../../../docs/help/palette.md"),
    ),
    (
        "shortcuts",
        "Reference",
        include_str!("../../../../docs/help/shortcuts.md"),
    ),
    (
        "troubleshooting",
        "Reference",
        include_str!("../../../../docs/help/troubleshooting.md"),
    ),
];

/// Synthetic sample page purely to prove GFM table rendering in `rune_kit::Markdown`,
/// since the real `docs/help/*.md` files contain zero Markdown tables (BLDesk's Electron
/// `helpMarkdown.ts` did not parse tables).
const TABLE_DEMO_MD: &str = "\
---
title: Markdown table check
summary: Synthetic spike page exercising GFM tables, code fences, lists, and internal cross-links.
keywords: [table, gfm, markdown, spike, cross-link]
---

# Markdown table rendering check

> **Note:** Real pages in `docs/help/*.md` contain **zero** GFM tables because Electron's `helpMarkdown.ts` only implemented a minimal subset. This synthetic page verifies `rune_kit::Markdown`'s native table, code-block, list, and link support alongside the real pages.

## Feature comparison

| Surface | Electron BLDesk | Rune Spike Widget | Status |
| :--- | :--- | :--- | :--- |
| Headings & lists | Custom `helpMarkdown.ts` | `rune_kit::Markdown` | Full parity |
| Code blocks | `<pre><code>` | Syntax-highlighted (`rune-highlights`) | Improved |
| GFM tables | Not parsed | Native GFM table layout | Improved |
| Cross-links | `help:` / `bldesk:` | `.on_link` callback | Working |
| In-page search | None (topic-only) | `markdown::find` highlights | Improved |

## Sample snippet

```rust
let hits = markdown::find(body, query, Case::Insensitive);
let el = Markdown::new(body)
    .highlights(hits)
    .on_link(|s, url| s.open_help_href(url))
    .build(k);
```

See also: [Firewall](help:firewall#edit-reorder-and-remove-rules), [Network map](help:map), and [Command palette](help:palette).
";

pub fn parse_front_matter(raw: &str) -> (String, String, Vec<String>, String) {
    let normalized = raw.replace("\r\n", "\n");
    let Some(rest) = normalized.strip_prefix("---\n") else {
        return ("Untitled".into(), String::new(), Vec::new(), normalized);
    };
    let Some((front, body)) = rest.split_once("\n---\n") else {
        return ("Untitled".into(), String::new(), Vec::new(), normalized);
    };
    let mut title = String::new();
    let mut summary = String::new();
    let mut keywords = Vec::new();
    for line in front.lines() {
        if let Some(v) = line.strip_prefix("title:") {
            title = v.trim().trim_matches('"').to_owned();
        } else if let Some(v) = line.strip_prefix("summary:") {
            summary = v.trim().trim_matches('"').to_owned();
        } else if let Some(v) = line.strip_prefix("keywords:") {
            let inner = v.trim().trim_start_matches('[').trim_end_matches(']');
            keywords = inner
                .split(',')
                .map(|s| s.trim().trim_matches('"').trim_matches('\'').to_owned())
                .filter(|s| !s.is_empty())
                .collect();
        }
    }
    (title, summary, keywords, body.trim().to_owned())
}

pub fn extract_headings(body: &str) -> Vec<(u8, String)> {
    let mut fenced = false;
    let mut out = Vec::new();
    for line in body.lines() {
        if line.starts_with("```") {
            fenced = !fenced;
            continue;
        }
        if fenced {
            continue;
        }
        if let Some(rest) = line.strip_prefix("### ") {
            out.push((3, rest.trim().to_owned()));
        } else if let Some(rest) = line.strip_prefix("## ") {
            out.push((2, rest.trim().to_owned()));
        } else if let Some(rest) = line.strip_prefix("# ") {
            out.push((1, rest.trim().to_owned()));
        }
    }
    out
}

pub fn load_help_docs() -> Vec<HelpDoc> {
    let mut docs = Vec::new();
    for &(slug, group, raw) in RAW_HELP_PAGES {
        let (title, summary, keywords, body) = parse_front_matter(raw);
        let headings = extract_headings(&body);
        docs.push(HelpDoc {
            slug,
            group,
            title,
            summary,
            keywords,
            body,
            headings,
        });
    }
    let (title, summary, keywords, body) = parse_front_matter(TABLE_DEMO_MD);
    let headings = extract_headings(&body);
    docs.push(HelpDoc {
        slug: "table-demo",
        group: "Spike check",
        title,
        summary,
        keywords,
        body,
        headings,
    });
    docs
}
