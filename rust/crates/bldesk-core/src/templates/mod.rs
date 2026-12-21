//! Server templates: YAML parse/format, variable substitution, capture from server,
//! built-in starter library, and 15-minute follow-up firewall job state machine
//! (port of BLDesk's `src/shared/templates.ts`, `src/renderer/src/lib/serverTemplates.ts`,
//! `starterTemplates.ts`, and `templateJobs.ts`).

pub mod jobs;
pub mod starters;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::history::{ensure_owner_dir, utc_now_iso, write_owner_file_atomic};

/// Template schema kind tag.
pub const TEMPLATE_KIND: &str = "bldesk/server-template@1";

/// Template bundle schema kind tag.
pub const TEMPLATE_BUNDLE_KIND: &str = "bldesk/template-bundle@1";

/// Maximum template YAML document size (256 KiB).
pub const MAX_TEMPLATE_BYTES: usize = 256 * 1024;

/// Variables filled automatically when applying a template.
pub const BUILTIN_VARIABLES: &[&str] = &["hostname", "region", "image", "size"];

/// Firewall rule stored inside a template spec.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TemplateFirewallRule {
    pub action: String,
    pub protocol: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub destination_ports: Option<Vec<String>>,
    #[serde(default)]
    pub source_addresses: Vec<String>,
    #[serde(default)]
    pub destination_addresses: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

/// Promptable variable declared by a template.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TemplateVariable {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub secret: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub required: bool,
}

fn is_false(b: &bool) -> bool {
    !*b
}

/// Optional size/backup add-ons captured in a template.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TemplateSizeOptions {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memory: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub disk: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ipv4_addresses: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub daily_backups: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub weekly_backups: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub monthly_backups: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub offsite_backups: Option<bool>,
}

/// Whole-server specification stored inside a template.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerTemplateSpec {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub region: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub options: Option<TemplateSizeOptions>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ssh_keys: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vpc: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub firewall_rules: Option<Vec<TemplateFirewallRule>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tags: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cloud_init: Option<String>,
}

/// Origin metadata when a template was captured from an existing server.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TemplateSource {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub server_id: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub server_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub captured_at: Option<String>,
}

/// A BLDesk server template document.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerTemplate {
    pub kind: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub labels: Option<Vec<String>>,
    pub created_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<TemplateSource>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub variables: Option<Vec<TemplateVariable>>,
    #[serde(default)]
    pub spec: ServerTemplateSpec,
}

/// Minimal live-server snapshot used by [`template_from_server`].
#[derive(Clone, Debug, Default)]
pub struct ServerCaptureInput {
    pub id: i64,
    pub name: String,
    pub region_slug: Option<String>,
    pub region_name: Option<String>,
    pub size_slug: Option<String>,
    pub image_slug: Option<String>,
    pub memory: Option<u64>,
    pub disk: Option<u64>,
    pub public_ipv4_count: u32,
    pub options: Option<TemplateSizeOptions>,
    pub firewall_rules: Option<Vec<TemplateFirewallRule>>,
    pub user_data: Option<String>,
    pub vpc_name: Option<String>,
    pub ssh_key_names: Vec<String>,
    pub tags: Vec<String>,
}

/// Prefill payload produced when applying a template to Create Server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreateServerPrefill {
    pub hostname: String,
    pub region: Option<String>,
    pub size_slug: Option<String>,
    pub image_slug: Option<String>,
    pub options: Option<TemplateSizeOptions>,
    pub vpc_name: Option<String>,
    pub ssh_key_names: Option<Vec<String>>,
    pub firewall_rules: Vec<TemplateFirewallRule>,
    pub tags: Vec<String>,
    pub cloud_init: Option<String>,
}

/// Computes a safe filename slug from a template name.
pub fn template_slug(value: &str) -> Result<String, String> {
    let mut slug = String::new();
    let mut prev_dash = false;
    for ch in value.trim().to_ascii_lowercase().chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch);
            prev_dash = false;
        } else if !slug.is_empty() && !prev_dash {
            slug.push('-');
            prev_dash = true;
        }
    }
    let slug = slug.trim_matches('-').to_owned();
    let slug = if slug.len() > 80 {
        slug[..80].trim_end_matches('-').to_owned()
    } else {
        slug
    };
    if slug.is_empty() {
        return Err("Template name must contain a letter or number.".to_owned());
    }
    Ok(slug)
}

