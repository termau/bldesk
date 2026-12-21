//! Verb-first command palette parser, target expansion, plan review, and help search
//! (port of BLDesk's `src/renderer/src/lib/commands.ts`).
//!
//! Pure parsing and matching only — never mutates a server. Mutating palette plans
//! must pass through [`crate::confirm::ConfirmGate::approve_palette_plan`].

use serde::{Deserialize, Serialize};

use crate::deeplink::{SERVER_SUB_TABS, TOP_TABS};
use crate::help::{HelpHit, INITIAL_HELP_LIMIT, search_help_limited};
use crate::ssh::validate_ssh_target;
use crate::tags::{
    ServerGroup, TagMap, TargetMatch, TargetServer, expand_group_refs, match_servers,
};

/// Canonical command palette verbs (all 16).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Verb {
    Reboot,
    Shutdown,
    Poweroff,
    Start,
    Cycle,
    Backup,
    Dns,
    Tag,
    Create,
    Ssh,
    Console,
    Open,
    Link,
    Go,
    Help,
    Ask,
}

/// Power verbs that map to BinaryLane server actions.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PowerVerb {
    Reboot,
    Shutdown,
    Poweroff,
    Start,
    Cycle,
}

impl PowerVerb {
    pub fn action_type(self) -> &'static str {
        match self {
            Self::Reboot => "reboot",
            Self::Shutdown => "shutdown",
            Self::Poweroff => "power_off",
            Self::Start => "power_on",
            Self::Cycle => "power_cycle",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Reboot => "Reboot",
            Self::Shutdown => "Shutdown (graceful)",
            Self::Poweroff => "Power off (hard)",
            Self::Start => "Power on",
            Self::Cycle => "Power cycle",
        }
    }
}

/// Metadata for a command palette verb.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VerbSpec {
    pub verb: Verb,
    pub usage: &'static str,
    pub summary: &'static str,
    pub mutates: bool,
}

/// All 16 supported verbs, matching `VERB_SPECS` in `commands.ts`.
pub const VERB_SPECS: &[VerbSpec] = &[
    VerbSpec {
        verb: Verb::Reboot,
        usage: "restart <servers>",
        summary: "Reboot running servers",
        mutates: true,
    },
    VerbSpec {
        verb: Verb::Shutdown,
        usage: "shutdown <servers>",
        summary: "Graceful shutdown (ACPI)",
        mutates: true,
    },
    VerbSpec {
        verb: Verb::Poweroff,
        usage: "poweroff <servers>",
        summary: "Hard power off",
        mutates: true,
    },
    VerbSpec {
        verb: Verb::Start,
        usage: "start <servers>",
        summary: "Power on stopped servers",
        mutates: true,
    },
    VerbSpec {
        verb: Verb::Cycle,
        usage: "cycle <servers>",
        summary: "Hard power cycle",
        mutates: true,
    },
    VerbSpec {
        verb: Verb::Backup,
        usage: "backup <servers> [\"label\"]",
        summary: "Take a temporary backup",
        mutates: true,
    },
    VerbSpec {
        verb: Verb::Dns,
        usage: "dns add <TYPE> <fqdn> <value> [priority]",
        summary: "Add a DNS record to a hosted zone",
        mutates: true,
    },
    VerbSpec {
        verb: Verb::Tag,
        usage: "tag add|remove <name> <servers>",
        summary: "Tag servers locally; @name then targets them anywhere",
        mutates: false,
    },
    VerbSpec {
        verb: Verb::Create,
        usage: "create <hostname> from <template>",
        summary: "New server from a template (opens the create form prefilled)",
        mutates: true,
    },
    VerbSpec {
        verb: Verb::Ssh,
        usage: "ssh <server|ip> [--native]",
        summary: "Open SSH as root; --native forces the OS terminal",
        mutates: false,
    },
    VerbSpec {
        verb: Verb::Console,
        usage: "console <server>",
        summary: "Open the rescue console",
        mutates: false,
    },
    VerbSpec {
        verb: Verb::Open,
        usage: "open <server> [subtab]",
        summary: "Open a server (overview, network, firewall…)",
        mutates: false,
    },
    VerbSpec {
        verb: Verb::Link,
        usage: "link <server> [subtab]",
        summary: "Copy a bldesk-rune:// link",
        mutates: false,
    },
    VerbSpec {
        verb: Verb::Go,
        usage: "go <tab>",
        summary: "Jump to a tab (servers, dns, firewall…)",
        mutates: false,
    },
    VerbSpec {
        verb: Verb::Help,
        usage: "help [words]",
        summary: "Show commands or search BLDesk help",
        mutates: false,
    },
    VerbSpec {
        verb: Verb::Ask,
        usage: "ask <question>",
        summary: "Ask BinaryLane using published articles",
        mutates: false,
    },
];

