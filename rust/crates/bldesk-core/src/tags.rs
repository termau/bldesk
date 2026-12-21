//! Local server tags, tag colours, groups, JSON import/export, and target matching
//! (port of BLDesk's `src/renderer/src/lib/tags.ts` and `src/renderer/src/lib/serverGroups.ts`).
//!
//! Two namespaces, always explicit:
//! - Plain text in a target or search matches a SERVER (name, IP, `#id`), never a tag.
//! - `@name` matches a tag or saved group, never a server name.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::history::utc_now_iso;

/// `server_id -> sorted unique tag names`.
pub type TagMap = BTreeMap<i64, Vec<String>>;

/// `tag_name -> preset key or #rrggbb hex`.
pub type TagColorMap = BTreeMap<String, String>;

/// Kind tag written into exported tag JSON files.
pub const TAGS_FILE_KIND: &str = "bldesk/tags@1";

/// Maximum accepted tag import file size (1 MiB).
pub const TAGS_FILE_MAX_BYTES: usize = 1024 * 1024;

/// Built-in tag colour preset keys in palette order.
pub const TAG_COLOR_KEYS: &[&str] = &[
    "slate", "blue", "teal", "green", "amber", "red", "purple", "pink",
];

/// Returns the swatch hex for a preset key.
pub fn preset_hex(key: &str) -> Option<&'static str> {
    match key {
        "slate" => Some("#64748b"),
        "blue" => Some("#2563eb"),
        "teal" => Some("#0d9488"),
        "green" => Some("#16a34a"),
        "amber" => Some("#f59e0b"),
        "red" => Some("#dc2626"),
        "purple" => Some("#9333ea"),
        "pink" => Some("#db2777"),
        _ => None,
    }
}

/// Keeps letters, numbers, dots, dashes and underscores, lower-cased, stripping one leading `@`.
pub fn normalise_tag(tag: &str) -> String {
    let trimmed = tag.trim();
    let without_at = trimmed.strip_prefix('@').unwrap_or(trimmed);
    without_at
        .to_ascii_lowercase()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
        .collect()
}

/// Explains why a typed tag name cannot be used, or `None` if valid.
pub fn tag_name_problem(raw: &str) -> Option<String> {
    if !normalise_tag(raw).is_empty() {
        return None;
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        Some("Type a tag name: letters, numbers, dots, dashes and underscores.".to_owned())
    } else {
        Some(format!(
            "\"{trimmed}\" has no usable characters. A tag is letters, numbers, dots, dashes and underscores."
        ))
    }
}

/// Returns the tags assigned to `server_id`.
pub fn tags_of(tags: &TagMap, server_id: i64) -> &[String] {
    tags.get(&server_id).map(Vec::as_slice).unwrap_or(&[])
}

/// Returns a new [`TagMap`] with `tag` added or removed on `server_ids`.
pub fn with_tag(tags: &TagMap, server_ids: &[i64], tag: &str, present: bool) -> TagMap {
    let t = normalise_tag(tag);
    if t.is_empty() {
        return tags.clone();
    }
    let mut next = tags.clone();
    for &id in server_ids {
        let mut set: BTreeSet<String> = next
            .get(&id)
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .collect();
        if present {
            set.insert(t.clone());
        } else {
            set.remove(&t);
        }
        if set.is_empty() {
            next.remove(&id);
        } else {
            next.insert(id, set.into_iter().collect());
        }
    }
    next
}

/// Tag usage count entry.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TagCount {
    pub tag: String,
    pub count: usize,
}

/// Every tag in use with how many servers carry it, sorted alphabetically.
pub fn all_tags(tags: &TagMap) -> Vec<TagCount> {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for list in tags.values() {
        for t in list {
            *counts.entry(t.clone()).or_insert(0) += 1;
        }
    }
    counts
        .into_iter()
        .map(|(tag, count)| TagCount { tag, count })
        .collect()
}

/// Count of servers carrying `tag`, optionally restricted to `live_ids`.
pub fn tag_server_count(tags: &TagMap, tag: &str, live_ids: Option<&HashSet<i64>>) -> usize {
    tags.iter()
        .filter(|(id, list)| {
            live_ids.is_none_or(|live| live.contains(id)) && list.iter().any(|t| t == tag)
        })
        .count()
}