/// Extracts every non-builtin `{{variable}}` in order of first appearance.
pub fn extract_variables(text: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find("{{") {
        let after = &rest[start + 2..];
        let Some(end) = after.find("}}") else {
            break;
        };
        let raw = after[..end].trim();
        if is_valid_var_name(raw)
            && !BUILTIN_VARIABLES.contains(&raw)
            && seen.insert(raw.to_owned())
        {
            out.push(raw.to_owned());
        }
        rest = &after[end + 2..];
    }
    out
}

/// Returns declared variables plus any undeclared `{{name}}` found in `cloud_init`.
pub fn template_variables(template: &ServerTemplate) -> Vec<TemplateVariable> {
    let mut out = template.variables.clone().unwrap_or_default();
    let mut seen: HashSet<String> = out.iter().map(|v| v.name.clone()).collect();
    if let Some(cloud_init) = &template.spec.cloud_init {
        for name in extract_variables(cloud_init) {
            if seen.insert(name.clone()) {
                out.push(TemplateVariable {
                    name,
                    label: None,
                    description: None,
                    default: None,
                    secret: false,
                    required: true,
                });
            }
        }
    }
    out
}

/// Substitutes `{{name}}` placeholders; missing or empty values return an error.
pub fn render_cloud_init(text: &str, values: &HashMap<String, String>) -> Result<String, String> {
    let mut out = String::with_capacity(text.len());
    let mut missing = Vec::new();
    let mut seen_missing = HashSet::new();
    let mut rest = text;

    while let Some(start) = rest.find("{{") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let Some(end) = after.find("}}") else {
            out.push_str("{{");
            rest = after;
            continue;
        };
        let name = after[..end].trim();
        if is_valid_var_name(name) {
            match values.get(name) {
                Some(v) if !v.is_empty() => out.push_str(v),
                _ => {
                    if seen_missing.insert(name.to_owned()) {
                        missing.push(format!("{{{{{name}}}}}"));
                    }
                }
            }
        } else {
            out.push_str(&rest[start..start + 2 + end + 2]);
        }
        rest = &after[end + 2..];
    }
    out.push_str(rest);

    if !missing.is_empty() {
        let noun = if missing.len() == 1 {
            "value"
        } else {
            "values"
        };
        return Err(format!("Missing {noun} for {}", missing.join(", ")));
    }
    Ok(out)
}

fn is_valid_var_name(s: &str) -> bool {
    let bytes = s.as_bytes();
    !bytes.is_empty()
        && (bytes[0].is_ascii_alphabetic() || bytes[0] == b'_')
        && bytes
            .iter()
            .all(|&b| b.is_ascii_alphanumeric() || b == b'_')
}

fn assert_size(doc: &str) -> Result<String, String> {
    let normalised = if doc.ends_with('\n') {
        doc.to_owned()
    } else {
        format!("{doc}\n")
    };
    if normalised.len() > MAX_TEMPLATE_BYTES {
        return Err(format!(
            "Template is {} bytes; the maximum is {MAX_TEMPLATE_BYTES} (256 KiB).",
            normalised.len()
        ));
    }
    Ok(normalised)
}

/// Strips defaults from secret variables so secrets are never persisted in YAML.
fn strip_secret_defaults(template: &ServerTemplate) -> ServerTemplate {
    let mut safe = template.clone();
    safe.kind = TEMPLATE_KIND.to_owned();
    if let Some(vars) = &mut safe.variables {
        for v in vars {
            if v.secret {
                v.default = None;
            }
        }
    }
    safe
}

/// Serialises a template to YAML, stripping secret defaults and enforcing the 256 KiB limit.
pub fn template_to_yaml(template: &ServerTemplate) -> Result<String, String> {
    let safe = strip_secret_defaults(template);
    let yaml = serde_yaml_rust2::to_string(&safe).map_err(|e| format!("YAML encode error: {e}"))?;
    assert_size(&yaml)
}