const VERB_ALIASES: &[(&str, Verb)] = &[
    ("create", Verb::Create),
    ("new", Verb::Create),
    ("deploy", Verb::Create),
    ("reboot", Verb::Reboot),
    ("restart", Verb::Reboot),
    ("shutdown", Verb::Shutdown),
    ("stop", Verb::Shutdown),
    ("halt", Verb::Shutdown),
    ("poweroff", Verb::Poweroff),
    ("power-off", Verb::Poweroff),
    ("kill", Verb::Poweroff),
    ("start", Verb::Start),
    ("boot", Verb::Start),
    ("poweron", Verb::Start),
    ("power-on", Verb::Start),
    ("cycle", Verb::Cycle),
    ("powercycle", Verb::Cycle),
    ("power-cycle", Verb::Cycle),
    ("backup", Verb::Backup),
    ("backups", Verb::Backup),
    ("bak", Verb::Backup),
    ("snapshot", Verb::Backup),
    ("snap", Verb::Backup),
    ("ssh", Verb::Ssh),
    ("console", Verb::Console),
    ("rescue", Verb::Console),
    ("open", Verb::Open),
    ("show", Verb::Open),
    ("link", Verb::Link),
    ("copy", Verb::Link),
    ("dns", Verb::Dns),
    ("tag", Verb::Tag),
    ("tags", Verb::Tag),
    ("group", Verb::Tag),
    ("go", Verb::Go),
    ("goto", Verb::Go),
    ("tab", Verb::Go),
    ("help", Verb::Help),
    ("ask", Verb::Ask),
    ("??", Verb::Ask),
    ("?", Verb::Help),
];

const DNS_TYPES: &[&str] = &["A", "AAAA", "CAA", "CNAME", "MX", "NS", "SRV", "TXT"];

pub fn spec_for(verb: Verb) -> &'static VerbSpec {
    VERB_SPECS
        .iter()
        .find(|s| s.verb == verb)
        .expect("all 16 verbs present in VERB_SPECS")
}

/// Splits on whitespace while honouring `"double quotes"`.
pub fn tokenise(input: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let mut saw_any = false;
    for ch in input.chars() {
        if ch == '"' {
            quoted = !quoted;
            saw_any = true;
            continue;
        }
        if !quoted && ch.is_whitespace() {
            if !cur.is_empty() || saw_any {
                out.push(std::mem::take(&mut cur));
            }
            saw_any = false;
            continue;
        }
        cur.push(ch);
        saw_any = true;
    }
    if !cur.is_empty() || saw_any {
        out.push(cur);
    }
    out
}

/// Detects the canonical verb at the start of `input`, or `None` for plain search.
pub fn detect_verb(input: &str) -> Option<Verb> {
    let head = tokenise(input.trim_start())
        .into_iter()
        .next()?
        .to_ascii_lowercase();
    resolve_alias(&head)
}

fn resolve_alias(alias: &str) -> Option<Verb> {
    VERB_ALIASES
        .iter()
        .find(|(a, _)| *a == alias)
        .map(|(_, v)| *v)
}

