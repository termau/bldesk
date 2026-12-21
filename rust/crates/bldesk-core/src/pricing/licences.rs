//! Licensed software for Change Plan — the `change_licenses` half of a resize.
//!
//! All costs come from the API response and are before tax, monthly.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SoftwareLike {
    pub id: i64,
    pub name: String,
    pub description: Option<String>,
    pub group: Option<String>,
    pub enabled: Option<bool>,
    pub cost_per_licence_per_month: f64,
    pub minimum_licence_count: i64,
    pub maximum_licence_count: i64,
    pub licence_step_count: i64,
    pub supported_operating_systems: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LicensedSoftwareEntry {
    pub software: SoftwareLike,
    pub licence_count: i64,
    pub incompatible: bool,
}

/// `software_id -> licence count`. Absent means not licensed.
pub type LicenceSelection = BTreeMap<i64, i64>;

#[derive(Debug, Clone, PartialEq)]
pub struct LicenceGroup {
    pub name: String,
    pub options: Vec<SoftwareLike>,
    pub opt_out: Option<SoftwareLike>,
    pub required: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SplitSoftware {
    pub groups: Vec<LicenceGroup>,
    pub addons: Vec<SoftwareLike>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LicencePayloadEntry {
    pub software_id: i64,
    pub count: i64,
}

pub fn is_opt_out(s: &SoftwareLike) -> bool {
    s.licence_step_count == -1
}

fn by_cost(a: &SoftwareLike, b: &SoftwareLike) -> std::cmp::Ordering {
    a.cost_per_licence_per_month
        .total_cmp(&b.cost_per_licence_per_month)
        .then_with(|| a.name.cmp(&b.name))
}

fn is_not_required_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.contains("not required")
}

/// Split offered licences into mutually-exclusive groups and independent add-ons.
pub fn split_software(offered: &[SoftwareLike]) -> SplitSoftware {
    let mut group_map: BTreeMap<String, Vec<SoftwareLike>> = BTreeMap::new();
    let mut addons: Vec<SoftwareLike> = Vec::new();
    for s in offered {
        if let Some(group) = s.group.as_deref().filter(|g| !g.is_empty()) {
            group_map
                .entry(group.to_string())
                .or_default()
                .push(s.clone());
        } else {
            addons.push(s.clone());
        }
    }
    let groups = group_map
        .into_iter()
        .map(|(name, mut options)| {
            options.sort_by(by_cost);
            let opt_out = options
                .iter()
                .find(|o| is_opt_out(o))
                .or_else(|| options.iter().find(|o| is_not_required_name(&o.name)))
                .cloned();
            let required = opt_out.is_none();
            LicenceGroup {
                name,
                options,
                opt_out,
                required,
            }
        })
        .collect();
    addons.sort_by(by_cost);
    SplitSoftware { groups, addons }
}

/// The option currently selected within a group, if any.
pub fn selected_in_group<'a>(
    g: &'a LicenceGroup,
    selection: &LicenceSelection,
) -> Option<&'a SoftwareLike> {
    g.options
        .iter()
        .find(|o| selection.get(&o.id).copied().unwrap_or(0) > 0)
}

/// Cheapest real (non-opt-out) member of a group.
pub fn cheapest_option(g: &LicenceGroup) -> Option<&SoftwareLike> {
    g.options.iter().find(|o| !is_opt_out(o))
}

/// Fill in any required group that has nothing selected.
pub fn with_required_defaults(
    groups: &[LicenceGroup],
    selection: &LicenceSelection,
) -> LicenceSelection {
    let mut next = selection.clone();
    for g in groups {
        if !g.required || selected_in_group(g, &next).is_some() {
            continue;
        }
        if let Some(pick) = cheapest_option(g) {
            let count = if pick.minimum_licence_count == 0 {
                1
            } else {
                pick.minimum_licence_count
            };
            next.insert(pick.id, count);
        }
    }
    next
}

/// Required groups still without a choice.
pub fn unsatisfied_groups<'a>(
    groups: &'a [LicenceGroup],
    selection: &LicenceSelection,
) -> Vec<&'a LicenceGroup> {
    groups
        .iter()
        .filter(|g| g.required && selected_in_group(g, selection).is_none())
        .collect()
}

