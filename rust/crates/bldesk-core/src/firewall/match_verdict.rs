//! Which firewall rule, if any, explains a port being unreachable.
//! Shared semantics with `matrix` so the audit and this verdict never disagree.

use crate::firewall::diff::describe_firewall_rule;
use crate::firewall::matrix::{destination_applies, is_world, ports_include};
use crate::firewall::rules::FirewallRuleLike;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FirewallVerdict<R> {
    Blocked { rule: R, index: usize },
    NoMatchingRule,
    NoRules,
    Unknown,
}

fn matches_tcp(rule: &dyn FirewallRuleLike) -> bool {
    matches!(rule.protocol(), Some("tcp") | Some("all"))
}

fn applies_to_any_source(rule: &dyn FirewallRuleLike) -> bool {
    is_world(rule.source_addresses())
}

/// The first dropping rule that would cover this TCP port.
pub fn explain_unreachable_port<R: FirewallRuleLike + Clone>(
    rules: Option<&[R]>,
    port: u32,
    destination: Option<&str>,
) -> FirewallVerdict<R> {
    let Some(list) = rules else {
        return FirewallVerdict::Unknown;
    };
    if list.is_empty() {
        return FirewallVerdict::NoRules;
    }

    for (i, rule) in list.iter().enumerate() {
        if !matches_tcp(rule) || !ports_include(rule.destination_ports(), port) {
            continue;
        }
        if !destination_applies(rule.destination_addresses(), destination) {
            continue;
        }
        if rule.action() == Some("accept") {
            if applies_to_any_source(rule) {
                return FirewallVerdict::NoMatchingRule;
            }
            continue;
        }
        if rule.action() == Some("drop") {
            return FirewallVerdict::Blocked {
                rule: rule.clone(),
                index: i,
            };
        }
    }
    FirewallVerdict::NoMatchingRule
}

/// One line describing a rule, for pointing at it in the UI.
pub fn describe_rule(rule: &dyn FirewallRuleLike) -> String {
    describe_firewall_rule(rule)
}