/// Returns verbs whose alias starts with `prefix`.
pub fn verbs_matching(prefix: &str) -> Vec<&'static VerbSpec> {
    let p = prefix.trim().to_ascii_lowercase();
    if p.is_empty() {
        return VERB_SPECS.iter().collect();
    }
    VERB_SPECS
        .iter()
        .filter(|spec| {
            VERB_ALIASES
                .iter()
                .any(|(alias, verb)| *verb == spec.verb && alias.starts_with(&p))
        })
        .collect()
}

/// Tag mutation operation in `tag add|remove`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TagOp {
    Add,
    Remove,
}

/// Parsed command palette input.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ParsedCommand {
    Power {
        verb: PowerVerb,
        targets: String,
    },
    Backup {
        targets: String,
        label: Option<String>,
    },
    Ssh {
        target: String,
        native: bool,
    },
    Console {
        target: String,
    },
    Open {
        target: String,
        sub_tab: Option<String>,
        console: bool,
    },
    Link {
        target: String,
        sub_tab: Option<String>,
    },
    Go {
        tab: String,
    },
    DnsAdd {
        record_type: String,
        fqdn: String,
        value: String,
        priority: Option<u16>,
    },
    Tag {
        op: TagOp,
        tag: String,
        targets: String,
    },
    Create {
        hostname: String,
        template: String,
    },
    Help {
        query: Option<String>,
    },
    Ask {
        query: String,
    },
    Incomplete {
        verb: Verb,
        usage: &'static str,
        problem: Option<String>,
    },
}