/// Monthly cost, before tax, of a selection.
pub fn licence_cost(offered: &[SoftwareLike], selection: &LicenceSelection) -> f64 {
    let mut total = 0.0;
    for (&id, &count) in selection {
        if count > 0
            && let Some(s) = offered.iter().find(|o| o.id == id)
        {
            total += s.cost_per_licence_per_month * count as f64;
        }
    }
    total
}

/// What the server holds today, as a selection (drops `incompatible` entries).
pub fn current_selection(licensed: &[LicensedSoftwareEntry]) -> LicenceSelection {
    let mut out = LicenceSelection::new();
    for l in licensed {
        if !l.incompatible && l.licence_count > 0 {
            out.insert(l.software.id, l.licence_count);
        }
    }
    out
}

/// Monthly cost, before tax, of what the server holds today.
pub fn current_licence_cost(licensed: &[LicensedSoftwareEntry]) -> f64 {
    licensed
        .iter()
        .filter(|l| !l.incompatible)
        .map(|l| l.software.cost_per_licence_per_month * l.licence_count as f64)
        .sum()
}

pub fn selections_equal(a: &LicenceSelection, b: &LicenceSelection) -> bool {
    let keys: BTreeSet<i64> = a.keys().chain(b.keys()).copied().collect();
    keys.into_iter()
        .all(|k| a.get(&k).copied().unwrap_or(0) == b.get(&k).copied().unwrap_or(0))
}

/// Build the `change_licenses.licenses` payload, filtering out opt-out sentinels and non-positive counts.
pub fn to_licence_payload(
    selection: &LicenceSelection,
    offered: &[SoftwareLike],
) -> Vec<LicencePayloadEntry> {
    selection
        .iter()
        .filter(|&(id, count)| {
            if *count <= 0 {
                return false;
            }
            offered
                .iter()
                .find(|o| o.id == *id)
                .is_none_or(|s| !is_opt_out(s))
        })
        .map(|(&software_id, &count)| LicencePayloadEntry { software_id, count })
        .collect()
}

/// `"cPanel: Up to 30 Accounts"` -> `"Up to 30 Accounts"`.
pub fn short_name(s: &SoftwareLike) -> String {
    if let Some(group) = s.group.as_deref().filter(|g| !g.is_empty())
        && let Some(rest) = s.name.strip_prefix(group)
    {
        return rest
            .trim_start_matches(|c: char| c == ':' || c == '-' || c.is_whitespace())
            .to_string();
    }
    s.name.clone()
}

/// `"+$25.00/mo"`, or `"included"` at no cost.
pub fn cost_label(s: &SoftwareLike, count: i64) -> String {
    let c = s.cost_per_licence_per_month * count as f64;
    if c > 0.0 {
        format!("+${c:.2}/mo")
    } else {
        "included".to_string()
    }
}

/// Counts a licence can be bought in, honouring min/max/step.
pub fn count_choices(s: &SoftwareLike) -> Vec<i64> {
    let step = if s.licence_step_count > 0 {
        s.licence_step_count
    } else {
        1
    };
    let mut out = Vec::new();
    let mut n = s.minimum_licence_count;
    while n <= s.maximum_licence_count {
        out.push(n);
        n += step;
    }
    if out.is_empty() { vec![1] } else { out }
}

/// Licences offered by the OS plus compatible non-incompatible licences already held by the server.
pub fn offerable_software(
    os_software: &[SoftwareLike],
    licensed: &[LicensedSoftwareEntry],
    target_os: Option<&str>,
) -> Vec<SoftwareLike> {
    let mut out = os_software.to_vec();
    for l in licensed {
        if l.incompatible || out.iter().any(|o| o.id == l.software.id) {
            continue;
        }
        if let Some(target) = target_os
            && let Some(supported) = l
                .software
                .supported_operating_systems
                .as_ref()
                .filter(|v| !v.is_empty())
            && !supported.iter().any(|s| s == target)
        {
            continue;
        }
        out.push(l.software.clone());
    }
    out
}

/// Held by server but no longer on offer for new purchases.
pub fn is_retained_only(id: i64, os_software: &[SoftwareLike]) -> bool {
    !os_software.iter().any(|o| o.id == id)
}