/// Tags present on `live_ids`, sorted case-insensitively.
pub fn live_tag_counts(tags: &TagMap, live_ids: &HashSet<i64>) -> Vec<TagCount> {
    let mut out: Vec<TagCount> = all_tags(tags)
        .into_iter()
        .map(|tc| TagCount {
            count: tag_server_count(tags, &tc.tag, Some(live_ids)),
            tag: tc.tag,
        })
        .filter(|tc| tc.count > 0)
        .collect();
    out.sort_by_key(|a| a.tag.to_ascii_lowercase());
    out
}

// ---------------------------------------------------------------------------
// Colours
// ---------------------------------------------------------------------------

pub fn is_tag_color_key(value: &str) -> bool {
    TAG_COLOR_KEYS.contains(&value)
}

/// Normalises `#rgb`, `#rrggbb` (with or without `#`, any case) to lower-case `#rrggbb`.
pub fn normalise_hex(raw: &str) -> Option<String> {
    let s = raw
        .trim()
        .strip_prefix('#')
        .unwrap_or(raw.trim())
        .to_ascii_lowercase();
    if s.len() == 3 && s.bytes().all(|b| b.is_ascii_hexdigit()) {
        let mut out = String::with_capacity(7);
        out.push('#');
        for ch in s.chars() {
            out.push(ch);
            out.push(ch);
        }
        return Some(out);
    }
    if s.len() == 6 && s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Some(format!("#{s}"));
    }
    None
}

pub fn hex_problem(raw: &str) -> Option<String> {
    if normalise_hex(raw).is_some() {
        return None;
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        Some("Type a colour as 3 or 6 hex digits, such as #1e90ff.".to_owned())
    } else {
        Some(format!(
            "\"{trimmed}\" is not a colour. Use 3 or 6 hex digits, such as #1e90ff."
        ))
    }
}

pub fn is_tag_color_value(value: &str) -> bool {
    is_tag_color_key(value)
        || (value.len() == 7
            && value.starts_with('#')
            && value
                .bytes()
                .skip(1)
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)))
}

/// Canonical form: a hex matching a preset becomes that preset key.
pub fn canonical_color(color: &str) -> String {
    if is_tag_color_key(color) {
        return color.to_owned();
    }
    let Some(hex) = normalise_hex(color) else {
        return color.to_owned();
    };
    if let Some(&key) = TAG_COLOR_KEYS
        .iter()
        .find(|&&k| preset_hex(k) == Some(hex.as_str()))
    {
        return key.to_owned();
    }
    hex
}

pub fn color_hex(color: &str) -> Option<String> {
    if let Some(hex) = preset_hex(color) {
        return Some(hex.to_owned());
    }
    normalise_hex(color)
}

pub fn color_of<'a>(colors: &'a TagColorMap, tag: &str) -> Option<&'a str> {
    colors
        .get(tag)
        .map(String::as_str)
        .filter(|v| is_tag_color_value(v))
}

pub fn with_tag_color(colors: &TagColorMap, tag: &str, color: Option<&str>) -> TagColorMap {
    let mut next = colors.clone();
    match color {
        Some(c) if !c.is_empty() => {
            next.insert(tag.to_owned(), canonical_color(c));
        }
        _ => {
            next.remove(tag);
        }
    }
    next
}

pub fn prune_tag_colors(colors: &TagColorMap, tags: &TagMap) -> TagColorMap {
    let used: HashSet<&str> = tags
        .values()
        .flat_map(|v| v.iter().map(String::as_str))
        .collect();
    colors
        .iter()
        .filter(|(k, _)| used.contains(k.as_str()))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect()
}