/// Parses a verb-first palette line into a [`ParsedCommand`].
pub fn parse_command(input: &str) -> Option<ParsedCommand> {
    let tokens = tokenise(input.trim());
    let head = tokens.first()?.to_ascii_lowercase();
    let verb = resolve_alias(&head)?;
    let args = &tokens[1..];
    let usage = spec_for(verb).usage;
    let incomplete = |problem: Option<String>| ParsedCommand::Incomplete {
        verb,
        usage,
        problem,
    };

    Some(match verb {
        Verb::Reboot | Verb::Shutdown | Verb::Poweroff | Verb::Start | Verb::Cycle => {
            if args.is_empty() {
                return Some(incomplete(None));
            }
            let pv = match verb {
                Verb::Reboot => PowerVerb::Reboot,
                Verb::Shutdown => PowerVerb::Shutdown,
                Verb::Poweroff => PowerVerb::Poweroff,
                Verb::Start => PowerVerb::Start,
                Verb::Cycle => PowerVerb::Cycle,
                _ => unreachable!(),
            };
            ParsedCommand::Power {
                verb: pv,
                targets: args.join(","),
            }
        }
        Verb::Backup => {
            if args.is_empty() {
                return Some(incomplete(None));
            }
            let joined = args[1..].join(" ");
            let label = joined.trim();
            ParsedCommand::Backup {
                targets: args[0].clone(),
                label: (!label.is_empty()).then(|| label.to_owned()),
            }
        }
        Verb::Ssh => {
            if args.is_empty() {
                return Some(incomplete(None));
            }
            if args[0] == "--native" || args.len() > 2 || (args.len() == 2 && args[1] != "--native")
            {
                return Some(incomplete(Some("Use ssh <server> [--native]".to_owned())));
            }
            ParsedCommand::Ssh {
                target: args[0].clone(),
                native: args.get(1).is_some_and(|a| a == "--native"),
            }
        }
        Verb::Console => {
            if args.is_empty() {
                return Some(incomplete(None));
            }
            ParsedCommand::Console {
                target: args[0].clone(),
            }
        }
        Verb::Open => {
            if args.is_empty() {
                return Some(incomplete(None));
            }
            if args[0].eq_ignore_ascii_case("console") {
                let Some(target) = args.get(1) else {
                    return Some(incomplete(None));
                };
                return Some(ParsedCommand::Open {
                    target: target.clone(),
                    sub_tab: None,
                    console: true,
                });
            }
            let sub_tab = if let Some(raw) = args.get(1) {
                let Some(norm) = normalise_sub_tab(raw) else {
                    return Some(incomplete(Some(format!(
                        "Unknown sub-tab \"{raw}\". One of: {}",
                        SERVER_SUB_TABS.join(", ")
                    ))));
                };
                Some(norm.to_owned())
            } else {
                None
            };
            ParsedCommand::Open {
                target: args[0].clone(),
                sub_tab,
                console: false,
            }
        }
        Verb::Link => {
            if args.is_empty() {
                return Some(incomplete(None));
            }
            let sub_tab = if let Some(raw) = args.get(1) {
                let Some(norm) = normalise_sub_tab(raw) else {
                    return Some(incomplete(Some(format!(
                        "Unknown sub-tab \"{raw}\". One of: {}",
                        SERVER_SUB_TABS.join(", ")
                    ))));
                };
                Some(norm.to_owned())
            } else {
                None
            };
            ParsedCommand::Link {
                target: args[0].clone(),
                sub_tab,
            }
        }
        Verb::Go => {
            let Some(raw) = args.first() else {
                return Some(incomplete(None));
            };
            let Some(tab) = normalise_tab(raw) else {
                return Some(incomplete(Some(format!(
                    "Unknown tab \"{raw}\". One of: {}",
                    TOP_TABS.join(", ")
                ))));
            };
            ParsedCommand::Go {
                tab: tab.to_owned(),
            }
        }
        Verb::Dns => {
            if !args.first().is_some_and(|a| a.eq_ignore_ascii_case("add")) {
                return Some(incomplete(None));
            }
            let (Some(raw_type), Some(fqdn), Some(value)) = (args.get(1), args.get(2), args.get(3))
            else {
                return Some(incomplete(None));
            };
            let record_type = raw_type.to_ascii_uppercase();
            if !DNS_TYPES.contains(&record_type.as_str()) {
                return Some(incomplete(Some(format!(
                    "Unknown record type \"{raw_type}\". One of: A, AAAA, CNAME, MX, NS, TXT (SRV and CAA are added from the DNS tab)"
                ))));
            }
            if record_type == "SRV" || record_type == "CAA" {
                let extra = if record_type == "SRV" {
                    "a priority, weight and port"
                } else {
                    "flags and a tag"
                };
                return Some(incomplete(Some(format!(
                    "{record_type} records need {extra}: add it from Add Record on the DNS tab"
                ))));
            }
            let priority = if let Some(raw_prio) = args.get(4) {
                if record_type != "MX" {
                    return Some(incomplete(Some(format!(
                        "{record_type} records take no priority: dns add {record_type} {fqdn} {value}"
                    ))));
                }
                let Ok(p) = raw_prio.parse::<u16>() else {
                    return Some(incomplete(Some(format!(
                        "Priority must be a whole number from 0 to 65535, got \"{raw_prio}\""
                    ))));
                };
                Some(p)
            } else {
                None
            };
            if record_type == "MX" && priority.is_none() {
                return Some(incomplete(Some(format!(
                    "MX records need a priority: dns add MX {fqdn} {value} 10"
                ))));
            }
            ParsedCommand::DnsAdd {
                record_type,
                fqdn: fqdn.to_ascii_lowercase().trim_end_matches('.').to_owned(),
                value: value.clone(),
                priority,
            }
        }
        Verb::Tag => {
            let op = match args.first().map(|s| s.to_ascii_lowercase()).as_deref() {
                Some("add") => TagOp::Add,
                Some("remove" | "rm") => TagOp::Remove,
                _ => return Some(incomplete(None)),
            };
            let Some(tag) = args.get(1) else {
                return Some(incomplete(None));
            };
            if args.len() < 3 {
                return Some(incomplete(None));
            }
            ParsedCommand::Tag {
                op,
                tag: tag.strip_prefix('@').unwrap_or(tag).to_owned(),
                targets: args[2..].join(","),
            }
        }
        Verb::Create => {
            let Some(hostname) = args.first() else {
                return Some(incomplete(None));
            };
            if !args.get(1).is_some_and(|a| a.eq_ignore_ascii_case("from")) || args.len() < 3 {
                return Some(incomplete(Some(
                    "Say which template: create <hostname> from <template name>".to_owned(),
                )));
            }
            ParsedCommand::Create {
                hostname: hostname.clone(),
                template: args[2..].join(" "),
            }
        }
        Verb::Help => {
            let query = (!args.is_empty()).then(|| args.join(" "));
            ParsedCommand::Help { query }
        }
        Verb::Ask => {
            if args.is_empty() {
                return Some(incomplete(None));
            }
            ParsedCommand::Ask {
                query: args.join(" "),
            }
        }
    })
}