/// Parses a template YAML document (current schema or legacy `name` + `user_data` form).
pub fn template_from_yaml(document: &str) -> Result<ServerTemplate, String> {
    let doc = assert_size(document)?;
    let value: Value =
        serde_yaml_rust2::from_str(&doc).map_err(|e| format!("Invalid template YAML: {e}"))?;
    template_from_value(&value)
}

fn template_from_value(value: &Value) -> Result<ServerTemplate, String> {
    let Some(obj) = value.as_object() else {
        return Err("Not a template document.".to_owned());
    };
    let kind = obj.get("kind").and_then(Value::as_str);
    if kind == Some(TEMPLATE_KIND) {
        let name = obj
            .get("name")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| "Template needs a name.".to_owned())?;
        // Validate sshKeys if present.
        if let Some(spec_obj) = obj.get("spec").and_then(Value::as_object)
            && let Some(keys) = spec_obj.get("sshKeys")
            && !keys.is_null()
        {
            let arr = keys
                .as_array()
                .ok_or_else(|| "sshKeys must be a list of key names.".to_owned())?;
            if arr.iter().any(|k| !k.is_string()) {
                return Err("sshKeys must be a list of key names.".to_owned());
            }
        }
        let mut t: ServerTemplate =
            serde_json::from_value(value.clone()).map_err(|e| format!("Invalid template: {e}"))?;
        t.name = name.to_owned();
        return Ok(t);
    }
    // Legacy first-cut document: `name` + `user_data`.
    if let (Some(name), Some(user_data)) = (
        obj.get("name").and_then(Value::as_str),
        obj.get("user_data").and_then(Value::as_str),
    ) {
        return Ok(ServerTemplate {
            kind: TEMPLATE_KIND.to_owned(),
            name: name.to_owned(),
            description: obj
                .get("description")
                .and_then(Value::as_str)
                .map(str::to_owned),
            labels: None,
            created_at: obj
                .get("created_at")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .unwrap_or_else(utc_now_iso),
            updated_at: None,
            source: None,
            variables: None,
            spec: ServerTemplateSpec {
                image: obj
                    .get("source")
                    .and_then(Value::as_object)
                    .and_then(|s| s.get("image_slug"))
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                cloud_init: Some(user_data.to_owned()),
                ..Default::default()
            },
        });
    }
    Err(format!(
        "Not a BLDesk template: expected kind \"{TEMPLATE_KIND}\" (or a name + user_data document)."
    ))
}

/// Exports one or more templates as a single YAML bundle.
pub fn bundle_to_yaml(templates: &[ServerTemplate]) -> Result<String, String> {
    #[derive(Serialize)]
    struct Bundle {
        kind: &'static str,
        exported_at: String,
        templates: Vec<ServerTemplate>,
    }
    let bundle = Bundle {
        kind: TEMPLATE_BUNDLE_KIND,
        exported_at: utc_now_iso(),
        templates: templates.iter().map(strip_secret_defaults).collect(),
    };
    serde_yaml_rust2::to_string(&bundle).map_err(|e| format!("YAML bundle error: {e}"))
}

