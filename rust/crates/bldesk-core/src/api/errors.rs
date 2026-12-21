//! Error mapping, token-refusal detection, and strict pagination helpers.
//!
//! Direct port of `src/renderer/src/api/errors.ts` and `src/shared/ipcErrors.ts`,
//! covered by the ported `test-api-errors.mjs` suite.

use serde_json::Value;
use std::collections::BTreeMap;
use std::fmt;
use thiserror::Error;

/// Maximum length of a tidy single-line error reason before ellipsis truncation.
const MAX_TEXT: usize = 300;
/// Maximum distinct error-reason groups appended from a validation body's `errors` map.
const MAX_FIELDS: usize = 5;

/// HTTP statuses that cannot carry a response body.
pub const NULL_BODY_STATUSES: &[u16] = &[204, 205, 304];

/// Returns `true` if `status` is a null-body HTTP status (204, 205, 304).
pub fn is_null_body_status(status: u16) -> bool {
    NULL_BODY_STATUSES.contains(&status)
}

/// A failed BinaryLane API call: a customer-readable message plus optional HTTP status
/// and `Retry-After` hint so callers can distinguish auth, missing, rate-limit, and transient errors.
#[derive(Debug, Clone, Error, PartialEq, Eq)]
pub struct ApiError {
    /// Human-readable reason (never raw JSON).
    pub message: String,
    /// HTTP status code, if an HTTP response was received.
    pub status: Option<u16>,
    /// Parsed `Retry-After` duration in milliseconds when provided on 429/503 responses.
    pub retry_after_ms: Option<u64>,
    /// Whether this error originated from a transport failure (timeout, dropped connection, DNS, TLS).
    pub is_transport: bool,
    /// Whether this error was rejected locally by the anti-spam mutation cooldown before sending.
    pub is_cooldown_blocked: bool,
}

impl ApiError {
    /// Create a new `ApiError` with message and optional status.
    pub fn new(message: impl Into<String>, status: Option<u16>) -> Self {
        Self {
            message: message.into(),
            status,
            retry_after_ms: None,
            is_transport: false,
            is_cooldown_blocked: false,
        }
    }

    /// Create a transport-level failure (no HTTP response received).
    pub fn transport(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            status: None,
            retry_after_ms: None,
            is_transport: true,
            is_cooldown_blocked: false,
        }
    }

    /// Create a local anti-spam cooldown rejection error (request was NOT sent).
    pub fn cooldown_blocked() -> Self {
        Self {
            message: "Action was already submitted. Please wait a moment before trying again."
                .to_owned(),
            status: None,
            retry_after_ms: None,
            is_transport: false,
            is_cooldown_blocked: true,
        }
    }

    /// Attach a `Retry-After` hint in milliseconds.
    pub fn with_retry_after_ms(mut self, retry_after_ms: Option<u64>) -> Self {
        self.retry_after_ms = retry_after_ms;
        self
    }

    /// Convenience check matching `isFinalFailure` in `errors.ts`.
    pub fn is_final_failure(&self) -> bool {
        is_final_status(self.status)
    }

    /// User-friendly message for display.
    pub fn user_message(&self) -> &str {
        &self.message
    }
}

impl fmt::Display for ApiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

/// Collapse runs of whitespace to a single space, trim, and cap at `max` Unicode scalar values.
fn tidy(text: &str, max: usize) -> String {
    let mut out = String::new();
    let mut prev_ws = false;
    for ch in text.chars() {
        if ch.is_whitespace() {
            if !out.is_empty() {
                prev_ws = true;
            }
        } else {
            if prev_ws {
                out.push(' ');
                prev_ws = false;
            }
            out.push(ch);
        }
    }
    if out.chars().count() > max {
        let truncated: String = out.chars().take(max).collect();
        format!("{truncated}…")
    } else {
        out
    }
}

/// Extract field-level reasons from a ValidationProblemDetails `errors` object.
///
/// Anything that is not `object<string, string | string[]>` with non-empty strings is dropped,
/// never printed. Preserves insertion order when passed a `serde_json::Map` (note: serde_json
/// preserves order only with `preserve_order`; we handle order deterministically with a Vec).
fn field_reasons(errors: Option<&Value>) -> Vec<(String, Vec<String>)> {
    let Some(Value::Object(map)) = errors else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for (field, raw) in map {
        let reasons: Vec<String> = match raw {
            Value::Array(items) => items
                .iter()
                .filter_map(Value::as_str)
                .map(|s| tidy(s, MAX_TEXT))
                .filter(|s| !s.is_empty())
                .collect(),
            Value::String(s) => {
                let t = tidy(s, MAX_TEXT);
                if t.is_empty() { vec![] } else { vec![t] }
            }
            _ => Vec::new(),
        };
        if !reasons.is_empty() {
            found.push((tidy(field, 80), reasons));
        }
    }
    found
}