fn normalise_sub_tab(raw: &str) -> Option<&'static str> {
    let s = raw.to_ascii_lowercase();
    let mapped = match s.as_str() {
        "net" => "network",
        "remote" | "access" | "console" => "remote-access",
        "fw" => "firewall",
        "metrics" | "stats" => "usage",
        "config" => "settings",
        "rescue" => "recovery",
        other => other,
    };
    SERVER_SUB_TABS.iter().copied().find(|&t| t == mapped)
}

fn normalise_tab(raw: &str) -> Option<&'static str> {
    let s = raw.to_ascii_lowercase();
    let mapped = match s.as_str() {
        "server" | "vps" => "servers",
        "vpc" | "networks" => "vpcs",
        "fw" | "firewalls" => "firewall",
        "lb" | "lbs" | "loadbalancer" | "load-balancers" => "loadbalancers",
        "domains" => "dns",
        "backup" => "backups",
        "ssh" | "ssh-keys" => "keys",
        "invoices" | "bill" => "billing",
        "term" | "shell" => "terminal",
        "network" | "topology" => "map",
        "utilisation" | "utilization" => "heatmap",
        "docs" | "support" => "help",
        other => other,
    };
    TOP_TABS.iter().copied().find(|&t| t == mapped)
}

/// A target skipped during palette plan review, with the reason shown to the user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SkippedTarget {
    pub matched: TargetMatch,
    pub reason: String,
}

/// Target-list plan produced for review before calling `ConfirmGate::approve_palette_plan`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TargetPlan {
    pub eligible: Vec<TargetMatch>,
    pub skipped: Vec<SkippedTarget>,
    pub unmatched: Vec<String>,
}

/// Partitions matched servers by status, skipping only `new` and `archive`.
/// Deliberately does NOT gate on `active`/`off` (per measured API behavior in `commands.ts`).
pub fn partition_by_status(matches: Vec<TargetMatch>) -> (Vec<TargetMatch>, Vec<SkippedTarget>) {
    let mut eligible = Vec::new();
    let mut skipped = Vec::new();
    for m in matches {
        match m.server.status.as_deref() {
            Some("new") => skipped.push(SkippedTarget {
                matched: m,
                reason: "still being built".to_owned(),
            }),
            Some("archive") => skipped.push(SkippedTarget {
                matched: m,
                reason: "archived (non-payment)".to_owned(),
            }),
            _ => eligible.push(m),
        }
    }
    (eligible, skipped)
}

/// Builds a reviewed target plan by expanding `@group`/`@tag`, matching servers, and partitioning status.
pub fn build_target_plan(
    expression: &str,
    servers: &[TargetServer],
    tags: &TagMap,
    groups: &[ServerGroup],
) -> TargetPlan {
    let (expanded, unknown_groups) = expand_group_refs(expression, groups, servers, tags);
    let (matches, mut unmatched) = match_servers(servers, &expanded);
    let (eligible, skipped) = partition_by_status(matches);
    for g in unknown_groups {
        if !unmatched.contains(&g) {
            unmatched.push(g);
        }
    }
    TargetPlan {
        eligible,
        skipped,
        unmatched,
    }
}