/// Imports a template bundle, single template YAML, or raw `#cloud-config` / `#!` script.
pub fn templates_from_import(
    text: &str,
    fallback_name: &str,
) -> Result<Vec<ServerTemplate>, String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err("Nothing to import.".to_owned());
    }
    if let Ok(value) = serde_yaml_rust2::from_str::<Value>(trimmed)
        && let Some(obj) = value.as_object()
    {
        if obj.get("kind").and_then(Value::as_str) == Some(TEMPLATE_BUNDLE_KIND)
            && let Some(arr) = obj.get("templates").and_then(Value::as_array)
        {
            let mut out = Vec::with_capacity(arr.len());
            for (i, item) in arr.iter().enumerate() {
                match template_from_value(item) {
                    Ok(t) => out.push(t),
                    Err(e) => {
                        let label = item
                            .as_object()
                            .and_then(|o| o.get("name"))
                            .and_then(Value::as_str)
                            .filter(|s| !s.is_empty())
                            .map(|s| format!("“{s}”"))
                            .unwrap_or_else(|| format!("Template {}", i + 1));
                        return Err(format!("{label}: {e}"));
                    }
                }
            }
            return Ok(out);
        }
        if obj.get("kind").and_then(Value::as_str) == Some(TEMPLATE_KIND)
            || (obj.get("name").is_some() && obj.get("user_data").is_some())
        {
            return Ok(vec![template_from_value(&value)?]);
        }
    }
    if trimmed.starts_with("#cloud-config") || trimmed.starts_with("#!") {
        return Ok(vec![ServerTemplate {
            kind: TEMPLATE_KIND.to_owned(),
            name: fallback_name.to_owned(),
            description: None,
            labels: None,
            created_at: utc_now_iso(),
            updated_at: None,
            source: None,
            variables: None,
            spec: ServerTemplateSpec {
                cloud_init: Some(trimmed.to_owned()),
                ..Default::default()
            },
        }]);
    }
    Err("Not a template, a template bundle, or cloud-init (expected \"#cloud-config\").".to_owned())
}

/// Captures a [`ServerTemplate`] from a live server snapshot.
pub fn template_from_server(input: &ServerCaptureInput) -> ServerTemplate {
    let now = utc_now_iso();
    let mut opts = input.options.clone().unwrap_or_default();
    if opts.memory.is_none() {
        opts.memory = input.memory;
    }
    if opts.disk.is_none() {
        opts.disk = input.disk;
    }
    if opts.ipv4_addresses.is_none() {
        opts.ipv4_addresses = Some(input.public_ipv4_count.max(1));
    }
    ServerTemplate {
        kind: TEMPLATE_KIND.to_owned(),
        name: format!("{} template", input.name),
        description: Some(format!(
            "Captured from {} (#{}) — {} in {}.",
            input.name,
            input.id,
            input.size_slug.as_deref().unwrap_or("plan"),
            input
                .region_name
                .as_deref()
                .or(input.region_slug.as_deref())
                .unwrap_or("region")
        )),
        labels: None,
        created_at: now.clone(),
        updated_at: None,
        source: Some(TemplateSource {
            server_id: Some(input.id),
            server_name: Some(input.name.clone()),
            captured_at: Some(now),
        }),
        variables: None,
        spec: ServerTemplateSpec {
            region: input.region_slug.clone(),
            size: input.size_slug.clone(),
            image: input.image_slug.clone(),
            options: Some(opts),
            ssh_keys: (!input.ssh_key_names.is_empty()).then(|| input.ssh_key_names.clone()),
            vpc: input.vpc_name.clone(),
            firewall_rules: input
                .firewall_rules
                .as_ref()
                .filter(|r| !r.is_empty())
                .cloned(),
            tags: (!input.tags.is_empty()).then(|| input.tags.clone()),
            cloud_init: input
                .user_data
                .as_deref()
                .filter(|u| !u.trim().is_empty())
                .map(str::to_owned),
        },
    }
}

/// Renders firewall rules with variable substitution, dropping IPv6 addresses (firewall is IPv4-only).
pub fn render_rules(
    rules: &[TemplateFirewallRule],
    values: &HashMap<String, String>,
) -> Result<Vec<TemplateFirewallRule>, String> {
    let mut out = Vec::new();
    for rule in rules {
        let mut srcs = Vec::new();
        for s in &rule.source_addresses {
            let rendered = render_cloud_init(s, values)?;
            if !rendered.contains(':') {
                srcs.push(rendered);
            }
        }
        let mut dsts = Vec::new();
        for d in &rule.destination_addresses {
            let rendered = render_cloud_init(d, values)?;
            if !rendered.contains(':') {
                dsts.push(rendered);
            }
        }
        if !rule.source_addresses.is_empty() && srcs.is_empty() {
            continue;
        }
        if !rule.destination_addresses.is_empty() && dsts.is_empty() {
            continue;
        }
        let ports = match &rule.destination_ports {
            Some(list) => {
                let mut rendered_ports = Vec::with_capacity(list.len());
                for p in list {
                    rendered_ports.push(render_cloud_init(p, values)?);
                }
                Some(rendered_ports)
            }
            None => None,
        };
        let description = match &rule.description {
            Some(d) => Some(render_cloud_init(d, values)?),
            None => None,
        };
        out.push(TemplateFirewallRule {
            action: rule.action.clone(),
            protocol: rule.protocol.clone(),
            destination_ports: ports,
            source_addresses: srcs,
            destination_addresses: dsts,
            description,
        });
    }
    Ok(out)
}