/// Picks the first unused preset colour, or falls back to a deterministic distinct hex.
pub fn pick_auto_color<'a>(in_use: impl IntoIterator<Item = &'a str>) -> String {
    let taken: HashSet<String> = in_use.into_iter().map(canonical_color).collect();
    for &key in TAG_COLOR_KEYS {
        if !taken.contains(key) {
            return key.to_owned();
        }
    }
    // All presets taken: walk golden-angle hues for a clean fallback.
    let mut idx = taken.len() as u32;
    loop {
        let hue = (idx.wrapping_mul(137)) % 360;
        let hex = hsl_to_hex(hue as f64, 0.7, 0.5);
        if !taken.contains(&hex) {
            return hex;
        }
        idx += 1;
    }
}

fn hsl_to_hex(h: f64, s: f64, l: f64) -> String {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let hh = (h % 360.0) / 60.0;
    let x = c * (1.0 - ((hh % 2.0) - 1.0).abs());
    let m = l - c / 2.0;
    let (r, g, b) = match hh as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let to_u8 = |v: f64| ((v + m) * 255.0).round().clamp(0.0, 255.0) as u8;
    format!("#{:02x}{:02x}{:02x}", to_u8(r), to_u8(g), to_u8(b))
}

/// Assigns colours to newly added tags and prunes colours of removed tags.
pub fn auto_color_new_tags(prev: &TagMap, next: &TagMap, colors: &TagColorMap) -> TagColorMap {
    let before: HashSet<&str> = prev
        .values()
        .flat_map(|v| v.iter().map(String::as_str))
        .collect();
    let mut out = prune_tag_colors(colors, next);
    let mut fresh: BTreeSet<&str> = BTreeSet::new();
    for list in next.values() {
        for tag in list {
            if !before.contains(tag.as_str()) && color_of(&out, tag).is_none() {
                fresh.insert(tag.as_str());
            }
        }
    }
    for tag in fresh {
        let chosen = pick_auto_color(out.values().map(String::as_str));
        out.insert(tag.to_owned(), chosen);
    }
    out
}

/// Result of renaming a tag across all servers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RenameTagResult {
    pub tags: TagMap,
    pub colors: TagColorMap,
    pub renamed: usize,
    pub merged: bool,
}

/// Renames `from` to `to` everywhere; merges cleanly if `to` already exists.
pub fn rename_tag(tags: &TagMap, colors: &TagColorMap, from: &str, to: &str) -> RenameTagResult {
    let target = normalise_tag(to);
    if target.is_empty() || target == from {
        return RenameTagResult {
            tags: tags.clone(),
            colors: colors.clone(),
            renamed: 0,
            merged: false,
        };
    }
    let merged = tags.values().any(|list| list.iter().any(|t| t == &target));
    let mut next_tags = TagMap::new();
    let mut renamed = 0;
    for (&id, list) in tags {
        if !list.iter().any(|t| t == from) {
            next_tags.insert(id, list.clone());
            continue;
        }
        renamed += 1;
        let updated: BTreeSet<String> = list
            .iter()
            .map(|t| if t == from { target.clone() } else { t.clone() })
            .collect();
        next_tags.insert(id, updated.into_iter().collect());
    }
    let mut next_colors = colors.clone();
    if let Some(from_color) = next_colors.remove(from)
        && !next_colors.contains_key(&target)
    {
        next_colors.insert(target, from_color);
    }
    RenameTagResult {
        tags: next_tags,
        colors: next_colors,
        renamed,
        merged,
    }
}

/// Rebuilds a [`TagMap`] from untrusted JSON, dropping malformed entries.
pub fn clean_tag_map(raw: &Value) -> TagMap {
    let mut out = TagMap::new();
    let Some(obj) = raw.as_object() else {
        return out;
    };
    for (key, value) in obj {
        if !key.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let Ok(id) = key.parse::<i64>() else {
            continue;
        };
        let Some(arr) = value.as_array() else {
            continue;
        };
        let names: BTreeSet<String> = arr
            .iter()
            .filter_map(|v| v.as_str())
            .filter(|s| !s.is_empty() && normalise_tag(s) == *s)
            .map(str::to_owned)
            .collect();
        out.insert(id, names.into_iter().collect());
    }
    out
}