/// Resolves SSH broadcast targets (mirrors `broadcastTargets` in `terminalSessions.ts`),
/// surfacing known-but-empty `@group` references so partial fan-outs are never silent.
pub fn broadcast_targets(
    expression: &str,
    servers: &[TargetServer],
    tags: &TagMap,
    groups: &[ServerGroup],
    host_for: Option<&dyn Fn(&TargetServer) -> String>,
) -> TargetPlan {
    let (expanded, unknown_groups) = expand_group_refs(expression, groups, servers, tags);
    let (matches, mut unmatched) = match_servers(servers, &expanded);
    let (status_eligible, mut skipped) = partition_by_status(matches);

    let mut eligible = Vec::new();
    for m in status_eligible {
        if let Some(resolver) = host_for {
            let host = resolver(&m.server);
            if validate_ssh_target(&crate::ssh::SshTarget::new(host)).is_ok() {
                eligible.push(m);
            } else {
                skipped.push(SkippedTarget {
                    matched: m,
                    reason: "invalid connect address".to_owned(),
                });
            }
        } else if !m.server.public_ipv4.is_empty() {
            eligible.push(m);
        } else {
            skipped.push(SkippedTarget {
                matched: m,
                reason: "no public IPv4 address".to_owned(),
            });
        }
    }

    for g in unknown_groups {
        if !unmatched.contains(&g) {
            unmatched.push(g);
        }
    }
    for part in expression.split(',').map(str::trim) {
        if part.starts_with('@') {
            let (exp, _) = expand_group_refs(part, groups, servers, tags);
            if exp.is_empty() && !unmatched.iter().any(|u| u == part) {
                unmatched.push(part.to_owned());
            }
        }
    }

    TargetPlan {
        eligible,
        skipped,
        unmatched,
    }
}

/// Splits an FQDN into `(domain, record_name)` using the longest matching hosted zone.
pub fn resolve_dns_target(zones: &[&str], fqdn: &str) -> Option<(String, String)> {
    let host = fqdn.to_ascii_lowercase().trim_end_matches('.').to_owned();
    let mut best: Option<String> = None;
    for z in zones {
        let zone = z.to_ascii_lowercase().trim_end_matches('.').to_owned();
        let suffix = format!(".{zone}");
        if (host == zone || host.ends_with(&suffix))
            && best.as_ref().is_none_or(|b| zone.len() > b.len())
        {
            best = Some(zone);
        }
    }
    let domain = best?;
    let name = if host == domain {
        "@".to_owned()
    } else {
        host[..host.len() - domain.len() - 1].to_owned()
    };
    Some((domain, name))
}

