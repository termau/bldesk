//! Backup/image import validation, URL canonicalisation, planning, and submission semantics.

use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::backups::slots::{
    BackupRetention, BackupSlot, ExistingBackup, available_backup_slots, free_backup_slots,
    parse_iso8601_ms, replaceable_backups,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ImportStrategy {
    None,
    Oldest,
    Newest,
    Specified,
}

impl ImportStrategy {
    pub fn label(self) -> &'static str {
        match self {
            ImportStrategy::None => "Use a free slot only",
            ImportStrategy::Oldest => "Replace oldest if full",
            ImportStrategy::Newest => "Replace newest if full",
            ImportStrategy::Specified => "Replace a specific image",
        }
    }
}

pub const IMPORT_TEMPORARY_TERMS: &str =
    "Temporary images are kept for up to 48 hours, or up to seven days for an uploaded .iso image.";

pub const IMPORT_UNKNOWN_OUTCOME: &str = "No usable response was received from BinaryLane. The import may or may not have started. Check Backups and server actions before trying again.";

pub const IMPORT_NO_ACTION: &str = "BinaryLane accepted the import request but returned no action to follow. Check Backups and server actions before trying again.";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportDraft {
    pub url: String,
    pub label: String,
    pub slot: BackupSlot,
    pub strategy: ImportStrategy,
    pub replacement_id: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UploadImageBody {
    pub url: String,
    pub replacement_strategy: ImportStrategy,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub backup_type: Option<BackupSlot>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub backup_id_to_replace: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportPlan {
    pub body: UploadImageBody,
    pub replaced: Option<ExistingBackup>,
}

/// Canonicalised HTTP/HTTPS URL components.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedImportUrl {
    pub href: String,
    pub origin_and_path: String,
}

/// Strict HTTP/HTTPS URL parser matching WHATWG `new URL()` canonicalisation used by BLDesk.
pub fn import_source(value: &str) -> Result<ParsedImportUrl, String> {
    let err = || "Enter a valid HTTP or HTTPS image URL.".to_string();
    let trimmed = value.trim();
    let (scheme_raw, rest) = trimmed.split_once("://").ok_or_else(err)?;
    let scheme = scheme_raw.to_ascii_lowercase();
    if scheme != "http" && scheme != "https" {
        return Err(err());
    }
    // Split authority from path/query/fragment.
    let auth_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..auth_end];
    let tail = &rest[auth_end..];
    if authority.is_empty() {
        return Err(err());
    }
    let (userinfo, hostport) = match authority.rsplit_once('@') {
        Some((ui, hp)) => (Some(ui), hp),
        None => (None, authority),
    };
    if hostport.is_empty() {
        return Err(err());
    }
    let (host_raw, port_raw) = if hostport.starts_with('[') {
        let end = hostport.find(']').ok_or_else(err)?;
        let h = &hostport[..=end];
        let after = &hostport[end + 1..];
        if after.is_empty() {
            (h, None)
        } else if let Some(p) = after.strip_prefix(':') {
            (h, Some(p))
        } else {
            return Err(err());
        }
    } else if let Some((h, p)) = hostport.rsplit_once(':') {
        (h, Some(p))
    } else {
        (hostport, None)
    };
    if host_raw.is_empty() {
        return Err(err());
    }
    let host = host_raw.to_ascii_lowercase();
    let default_port = if scheme == "https" { "443" } else { "80" };
    let port_suffix = match port_raw {
        None | Some("") => String::new(),
        Some(p) => {
            if !p.bytes().all(|b| b.is_ascii_digit()) {
                return Err(err());
            }
            if p.parse::<u16>().is_err() {
                return Err(err());
            }
            if p == default_port {
                String::new()
            } else {
                format!(":{p}")
            }
        }
    };
    let origin = format!("{scheme}://{host}{port_suffix}");

    // Split tail into path, query, fragment preserving delimiters.
    let (path_and_query, fragment) = match tail.find('#') {
        Some(idx) => (&tail[..idx], Some(&tail[idx..])),
        None => (tail, None),
    };
    let (path_raw, query) = match path_and_query.find('?') {
        Some(idx) => (&path_and_query[..idx], Some(&path_and_query[idx..])),
        None => (path_and_query, None),
    };
    let path = if path_raw.is_empty() {
        "/".to_string()
    } else {
        percent_encode_spaces(path_raw)
    };
    let origin_and_path = format!("{origin}{path}");
    let ui_prefix = userinfo.map(|u| format!("{u}@")).unwrap_or_default();
    let q_str = query.map(percent_encode_spaces).unwrap_or_default();
    let f_str = fragment.map(percent_encode_spaces).unwrap_or_default();
    let href = format!("{scheme}://{ui_prefix}{host}{port_suffix}{path}{q_str}{f_str}");

    Ok(ParsedImportUrl {
        href,
        origin_and_path,
    })
}

