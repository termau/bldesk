//! Small, dependency-free diff helpers for the confirm dialog and the change log.
//! Line diffs are LCS-based so a rule inserted in the middle of a firewall list shows
//! as one `+` line, not a wall of remove/add pairs.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::firewall::rules::FirewallRuleLike;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DiffLineKind {
    Add,
    Remove,
    Same,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffLine {
    pub kind: DiffLineKind,
    pub text: String,
}

/// A before -> after change to one named field, for the change table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FieldChange {
    pub label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
}

/// Longest-common-subsequence line diff. Order-sensitive on purpose.
pub fn diff_lines(before: &[String], after: &[String]) -> Vec<DiffLine> {
    let n = before.len();
    let m = after.len();
    let mut lcs = vec![vec![0usize; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            lcs[i][j] = if before[i] == after[j] {
                lcs[i + 1][j + 1] + 1
            } else {
                lcs[i + 1][j].max(lcs[i][j + 1])
            };
        }
    }
    let mut out = Vec::new();
    let mut i = 0;
    let mut j = 0;
    while i < n && j < m {
        if before[i] == after[j] {
            out.push(DiffLine {
                kind: DiffLineKind::Same,
                text: before[i].clone(),
            });
            i += 1;
            j += 1;
        } else if lcs[i + 1][j] >= lcs[i][j + 1] {
            out.push(DiffLine {
                kind: DiffLineKind::Remove,
                text: before[i].clone(),
            });
            i += 1;
        } else {
            out.push(DiffLine {
                kind: DiffLineKind::Add,
                text: after[j].clone(),
            });
            j += 1;
        }
    }
    while i < n {
        out.push(DiffLine {
            kind: DiffLineKind::Remove,
            text: before[i].clone(),
        });
        i += 1;
    }
    while j < m {
        out.push(DiffLine {
            kind: DiffLineKind::Add,
            text: after[j].clone(),
        });
        j += 1;
    }
    out
}

/// Convenience wrapper for `&str` slices.
pub fn diff_str_lines(before: &[&str], after: &[&str]) -> Vec<DiffLine> {
    let b: Vec<String> = before.iter().map(|s| (*s).to_string()).collect();
    let a: Vec<String> = after.iter().map(|s| (*s).to_string()).collect();
    diff_lines(&b, &a)
}

/// True when the diff contains any change at all.
pub fn has_changes(diff: &[DiffLine]) -> bool {
    diff.iter().any(|l| l.kind != DiffLineKind::Same)
}

/// Count of added / removed lines, for a one-line summary.
pub fn summarise_diff(diff: &[DiffLine]) -> String {
    let mut add = 0usize;
    let mut remove = 0usize;
    for l in diff {
        match l.kind {
            DiffLineKind::Add => add += 1,
            DiffLineKind::Remove => remove += 1,
            DiffLineKind::Same => {}
        }
    }
    let mut parts = Vec::new();
    if add > 0 {
        parts.push(format!("+{add}"));
    }
    if remove > 0 {
        parts.push(format!("\u{2212}{remove}"));
    }
    if parts.is_empty() {
        "no change".to_string()
    } else {
        parts.join(" / ")
    }
}

/// Build a change table from two flat JSON objects, listing only fields that differ.
pub fn changes_between(
    before: &BTreeMap<String, Value>,
    after: &BTreeMap<String, Value>,
    labels: Option<&BTreeMap<String, String>>,
) -> Vec<FieldChange> {
    let mut keys = BTreeSet::new();
    keys.extend(before.keys().cloned());
    keys.extend(after.keys().cloned());
    let mut out = Vec::new();
    for k in keys {
        let a = before.get(&k);
        let b = after.get(&k);
        if a == b {
            continue;
        }
        let label = labels
            .and_then(|l| l.get(&k))
            .cloned()
            .unwrap_or_else(|| k.clone());
        out.push(FieldChange {
            label,
            from: a.and_then(fmt_value),
            to: b.and_then(fmt_value),
        });
    }
    out
}

fn fmt_value(v: &Value) -> Option<String> {
    match v {
        Value::Null => None,
        Value::String(s) if s.is_empty() => None,
        Value::String(s) => Some(s.clone()),
        Value::Array(arr) if arr.is_empty() => None,
        Value::Array(arr) => Some(
            arr.iter()
                .map(|x| match x {
                    Value::String(s) => s.clone(),
                    other => other.to_string(),
                })
                .collect::<Vec<_>>()
                .join(", "),
        ),
        Value::Object(_) => Some(v.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        Value::Number(n) => Some(n.to_string()),
    }
}

/// `accept tcp 22,443 from 0.0.0.0/0 — web` — stable, so identical rules diff as `same`.
pub fn describe_firewall_rule(rule: &dyn FirewallRuleLike) -> String {
    let ports = rule
        .destination_ports()
        .filter(|p| !p.is_empty())
        .map(|p| format!(" {}", p.join(",")))
        .unwrap_or_default();
    let from = rule
        .source_addresses()
        .filter(|p| !p.is_empty())
        .map(|p| format!(" from {}", p.join(",")))
        .unwrap_or_default();
    let to = rule
        .destination_addresses()
        .filter(|p| !p.is_empty())
        .map(|p| format!(" to {}", p.join(",")))
        .unwrap_or_default();
    let desc = rule
        .description()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| format!(" \u{2014} {s}"))
        .unwrap_or_default();
    let action = rule.action().unwrap_or("?");
    let protocol = rule.protocol().unwrap_or("all");
    format!("{action} {protocol}{ports}{from}{to}{desc}")
}

#[derive(Debug, Clone, Default)]
pub struct DnsRecordLike<'a> {
    pub record_type: Option<&'a str>,
    pub name: Option<&'a str>,
    pub data: Option<&'a str>,
    pub priority: Option<i64>,
    pub ttl: Option<i64>,
}

pub fn describe_dns_record(r: &DnsRecordLike<'_>) -> String {
    let pri = r.priority.map(|p| format!(" {p}")).unwrap_or_default();
    let name = r.name.unwrap_or("@");
    let rtype = r.record_type.unwrap_or("?");
    let data = r.data.unwrap_or("");
    format!("{name} {rtype}{pri} {data}").trim().to_string()
}
