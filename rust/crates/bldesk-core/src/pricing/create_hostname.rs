//! What the Add a Cloud Server form does with its hostname field.
//!
//! `CreateServerRequest.name` is optional in `openapi.json`: a blank field sends no `name`
//! at all, not an empty string.

use serde::{Deserialize, Serialize};

/// What the History entry calls a server that has no hostname yet.
pub const BLANK_HOSTNAME_TARGET: &str = "New server";

/// The server BinaryLane returned for a create.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreatedServer {
    pub id: Option<i64>,
    pub name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostnameChange {
    pub label: String,
    pub to: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreatedServerTarget {
    pub kind: String,
    pub id: i64,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostnameFields {
    /// Trimmed hostname; empty when blank or whitespace-only.
    pub name: String,
    pub blank: bool,
    /// `Some(name)` when provided, `None` when omitted from `CreateServerRequest`.
    pub request_name: Option<String>,
    /// The server's name in the History entry.
    pub history_target: String,
    /// Rows telling the History entry reader that hostname was left blank.
    pub changes: Vec<HostnameChange>,
}

pub fn hostname_fields(raw: &str) -> HostnameFields {
    let name = raw.trim().to_string();
    let blank = name.is_empty();
    HostnameFields {
        request_name: if blank { None } else { Some(name.clone()) },
        history_target: if blank {
            BLANK_HOSTNAME_TARGET.to_string()
        } else {
            name.clone()
        },
        changes: if blank {
            vec![HostnameChange {
                label: "Hostname".to_string(),
                to: "left blank, so BinaryLane names the server".to_string(),
            }]
        } else {
            Vec::new()
        },
        name,
        blank,
    }
}

/// The cloud-init text to send, or `None` when it should be omitted.
pub fn cloud_init_to_send(
    image_accepts: bool,
    enabled: bool,
    text: &str,
) -> Option<&str> {
    if image_accepts && enabled && !text.trim().is_empty() {
        Some(text)
    } else {
        None
    }
}

/// The History entry's detail once BinaryLane has accepted the create.
pub fn created_detail(host: &HostnameFields, created: Option<&CreatedServer>) -> String {
    let Some(id) = created.and_then(|c| c.id) else {
        return "BinaryLane accepted the request.".to_string();
    };
    let named = match (host.blank, created.and_then(|c| c.name.as_deref())) {
        (true, Some(name)) if !name.is_empty() => format!(" ({name})"),
        _ => String::new(),
    };
    format!("BinaryLane accepted the request; server #{id}{named} is being built.")
}

/// The History entry's target once the server exists, for a blank hostname.
pub fn created_target(
    host: &HostnameFields,
    created: Option<&CreatedServer>,
) -> Option<CreatedServerTarget> {
    if !host.blank {
        return None;
    }
    let id = created.and_then(|c| c.id)?;
    let name = created
        .and_then(|c| c.name.as_deref())
        .filter(|n| !n.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| format!("#{id}"));
    Some(CreatedServerTarget {
        kind: "server".to_string(),
        id,
        name,
    })
}

/// The name handed to `on_created`: typed hostname, else returned name, else `#id`, else placeholder.
pub fn created_name(host: &HostnameFields, created: Option<&CreatedServer>) -> String {
    if !host.name.is_empty() {
        return host.name.clone();
    }
    if let Some(name) = created
        .and_then(|c| c.name.as_deref())
        .filter(|n| !n.is_empty())
    {
        return name.to_string();
    }
    if let Some(id) = created.and_then(|c| c.id) {
        return format!("#{id}");
    }
    BLANK_HOSTNAME_TARGET.to_string()
}