fn percent_encode_spaces(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        if ch == ' ' {
            out.push_str("%20");
        } else {
            out.push(ch);
        }
    }
    out
}

/// Omit access details (userinfo, query, fragment) from the displayed source row.
pub fn import_source_summary(value: &str) -> Result<String, String> {
    let url = import_source(value)?;
    if url.href != url.origin_and_path {
        Ok(format!("{} (access details omitted)", url.origin_and_path))
    } else {
        Ok(url.origin_and_path)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImportSubmission<T> {
    Queued {
        action: T,
    },
    Unknown {
        detail: String,
    },
    Failed {
        message: String,
        status: Option<u16>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImportUploadError {
    /// Network / transport / JSON decode error where server execution is ambiguous.
    TransportOrParse(String),
    /// HTTP error returned by BinaryLane.
    Http { status: u16, message: String },
}

/// Interpret the result of a single import POST. Never retries.
pub fn classify_import_submission<T>(
    result: Result<Option<(T, Option<i64>)>, ImportUploadError>,
) -> ImportSubmission<T> {
    match result {
        Ok(Some((action, Some(id)))) if id > 0 => ImportSubmission::Queued { action },
        Ok(_) => ImportSubmission::Unknown {
            detail: IMPORT_NO_ACTION.to_string(),
        },
        Err(ImportUploadError::TransportOrParse(_)) => ImportSubmission::Unknown {
            detail: IMPORT_UNKNOWN_OUTCOME.to_string(),
        },
        Err(ImportUploadError::Http { status, .. }) if (500..600).contains(&status) => {
            ImportSubmission::Unknown {
                detail: format!(
                    "BinaryLane returned HTTP {status}. The import may or may not have started. Check Backups and server actions before trying again."
                ),
            }
        }
        Err(ImportUploadError::Http { status, message }) => ImportSubmission::Failed {
            message,
            status: Some(status),
        },
    }
}

/// Bound a pre-confirmation read so a late answer cannot resume a timed-out submission.
pub fn read_import_state<T, F>(read: F, timeout: Duration) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, String> + Send + 'static,
{
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(read());
    });
    match rx.recv_timeout(timeout) {
        Ok(res) => res,
        Err(_) => Err(format!(
            "Could not read the server within {} seconds. Try again before importing.",
            timeout.as_secs_f64()
        )),
    }
}

/// Resolve the submitted choice against a fresh server and backup list.
pub fn plan_image_import(
    draft: &ImportDraft,
    options: Option<&BackupRetention>,
    existing: &[ExistingBackup],
    attached_id: Option<i64>,
) -> Result<ImportPlan, String> {
    let source = import_source(&draft.url)?;
    let label = draft.label.trim();
    if label.chars().count() > 250 {
        return Err("The image label must be 250 characters or fewer.".to_string());
    }
    let mut body = UploadImageBody {
        url: source.href,
        replacement_strategy: draft.strategy,
        backup_type: None,
        backup_id_to_replace: None,
        label: if label.is_empty() {
            None
        } else {
            Some(label.to_string())
        },
    };
    let replaceable = replaceable_backups(existing, attached_id);

    if draft.strategy == ImportStrategy::Specified {
        let replaced = replaceable
            .into_iter()
            .find(|b| Some(b.id) == draft.replacement_id)
            .ok_or_else(|| {
                "The selected image is no longer replaceable. It may have been removed, locked or attached. Choose another image.".to_string()
            })?;
        let slot = replaced
            .backup_info
            .as_ref()
            .and_then(|i| i.backup_type.as_deref())
            .and_then(BackupSlot::parse)
            .ok_or_else(|| {
                "The selected image is no longer replaceable. It may have been removed, locked or attached. Choose another image.".to_string()
            })?;
        body.backup_id_to_replace = Some(replaced.id);
        body.backup_type = Some(slot);
        return Ok(ImportPlan {
            body,
            replaced: Some(replaced),
        });
    }

    if !available_backup_slots(options).contains(&draft.slot) {
        return Err(
            "This server no longer has the selected backup slot type. Choose another slot."
                .to_string(),
        );
    }
    body.backup_type = Some(draft.slot);
    if free_backup_slots(options, existing).contains(&draft.slot) {
        return Ok(ImportPlan {
            body,
            replaced: None,
        });
    }
    if draft.strategy == ImportStrategy::None {
        return Err(
            "No free slot of this type is available. Choose a replacement strategy or another slot."
                .to_string(),
        );
    }
    let mut candidates: Vec<ExistingBackup> = replaceable
        .into_iter()
        .filter(|b| {
            b.backup_info
                .as_ref()
                .and_then(|i| i.backup_type.as_deref())
                == Some(draft.slot.as_str())
        })
        .collect();
    if candidates.is_empty() {
        return Err(
            "No image of this type can be replaced. The held images may be locked or attached."
                .to_string(),
        );
    }
    // Without creation timestamps, automatic replacement cannot predict which image will be chosen.
    if candidates
        .iter()
        .any(|b| b.created_at.as_deref().and_then(parse_iso8601_ms).is_none())
    {
        return Ok(ImportPlan {
            body,
            replaced: None,
        });
    }
    candidates.sort_by(|a, b| {
        let aa = a
            .created_at
            .as_deref()
            .and_then(parse_iso8601_ms)
            .unwrap_or(0);
        let bb = b
            .created_at
            .as_deref()
            .and_then(parse_iso8601_ms)
            .unwrap_or(0);
        aa.cmp(&bb).then_with(|| a.id.cmp(&b.id))
    });
    let replaced = if draft.strategy == ImportStrategy::Newest {
        candidates.pop()
    } else {
        Some(candidates.remove(0))
    };
    Ok(ImportPlan { body, replaced })
}

/// Server-action cache invalidation target descriptor (pure core equivalent of `['serverActions', serverId]`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum BackupMutationKind {
    TakeBackup,
    RestoreBackup,
    ToggleAutomatedBackups,
    AttachBackup,
    DetachBackup,
    UpdateFirewallRules,
    ServerAction,
    NetworkAction,
    ServerActionWithHandoff,
    ServerDiagnostic,
}

/// Every mutation that starts a server action must invalidate that server's action list.
pub fn invalidates_server_actions(kind: BackupMutationKind) -> bool {
    matches!(
        kind,
        BackupMutationKind::TakeBackup
            | BackupMutationKind::RestoreBackup
            | BackupMutationKind::ToggleAutomatedBackups
            | BackupMutationKind::AttachBackup
            | BackupMutationKind::DetachBackup
            | BackupMutationKind::UpdateFirewallRules
            | BackupMutationKind::ServerAction
            | BackupMutationKind::NetworkAction
            | BackupMutationKind::ServerActionWithHandoff
            | BackupMutationKind::ServerDiagnostic
    )
}