/// Builds a [`CreateServerPrefill`] with built-in and user variable substitutions applied.
pub fn prefill_from_template(
    template: &ServerTemplate,
    hostname: &str,
    values: &HashMap<String, String>,
) -> Result<CreateServerPrefill, String> {
    let mut all = values.clone();
    all.insert("hostname".to_owned(), hostname.to_owned());
    all.insert(
        "region".to_owned(),
        template.spec.region.clone().unwrap_or_default(),
    );
    all.insert(
        "image".to_owned(),
        template.spec.image.clone().unwrap_or_default(),
    );
    all.insert(
        "size".to_owned(),
        template.spec.size.clone().unwrap_or_default(),
    );
    let cloud_init = match &template.spec.cloud_init {
        Some(text) => Some(render_cloud_init(text, &all)?),
        None => None,
    };
    let firewall_rules = match &template.spec.firewall_rules {
        Some(rules) => render_rules(rules, &all)?,
        None => Vec::new(),
    };
    Ok(CreateServerPrefill {
        hostname: hostname.to_owned(),
        region: template.spec.region.clone(),
        size_slug: template.spec.size.clone(),
        image_slug: template.spec.image.clone(),
        options: template.spec.options.clone(),
        vpc_name: template.spec.vpc.clone(),
        ssh_key_names: template.spec.ssh_keys.clone(),
        firewall_rules,
        tags: template.spec.tags.clone().unwrap_or_default(),
        cloud_init,
    })
}

/// One-line summary of what a template sets.
pub fn describe_template(t: &ServerTemplate) -> String {
    let mut parts = Vec::new();
    if let Some(s) = &t.spec.size {
        parts.push(s.clone());
    }
    if let Some(img) = &t.spec.image {
        parts.push(img.clone());
    }
    if let Some(reg) = &t.spec.region {
        parts.push(reg.clone());
    }
    if let Some(vpc) = &t.spec.vpc {
        parts.push(format!("VPC {vpc}"));
    }
    if let Some(rules) = &t.spec.firewall_rules
        && !rules.is_empty()
    {
        parts.push(format!(
            "{} firewall rule{}",
            rules.len(),
            if rules.len() == 1 { "" } else { "s" }
        ));
    }
    if t.spec.cloud_init.is_some() {
        parts.push("cloud-init".to_owned());
    }
    let var_count = template_variables(t).len();
    if var_count > 0 {
        parts.push(format!(
            "{var_count} variable{}",
            if var_count == 1 { "" } else { "s" }
        ));
    }
    if parts.is_empty() {
        "empty template".to_owned()
    } else {
        parts.join(" · ")
    }
}

/// Saves a template YAML file atomically inside `<dir>/templates/<slug>.yaml`.
pub fn save_template_to_dir(dir: &Path, template: &ServerTemplate) -> Result<String, String> {
    let slug = template_slug(&template.name)?;
    let tdir = dir.join("templates");
    ensure_owner_dir(&tdir).map_err(|e| e.to_string())?;
    let yaml = template_to_yaml(template)?;
    let path = tdir.join(format!("{slug}.yaml"));
    write_owner_file_atomic(&path, yaml.as_bytes()).map_err(|e| e.to_string())?;
    Ok(slug)
}