/// Rebuilds a [`TagColorMap`] from untrusted JSON, keeping only valid normalised entries.
pub fn clean_tag_colors(raw: &Value) -> TagColorMap {
    let mut out = TagColorMap::new();
    let Some(obj) = raw.as_object() else {
        return out;
    };
    for (tag, value) in obj {
        let Some(color) = value.as_str() else {
            continue;
        };
        if !tag.is_empty() && normalise_tag(tag) == *tag && is_tag_color_value(color) {
            out.insert(tag.clone(), color.to_owned());
        }
    }
    out
}

// ---------------------------------------------------------------------------
// JSON Export / Import
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TagsFileServer {
    pub id: i64,
    pub name: String,
    pub tags: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TagsFile {
    pub kind: String,
    pub exported_at: String,
    pub servers: Vec<TagsFileServer>,
    pub colors: TagColorMap,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedTagsFile {
    pub servers: Vec<(i64, Vec<String>)>,
    pub colors: TagColorMap,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TagsImportChange {
    pub id: i64,
    pub before: Vec<String>,
    pub after: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TagsImportPlan {
    pub tags: TagMap,
    pub colors: TagColorMap,
    pub changed: Vec<TagsImportChange>,
    pub missing: usize,
    pub new_tags: Vec<String>,
    pub colors_set: usize,
    pub colors_kept: usize,
}

/// Builds a deterministic [`TagsFile`] covering only servers in `servers`.
pub fn build_tags_file(
    tags: &TagMap,
    colors: &TagColorMap,
    servers: &[(i64, &str)],
    exported_at: Option<String>,
) -> TagsFile {
    let mut sorted = servers.to_vec();
    sorted.sort_by_key(|(id, _)| *id);
    let mut rows = Vec::new();
    let mut used = BTreeSet::new();
    for (id, name) in sorted {
        let own = tags_of(tags, id);
        if own.is_empty() {
            continue;
        }
        let mut own_sorted = own.to_vec();
        own_sorted.sort();
        for t in &own_sorted {
            used.insert(t.clone());
        }
        rows.push(TagsFileServer {
            id,
            name: name.to_owned(),
            tags: own_sorted,
        });
    }
    let mut out_colors = TagColorMap::new();
    for t in used {
        if let Some(c) = color_of(colors, &t) {
            out_colors.insert(t, c.to_owned());
        }
    }
    TagsFile {
        kind: TAGS_FILE_KIND.to_owned(),
        exported_at: exported_at.unwrap_or_else(utc_now_iso),
        servers: rows,
        colors: out_colors,
    }
}

/// Serialises a [`TagsFile`] to pretty JSON.
pub fn export_tags_json(
    tags: &TagMap,
    colors: &TagColorMap,
    servers: &[(i64, &str)],
) -> Result<String, String> {
    let file = build_tags_file(tags, colors, servers, None);
    serde_json::to_string_pretty(&file).map_err(|e| e.to_string())
}

/// Validates and parses a JSON string as a BLDesk tags file.
pub fn read_tags_json(json: &str) -> Result<ParsedTagsFile, String> {
    if json.len() > TAGS_FILE_MAX_BYTES {
        return Err("Tags file exceeds the 1 MiB size limit.".to_owned());
    }
    let value: Value = serde_json::from_str(json).map_err(|e| format!("Invalid JSON: {e}"))?;
    read_tags_file(&value)
}

/// Validates a parsed JSON value as a BLDesk tags file (all-or-nothing).
pub fn read_tags_file(raw: &Value) -> Result<ParsedTagsFile, String> {
    let Some(obj) = raw.as_object() else {
        return Err(format!(
            "This is not a BLDesk tags file. A tags file is a JSON object with \"kind\": \"{TAGS_FILE_KIND}\", as Export tags writes it."
        ));
    };
    if obj.get("kind").and_then(Value::as_str) != Some(TAGS_FILE_KIND) {
        return Err(format!(
            "This is not a BLDesk tags file: its \"kind\" is not \"{TAGS_FILE_KIND}\"."
        ));
    }
    let Some(servers_val) = obj.get("servers").and_then(Value::as_array) else {
        return Err("The file has no \"servers\" list.".to_owned());
    };

    let mut by_id: BTreeMap<i64, BTreeSet<String>> = BTreeMap::new();
    for (i, entry) in servers_val.iter().enumerate() {
        let where_label = format!("Server {} in the file", i + 1);
        let Some(eobj) = entry.as_object() else {
            return Err(format!(
                "{where_label} is not an object with an \"id\" and \"tags\"."
            ));
        };
        let Some(id) = eobj.get("id").and_then(Value::as_i64).filter(|&id| id >= 0) else {
            return Err(format!("{where_label} has no whole-number \"id\"."));
        };
        let Some(tags_arr) = eobj.get("tags").and_then(Value::as_array) else {
            return Err(format!("{where_label} (id {id}) has no \"tags\" list."));
        };
        let own = by_id.entry(id).or_default();
        for t in tags_arr {
            let Some(ts) = t.as_str() else {
                return Err(format!(
                    "{where_label} (id {id}) has a tag that is not text."
                ));
            };
            let name = normalise_tag(ts);
            if name.is_empty() {
                let problem = tag_name_problem(ts).unwrap_or_default();
                return Err(format!("{where_label} (id {id}): {problem}"));
            }
            own.insert(name);
        }
    }

    let servers: Vec<(i64, Vec<String>)> = by_id
        .into_iter()
        .filter(|(_, own)| !own.is_empty())
        .map(|(id, own)| (id, own.into_iter().collect()))
        .collect();
    let in_file: HashSet<&str> = servers
        .iter()
        .flat_map(|(_, tags)| tags.iter().map(String::as_str))
        .collect();

    let mut colors = TagColorMap::new();
    if let Some(raw_colors) = obj.get("colors") {
        let Some(cobj) = raw_colors.as_object() else {
            return Err("\"colors\" is not an object of tag name -> colour.".to_owned());
        };
        for (key, value) in cobj {
            let name = normalise_tag(key);
            let parsed = value.as_str().and_then(|s| {
                if is_tag_color_key(s) {
                    Some(s.to_owned())
                } else {
                    normalise_hex(s)
                }
            });
            let Some(color) = parsed else {
                return Err(format!(
                    "The colour for tag \"{key}\" is not one of the presets ({}) or a hex colour such as #1e90ff.",
                    TAG_COLOR_KEYS.join(", ")
                ));
            };
            if !name.is_empty() && in_file.contains(name.as_str()) {
                colors.insert(name, canonical_color(&color));
            }
        }
    }

    Ok(ParsedTagsFile { servers, colors })
}

/// Computes an additive merge plan for importing a parsed tags file.
pub fn plan_tags_import(
    current: &TagMap,
    current_colors: &TagColorMap,
    file: &ParsedTagsFile,
    live_ids: &HashSet<i64>,
) -> TagsImportPlan {
    let mut tags = current.clone();
    let mut changed = Vec::new();
    let mut touched = HashSet::new();
    let mut missing = 0;

    for (id, file_tags) in &file.servers {
        if !live_ids.contains(id) {
            missing += 1;
            continue;
        }
        for t in file_tags {
            touched.insert(t.as_str());
        }
        let before = tags_of(current, *id).to_vec();
        let after: BTreeSet<String> = before.iter().chain(file_tags.iter()).cloned().collect();
        if after.len() == before.len() {
            continue;
        }
        let after_vec: Vec<String> = after.into_iter().collect();
        tags.insert(*id, after_vec.clone());
        changed.push(TagsImportChange {
            id: *id,
            before,
            after: after_vec,
        });
    }

    let had: HashSet<&str> = current
        .values()
        .flat_map(|v| v.iter().map(String::as_str))
        .collect();
    let new_tags: BTreeSet<String> = changed
        .iter()
        .flat_map(|c| c.after.iter())
        .filter(|t| !had.contains(t.as_str()))
        .cloned()
        .collect();

    let mut colors = current_colors.clone();
    let mut colors_set = 0;
    let mut colors_kept = 0;
    for (tag, file_color) in &file.colors {
        if !touched.contains(tag.as_str()) {
            continue;
        }
        match color_of(&colors, tag) {
            None => {
                colors.insert(tag.clone(), file_color.clone());
                colors_set += 1;
            }
            Some(existing) if canonical_color(existing) != canonical_color(file_color) => {
                colors_kept += 1;
            }
            Some(_) => {}
        }
    }

    TagsImportPlan {
        tags,
        colors,
        changed,
        missing,
        new_tags: new_tags.into_iter().collect(),
        colors_set,
        colors_kept,
    }
}

// ---------------------------------------------------------------------------
// Tag search & filtering
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedTagSearch {
    pub plain: String,
    pub tag_prefixes: Vec<String>,
}

pub fn parse_tag_search(term: &str) -> ParsedTagSearch {
    let mut plain = Vec::new();
    let mut tag_prefixes = Vec::new();
    for tok in term.split_whitespace() {
        if let Some(rest) = tok.strip_prefix('@') {
            tag_prefixes.push(rest.to_ascii_lowercase());
        } else {
            plain.push(tok);
        }
    }
    ParsedTagSearch {
        plain: plain.join(" "),
        tag_prefixes,
    }
}

pub fn matches_tag_prefixes(own: &[String], prefixes: &[String]) -> bool {
    prefixes.iter().all(|p| {
        own.iter()
            .any(|t| t.to_ascii_lowercase().starts_with(p.as_str()))
    })
}

pub fn matches_tag_filter(own: &[String], selected: &[String], match_all: bool) -> bool {
    if selected.is_empty() {
        return true;
    }
    if match_all {
        selected.iter().all(|s| own.iter().any(|t| t == s))
    } else {
        selected.iter().any(|s| own.iter().any(|t| t == s))
    }
}

// ---------------------------------------------------------------------------
// Groups & target matching
// ---------------------------------------------------------------------------

/// Minimal server projection required for target matching and broadcast expansion.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TargetServer {
    pub id: i64,
    pub name: String,
    pub status: Option<String>,
    pub public_ipv4: Vec<String>,
    pub ipv4_addresses: Vec<String>,
}

impl TargetServer {
    pub fn new(id: i64, name: impl Into<String>) -> Self {
        Self {
            id,
            name: name.into(),
            status: Some("active".to_owned()),
            public_ipv4: Vec::new(),
            ipv4_addresses: Vec::new(),
        }
    }

    pub fn with_public_ip(mut self, ip: impl Into<String>) -> Self {
        let s = ip.into();
        self.public_ipv4.push(s.clone());
        self.ipv4_addresses.push(s);
        self
    }

    pub fn with_status(mut self, status: impl Into<String>) -> Self {
        self.status = Some(status.into());
        self
    }
}

/// Matched server paired with the pattern that selected it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TargetMatch {
    pub server: TargetServer,
    pub pattern: String,
}

/// Named server group saved locally per account.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerGroup {
    pub id: String,
    pub name: String,
    pub pattern: String,
    pub server_ids: Vec<i64>,
    pub created_at: String,
}

pub fn is_group_ref(token: &str) -> bool {
    let t = token.trim();
    t.starts_with('@') && t.len() > 1
}

/// Saved groups plus one synthesised group per tag that lacks a saved group of the same name.
pub fn effective_groups(groups: &[ServerGroup], tags: &TagMap) -> Vec<ServerGroup> {
    let have: HashSet<String> = groups.iter().map(|g| g.name.to_ascii_lowercase()).collect();
    let mut out = groups.to_vec();
    for tc in all_tags(tags) {
        if !have.contains(&tc.tag) {
            out.push(ServerGroup {
                id: format!("tag_{}", tc.tag),
                name: tc.tag,
                pattern: String::new(),
                server_ids: Vec::new(),
                created_at: String::new(),
            });
        }
    }
    out
}

pub fn find_group<'a>(groups: &'a [ServerGroup], reference: &str) -> Option<&'a ServerGroup> {
    let trimmed = reference.trim();
    let name = trimmed
        .strip_prefix('@')
        .unwrap_or(trimmed)
        .to_ascii_lowercase();
    groups.iter().find(|g| g.name.to_ascii_lowercase() == name)
}