/// Join fields whose reason lists are identical ("replace_id, strategy: reason").
fn merge_same_reasons(fields: Vec<(String, Vec<String>)>) -> Vec<(String, Vec<String>)> {
    let mut groups: Vec<(String, Vec<String>, Vec<String>)> = Vec::new();
    let mut index: BTreeMap<String, usize> = BTreeMap::new();
    for (field, reasons) in fields {
        let key = reasons.join("\n");
        if let Some(&idx) = index.get(&key) {
            groups[idx].1.push(field);
        } else {
            let idx = groups.len();
            index.insert(key.clone(), idx);
            groups.push((key, vec![field], reasons));
        }
    }
    groups
        .into_iter()
        .map(|(_, names, reasons)| (names.join(", "), reasons))
        .collect()
}

/// Turn an error JSON payload into a customer-readable reason string. Never outputs raw JSON.
///
/// Matches `describeApiError` in `src/renderer/src/api/errors.ts`.
pub fn describe_api_error(error: Option<&Value>) -> String {
    let Some(err) = error else {
        return "Unknown error".to_owned();
    };
    match err {
        Value::Null => "Unknown error".to_owned(),
        Value::Bool(false) => "Unknown error".to_owned(),
        Value::Number(n) if n.as_f64() == Some(0.0) => "Unknown error".to_owned(),
        Value::String(s) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                return "Unknown error".to_owned();
            }
            if trimmed.chars().count() > MAX_TEXT {
                let t: String = trimmed.chars().take(MAX_TEXT).collect();
                format!("{t}…")
            } else {
                trimmed.to_owned()
            }
        }
        Value::Object(map) => {
            let summary = map
                .get("message")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .or_else(|| {
                    map.get("detail")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                })
                .unwrap_or("");
            let fields = merge_same_reasons(field_reasons(map.get("errors")));
            let reasons = if !fields.is_empty() {
                let mut shown: Vec<String> = fields
                    .iter()
                    .take(MAX_FIELDS)
                    .map(|(field, list)| format!("{field}: {}", list.join(", ")))
                    .collect();
                if fields.len() > MAX_FIELDS {
                    shown.push(format!("and {} more", fields.len() - MAX_FIELDS));
                }
                tidy(&shown.join("; "), MAX_TEXT)
            } else {
                String::new()
            };
            if !summary.is_empty() {
                let said = summary.to_lowercase();
                let all_covered = fields
                    .iter()
                    .all(|(_, list)| list.iter().all(|r| said.contains(&r.to_lowercase())));
                if reasons.is_empty() || all_covered {
                    return summary.to_owned();
                }
                let trimmed = summary.trim();
                let sep = if trimmed.ends_with(['.', '!', '?']) {
                    " "
                } else {
                    ". "
                };
                return format!("{summary}{sep}{reasons}");
            }
            if !reasons.is_empty() {
                return reasons;
            }
            if let Some(title) = map
                .get("title")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
            {
                return title.to_owned();
            }
            "BinaryLane returned an error without a reason.".to_owned()
        }
        _ => "BinaryLane returned an error without a reason.".to_owned(),
    }
}

/// Build an [`ApiError`] for a failed API call, preserving status even when the body is empty.
pub fn api_failure(error: Option<&Value>, status: Option<u16>) -> ApiError {
    let meaningful = error.filter(|v| match v {
        Value::Null => false,
        Value::String(s) => !s.is_empty(),
        Value::Bool(b) => *b,
        _ => true,
    });
    if let Some(err) = meaningful {
        return ApiError::new(describe_api_error(Some(err)), status);
    }
    let msg = match status {
        Some(code) => format!("BinaryLane answered HTTP {code} with no reason."),
        None => "BinaryLane returned an error without a reason.".to_owned(),
    };
    ApiError::new(msg, status)
}

