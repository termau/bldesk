//! How a server's status should read and sort in the fleet list.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StatusTone {
    Running,
    Building,
    Archived,
    Stopped,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusPresentation {
    pub label: String,
    pub tone: StatusTone,
    /// Work is in progress and the UI should show motion rather than a fixed state.
    pub busy: bool,
    /// What the state means, where the label alone does not say.
    pub hint: Option<&'static str>,
}

/// API reference definition of `archive`.
pub const ARCHIVE_HINT: &str = "Powered off due to non-payment";

pub fn describe_status(status: Option<&str>) -> StatusPresentation {
    match status {
        Some("active") => StatusPresentation {
            label: "Running".to_string(),
            tone: StatusTone::Running,
            busy: false,
            hint: None,
        },
        Some("new") => StatusPresentation {
            label: "Building".to_string(),
            tone: StatusTone::Building,
            busy: true,
            hint: None,
        },
        Some("archive") => StatusPresentation {
            label: "Archived".to_string(),
            tone: StatusTone::Archived,
            busy: false,
            hint: Some(ARCHIVE_HINT),
        },
        Some("off") => StatusPresentation {
            label: "Stopped".to_string(),
            tone: StatusTone::Stopped,
            busy: false,
            hint: None,
        },
        Some(other) if !other.is_empty() => StatusPresentation {
            label: other.to_string(),
            tone: StatusTone::Unknown,
            busy: false,
            hint: None,
        },
        _ => StatusPresentation {
            label: "Unknown".to_string(),
            tone: StatusTone::Unknown,
            busy: false,
            hint: None,
        },
    }
}

/// Order for the server list: building (`new`) first, then numeric-aware case-insensitive name.
pub fn compare_servers_for_list(
    status_a: Option<&str>,
    name_a: Option<&str>,
    status_b: Option<&str>,
    name_b: Option<&str>,
) -> std::cmp::Ordering {
    let rank = |s: Option<&str>| if s == Some("new") { 0u8 } else { 1u8 };
    rank(status_a)
        .cmp(&rank(status_b))
        .then_with(|| cmp_numeric_ci(name_a.unwrap_or(""), name_b.unwrap_or("")))
}

fn cmp_numeric_ci(a: &str, b: &str) -> std::cmp::Ordering {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    let mut i = 0usize;
    let mut j = 0usize;
    while i < ab.len() && j < bb.len() {
        if ab[i].is_ascii_digit() && bb[j].is_ascii_digit() {
            let is = i;
            while i < ab.len() && ab[i].is_ascii_digit() {
                i += 1;
            }
            let js = j;
            while j < bb.len() && bb[j].is_ascii_digit() {
                j += 1;
            }
            let an = a[is..i].parse::<u128>().unwrap_or(0);
            let bn = b[js..j].parse::<u128>().unwrap_or(0);
            let ord = an.cmp(&bn);
            if ord != std::cmp::Ordering::Equal {
                return ord;
            }
        } else {
            let ord = ab[i].to_ascii_lowercase().cmp(&bb[j].to_ascii_lowercase());
            if ord != std::cmp::Ordering::Equal {
                return ord;
            }
            i += 1;
            j += 1;
        }
    }
    ab.len().cmp(&bb.len())
}