/// Resolves a group to concrete servers (pinned ids, pattern matches, and matching tag).
pub fn resolve_group(
    group: &ServerGroup,
    servers: &[TargetServer],
    tags: &TagMap,
) -> Vec<TargetServer> {
    let mut ids: HashSet<i64> = group.server_ids.iter().copied().collect();
    if !group.pattern.trim().is_empty() {
        for m in match_servers(servers, &group.pattern).0 {
            ids.insert(m.server.id);
        }
    }
    let name = group.name.to_ascii_lowercase();
    for (&id, list) in tags {
        if list.iter().any(|t| t == &name) {
            ids.insert(id);
        }
    }
    servers
        .iter()
        .filter(|s| ids.contains(&s.id))
        .cloned()
        .collect()
}

/// Expands `@group`/`@tag` tokens into `#id` references, returning `(expanded, unknown_groups)`.
pub fn expand_group_refs(
    expression: &str,
    groups: &[ServerGroup],
    servers: &[TargetServer],
    tags: &TagMap,
) -> (String, Vec<String>) {
    let mut unknown = Vec::new();
    let all = effective_groups(groups, tags);
    let mut parts = Vec::new();
    for raw in expression.split(',') {
        let p = raw.trim();
        if p.is_empty() {
            continue;
        }
        if !is_group_ref(p) {
            parts.push(p.to_owned());
            continue;
        }
        let Some(g) = find_group(&all, p) else {
            unknown.push(p.to_owned());
            continue;
        };
        let members = resolve_group(g, servers, tags);
        for s in members {
            parts.push(format!("#{}", s.id));
        }
    }
    (parts.join(","), unknown)
}