/// Statuses that retrying cannot change: refused token (401, 403) or missing resource (404).
pub fn is_final_status(status: Option<u16>) -> bool {
    matches!(status, Some(401 | 403 | 404))
}

/// Whether `error` represents a final failure (401, 403, 404).
pub fn is_final_failure(error: &ApiError) -> bool {
    is_final_status(error.status)
}

/// Whether a response means the token itself is refused, which should raise the auth banner.
///
/// A 401 always refuses the token. A 403 does too, except `DELETE /v2/vpcs/{id}` where the
/// public reference uses 403 for a request rule rather than token validity.
pub fn refuses_token(method: &str, url: &str, status: u16) -> bool {
    if status == 401 {
        return true;
    }
    if status != 403 {
        return false;
    }
    let path = extract_pathname(url);
    let is_vpc_delete = method.eq_ignore_ascii_case("DELETE") && is_vpc_item_path(path);
    !is_vpc_delete
}

fn extract_pathname(url: &str) -> &str {
    let after_scheme = match url.find("://") {
        Some(idx) => {
            let rest = &url[idx + 3..];
            match rest.find('/') {
                Some(slash) => &rest[slash..],
                None => "/",
            }
        }
        None => url,
    };
    let before_fragment = after_scheme.split('#').next().unwrap_or(after_scheme);
    before_fragment.split('?').next().unwrap_or(before_fragment)
}

fn is_vpc_item_path(path: &str) -> bool {
    let Some(rest) = path.strip_prefix("/v2/vpcs/") else {
        return false;
    };
    let trimmed = rest.strip_suffix('/').unwrap_or(rest);
    !trimmed.is_empty() && !trimmed.contains('/')
}

/// Remove Electron's IPC wrapper prefix (`Error invoking remote method '<channel>': Error: `)
/// if present. Ported from `src/shared/ipcErrors.ts` for test parity.
pub fn clean_ipc_error(message: &str) -> &str {
    const PREFIX: &str = "Error invoking remote method '";
    let Some(rest) = message.strip_prefix(PREFIX) else {
        return message;
    };
    let Some(quote_idx) = rest.find("':") else {
        return message;
    };
    let after_colon = rest[quote_idx + 2..].trim_start();
    if after_colon.is_empty() {
        return message;
    }
    if let Some(colon_idx) = after_colon.find(':') {
        let maybe_err = &after_colon[..colon_idx];
        if maybe_err.ends_with("Error") && maybe_err.chars().all(|c| c.is_ascii_alphabetic()) {
            let inner = after_colon[colon_idx + 1..].trim_start();
            if !inner.is_empty() {
                return inner;
            }
        }
    }
    after_colon
}

/// Result of one page fetch for [`fetch_all_pages`].
#[derive(Debug, Clone)]
pub struct PageResult<T> {
    /// Items on this page.
    pub items: Vec<T>,
    /// Total item count reported in `meta.total`, if present.
    pub total: Option<usize>,
}

/// Fetch every page of a paginated list endpoint (`per_page = 200`, capped at 10 pages).
///
/// Any failed page returns `Err` rather than silently returning a partial list.
/// Matches `fetchAllPages` in `src/renderer/src/api/errors.ts`.
pub fn fetch_all_pages<T, F>(mut fetch_page: F) -> Result<Vec<T>, ApiError>
where
    F: FnMut(u32, u32) -> Result<PageResult<T>, ApiError>,
{
    const PER_PAGE: u32 = 200;
    const MAX_PAGES: usize = 10;

    let first = fetch_page(1, PER_PAGE)?;
    let total = first.total.unwrap_or(first.items.len());
    let mut items = first.items;
    let pages = total.div_ceil(PER_PAGE as usize).min(MAX_PAGES);

    if pages > 1 {
        for page in 2..=pages {
            let next = fetch_page(page as u32, PER_PAGE)?;
            items.extend(next.items);
        }
    }
    Ok(items)
}

/// Parse a `Retry-After` HTTP header value (delay-seconds form) into milliseconds.
pub fn parse_retry_after_ms(header_value: &str) -> Option<u64> {
    let trimmed = header_value.trim();
    if let Ok(secs) = trimmed.parse::<u64>() {
        return Some(secs.saturating_mul(1000));
    }
    if let Ok(secs) = trimmed.parse::<f64>()
        && secs.is_finite()
        && secs >= 0.0
    {
        return Some((secs * 1000.0).ceil() as u64);
    }
    None
}