/// Loads all saved templates from `<dir>/templates/*.yaml`.
pub fn load_templates_from_dir(dir: &Path) -> BTreeMap<String, Result<ServerTemplate, String>> {
    let tdir = dir.join("templates");
    let mut out = BTreeMap::new();
    let Ok(entries) = fs::read_dir(tdir) else {
        return out;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("yaml") {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let res = fs::read_to_string(&path)
            .map_err(|e| e.to_string())
            .and_then(|raw| template_from_yaml(&raw));
        out.insert(stem.to_owned(), res);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn yaml_round_trip_strips_secret_defaults_and_migrates_legacy() {
        let t = ServerTemplate {
            kind: TEMPLATE_KIND.into(),
            name: "App Server".into(),
            description: Some("Web + DB".into()),
            labels: Some(vec!["web".into()]),
            created_at: "2026-12-01T00:00:00.000Z".into(),
            updated_at: None,
            source: None,
            variables: Some(vec![TemplateVariable {
                name: "db_password".into(),
                label: Some("DB Password".into()),
                description: None,
                default: Some("must-not-be-saved".into()),
                secret: true,
                required: true,
            }]),
            spec: ServerTemplateSpec {
                region: Some("syd".into()),
                size: Some("std-2vcpu".into()),
                image: Some("ubuntu-24.04".into()),
                cloud_init: Some(
                    "#cloud-config\nhostname: {{hostname}}\npass: {{db_password}}\n".into(),
                ),
                ..Default::default()
            },
        };
        let yaml = template_to_yaml(&t).unwrap();
        assert!(!yaml.contains("must-not-be-saved"));
        let parsed = template_from_yaml(&yaml).unwrap();
        assert_eq!(parsed.name, "App Server");
        assert!(parsed.variables.unwrap()[0].default.is_none());

        let legacy = "name: Old Snippet\nuser_data: |\n  #cloud-config\n  packages: [curl]\n";
        let migrated = template_from_yaml(legacy).unwrap();
        assert_eq!(migrated.kind, TEMPLATE_KIND);
        assert!(
            migrated
                .spec
                .cloud_init
                .unwrap()
                .contains("packages: [curl]")
        );
    }

    #[test]
    fn variable_extraction_and_substitution() {
        let text = "host={{hostname}} port={{ssh_port}} cidr={{admin_cidr}} port2={{ssh_port}}";
        assert_eq!(extract_variables(text), vec!["ssh_port", "admin_cidr"]);
        let mut vals = HashMap::new();
        vals.insert("hostname".into(), "web-1".into());
        vals.insert("ssh_port".into(), "2222".into());
        assert!(render_cloud_init(text, &vals).is_err());
        vals.insert("admin_cidr".into(), "10.0.0.0/8".into());
        assert_eq!(
            render_cloud_init(text, &vals).unwrap(),
            "host=web-1 port=2222 cidr=10.0.0.0/8 port2=2222"
        );
    }

    #[test]
    fn capture_from_server_and_bundle_import() {
        let captured = template_from_server(&ServerCaptureInput {
            id: 42,
            name: "prod-1".into(),
            region_slug: Some("syd".into()),
            size_slug: Some("std-2vcpu".into()),
            image_slug: Some("ubuntu-24.04".into()),
            public_ipv4_count: 1,
            tags: vec!["prod".into()],
            user_data: Some("#cloud-config\n".into()),
            ..Default::default()
        });
        assert_eq!(captured.name, "prod-1 template");
        let bundle = bundle_to_yaml(&[captured]).unwrap();
        let imported = templates_from_import(&bundle, "fallback").unwrap();
        assert_eq!(imported.len(), 1);
        assert_eq!(imported[0].spec.region.as_deref(), Some("syd"));

        let raw = templates_from_import("#cloud-config\npackages: [vim]\n", "My Cloud").unwrap();
        assert_eq!(raw[0].name, "My Cloud");
    }

    #[test]
    fn starters_library_has_all_8_templates_and_all_end_with_drop_all() {
        let all = starters::starter_templates();
        assert_eq!(all.len(), 8);
        for st in &all {
            let rules = st
                .template
                .spec
                .firewall_rules
                .as_ref()
                .expect("starter has firewall rules");
            let last = rules.last().unwrap();
            assert_eq!(
                last.action, "drop",
                "starter {} must end with explicit drop",
                st.slug
            );
            assert_eq!(last.protocol, "all");
            // Ensure every starter serializes cleanly to YAML.
            assert!(template_to_yaml(&st.template).is_ok());
        }
    }
}