/// Case-insensitive glob matcher supporting `*` and `?` without regex bloat.
pub fn glob_matches(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.to_ascii_lowercase().chars().collect();
    let t: Vec<char> = text.to_ascii_lowercase().chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let mut star_idx: Option<usize> = None;
    let mut match_idx = 0usize;
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star_idx = Some(pi);
            match_idx = ti;
            pi += 1;
        } else if let Some(si) = star_idx {
            pi = si + 1;
            match_idx += 1;
            ti = match_idx;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

/// Matches a comma-separated expression against servers (by `#id`/id, IPv4 prefix, glob, exact name, or name prefix).
/// Returns `(matches_in_server_order, unmatched_patterns)`.
pub fn match_servers(
    servers: &[TargetServer],
    expression: &str,
) -> (Vec<TargetMatch>, Vec<String>) {
    let mut seen = HashSet::new();
    let mut matches = Vec::new();
    let mut unmatched = Vec::new();
    let order: HashMap<i64, usize> = servers.iter().enumerate().map(|(i, s)| (s.id, i)).collect();

    for raw in expression.split(',') {
        let pattern = raw.trim();
        if pattern.is_empty() {
            continue;
        }
        let hits = match_one(servers, pattern);
        if hits.is_empty() {
            unmatched.push(pattern.to_owned());
        }
        for s in hits {
            if seen.insert(s.id) {
                matches.push(TargetMatch {
                    server: s.clone(),
                    pattern: pattern.to_owned(),
                });
            }
        }
    }
    matches.sort_by_key(|m| order.get(&m.server.id).copied().unwrap_or(usize::MAX));
    (matches, unmatched)
}

fn match_one<'a>(servers: &'a [TargetServer], pattern: &str) -> Vec<&'a TargetServer> {
    let p = pattern.to_ascii_lowercase();
    let digits_part = p.strip_prefix('#').unwrap_or(&p);
    if !digits_part.is_empty() && digits_part.bytes().all(|b| b.is_ascii_digit()) {
        if let Ok(id) = digits_part.parse::<i64>() {
            return servers.iter().filter(|s| s.id == id).collect();
        }
        return Vec::new();
    }
    if p.contains('.') && p.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        return servers
            .iter()
            .filter(|s| s.ipv4_addresses.iter().any(|ip| ip.starts_with(&p)))
            .collect();
    }
    if p.contains('*') || p.contains('?') {
        return servers
            .iter()
            .filter(|s| glob_matches(&p, &s.name))
            .collect();
    }
    let exact: Vec<&TargetServer> = servers
        .iter()
        .filter(|s| s.name.to_ascii_lowercase() == p)
        .collect();
    if !exact.is_empty() {
        return exact;
    }
    servers
        .iter()
        .filter(|s| s.name.to_ascii_lowercase().starts_with(&p))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalise_add_rename_merge_and_colour_tags() {
        assert_eq!(normalise_tag("  @WordPress "), "wordpress");
        assert_eq!(normalise_tag("my tag/x"), "mytagx");
        assert!(tag_name_problem("!!!").is_some());

        let mut tags = with_tag(&TagMap::new(), &[1], "wordpress", true);
        tags = with_tag(&tags, &[1, 2], "production", true);
        tags = with_tag(&tags, &[1], "WordPress", true);
        assert_eq!(tags_of(&tags, 1), &["production", "wordpress"]);

        let colors = auto_color_new_tags(&TagMap::new(), &tags, &TagColorMap::new());
        assert_eq!(color_of(&colors, "production"), Some("slate"));
        assert_eq!(color_of(&colors, "wordpress"), Some("blue"));

        let renamed = rename_tag(&tags, &colors, "production", "WORDPRESS");
        assert!(renamed.merged);
        assert_eq!(tags_of(&renamed.tags, 1), &["wordpress"]);
        assert_eq!(tags_of(&renamed.tags, 2), &["wordpress"]);
        assert_eq!(color_of(&renamed.colors, "wordpress"), Some("blue"));
    }

    #[test]
    fn prototype_like_names_are_ordinary_tags() {
        for name in ["constructor", "__proto__", "hasownproperty"] {
            let tags = with_tag(&TagMap::new(), &[1], name, true);
            let colors = auto_color_new_tags(&TagMap::new(), &tags, &TagColorMap::new());
            let json = export_tags_json(&tags, &colors, &[(1, "web-1")]).unwrap();
            let parsed = read_tags_json(&json).unwrap();
            assert_eq!(parsed.servers, vec![(1, vec![name.to_owned()])]);
            assert_eq!(color_of(&parsed.colors, name), Some("slate"));
        }
    }

    #[test]
    fn tags_file_export_import_and_validation() {
        let mut tags = TagMap::new();
        tags.insert(1, vec!["prod".into(), "web".into()]);
        tags.insert(99, vec!["gone".into()]);
        let mut colors = TagColorMap::new();
        colors.insert("prod".into(), "red".into());
        colors.insert("web".into(), "#1e90ff".into());
        let json = export_tags_json(&tags, &colors, &[(2, "web-2"), (1, "web-1")]).unwrap();
        let parsed = read_tags_json(&json).unwrap();
        assert_eq!(parsed.servers, vec![(1, vec!["prod".into(), "web".into()])]);
        assert!(read_tags_json("{\"kind\":\"wrong\",\"servers\":[]}").is_err());

        let live: HashSet<i64> = [1, 2].into_iter().collect();
        let mut current = TagMap::new();
        current.insert(1, vec!["prod".into()]);
        let plan = plan_tags_import(&current, &TagColorMap::new(), &parsed, &live);
        assert_eq!(plan.changed.len(), 1);
        assert_eq!(plan.new_tags, vec!["web"]);
        assert_eq!(plan.colors_set, 2);
    }

    #[test]
    fn namespace_separation_plain_vs_at_groups() {
        let fleet = vec![
            TargetServer::new(1, "web").with_public_ip("203.0.113.1"),
            TargetServer::new(2, "api-1"),
            TargetServer::new(3, "db-1"),
            TargetServer::new(4, "@web"),
        ];
        let mut tags = TagMap::new();
        tags.insert(2, vec!["web".into()]);
        tags.insert(3, vec!["web".into()]);

        let (m, _) = match_servers(&fleet, "web");
        assert_eq!(m.iter().map(|x| x.server.id).collect::<Vec<_>>(), vec![1]);

        let (expanded, unknown) = expand_group_refs("@web,@missing", &[], &fleet, &tags);
        assert_eq!(expanded, "#2,#3");
        assert_eq!(unknown, vec!["@missing"]);
        let (gm, _) = match_servers(&fleet, &expanded);
        assert_eq!(
            gm.iter().map(|x| x.server.id).collect::<Vec<_>>(),
            vec![2, 3]
        );
    }
}