/// Searches bundled help pages from the command palette (initial cap of 5 hits).
pub fn search_palette_help(query: &str) -> Vec<HelpHit> {
    search_help_limited(query, INITIAL_HELP_LIMIT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_all_16_verbs_and_aliases() {
        assert_eq!(VERB_SPECS.len(), 16);
        assert!(matches!(
            parse_command("restart web-1"),
            Some(ParsedCommand::Power {
                verb: PowerVerb::Reboot,
                ..
            })
        ));
        assert!(matches!(
            parse_command("stop web-1"),
            Some(ParsedCommand::Power {
                verb: PowerVerb::Shutdown,
                ..
            })
        ));
        assert!(matches!(
            parse_command("kill web-1"),
            Some(ParsedCommand::Power {
                verb: PowerVerb::Poweroff,
                ..
            })
        ));
        assert!(matches!(
            parse_command("boot web-1"),
            Some(ParsedCommand::Power {
                verb: PowerVerb::Start,
                ..
            })
        ));
        assert!(matches!(
            parse_command("powercycle web-1"),
            Some(ParsedCommand::Power {
                verb: PowerVerb::Cycle,
                ..
            })
        ));
        assert_eq!(
            parse_command("backup web-1 \"pre upgrade\""),
            Some(ParsedCommand::Backup {
                targets: "web-1".into(),
                label: Some("pre upgrade".into()),
            })
        );
        assert_eq!(
            parse_command("ssh web --native"),
            Some(ParsedCommand::Ssh {
                target: "web".into(),
                native: true
            })
        );
        assert!(matches!(
            parse_command("ssh web --wrong"),
            Some(ParsedCommand::Incomplete { .. })
        ));
        assert!(matches!(
            parse_command("console #42"),
            Some(ParsedCommand::Console { .. })
        ));
        assert_eq!(
            parse_command("open jumpbox net"),
            Some(ParsedCommand::Open {
                target: "jumpbox".into(),
                sub_tab: Some("network".into()),
                console: false
            })
        );
        assert_eq!(
            parse_command("link jumpbox fw"),
            Some(ParsedCommand::Link {
                target: "jumpbox".into(),
                sub_tab: Some("firewall".into())
            })
        );
        assert_eq!(
            parse_command("go domains"),
            Some(ParsedCommand::Go { tab: "dns".into() })
        );
        assert_eq!(
            parse_command("dns add MX example.com mail.example.com 10"),
            Some(ParsedCommand::DnsAdd {
                record_type: "MX".into(),
                fqdn: "example.com".into(),
                value: "mail.example.com".into(),
                priority: Some(10),
            })
        );
        assert!(matches!(
            parse_command("dns add SRV example.com x"),
            Some(ParsedCommand::Incomplete { .. })
        ));
        assert_eq!(
            parse_command("tag add @prod web-*"),
            Some(ParsedCommand::Tag {
                op: TagOp::Add,
                tag: "prod".into(),
                targets: "web-*".into()
            })
        );
        assert_eq!(
            parse_command("create web-01 from \"Docker host\""),
            Some(ParsedCommand::Create {
                hostname: "web-01".into(),
                template: "Docker host".into()
            })
        );
        assert_eq!(
            parse_command("? firewall"),
            Some(ParsedCommand::Help {
                query: Some("firewall".into())
            })
        );
        assert_eq!(
            parse_command("ask how do backups work"),
            Some(ParsedCommand::Ask {
                query: "how do backups work".into()
            })
        );
    }

    #[test]
    fn target_plan_and_broadcast_expansion_match_bldesk() {
        let fleet = vec![
            TargetServer::new(1, "web-1").with_public_ip("192.0.2.1"),
            TargetServer::new(2, "web-2").with_public_ip("192.0.2.2"),
            TargetServer::new(3, "web-3")
                .with_status("archive")
                .with_public_ip("192.0.2.3"),
            TargetServer::new(4, "web-4"), // no public IPv4
        ];
        let mut tags = TagMap::new();
        tags.insert(1, vec!["prod".into()]);
        let empty = ServerGroup {
            id: "g1".into(),
            name: "empty".into(),
            pattern: String::new(),
            server_ids: vec![],
            created_at: String::new(),
        };
        let plan = broadcast_targets("@prod,web-*,@missing,@empty", &fleet, &tags, &[empty], None);
        assert_eq!(
            plan.eligible
                .iter()
                .map(|m| m.server.id)
                .collect::<Vec<_>>(),
            vec![1, 2]
        );
        assert_eq!(plan.skipped.len(), 2);
        assert_eq!(plan.unmatched, vec!["@missing", "@empty"]);
    }

    #[test]
    fn dns_zone_resolution_uses_longest_suffix() {
        assert_eq!(
            resolve_dns_target(&["example.com", "sub.example.com"], "api.sub.example.com."),
            Some(("sub.example.com".into(), "api".into()))
        );
        assert_eq!(
            resolve_dns_target(&["example.com"], "example.com"),
            Some(("example.com".into(), "@".into()))
        );
        assert_eq!(resolve_dns_target(&["example.com"], "other.org"), None);
    }

    #[test]
    fn palette_help_search_respects_initial_cap() {
        let hits = search_palette_help("firewall");
        assert!(!hits.is_empty());
        assert!(hits.len() <= INITIAL_HELP_LIMIT);
    }
}
