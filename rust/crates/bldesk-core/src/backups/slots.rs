//! Backup slot availability, retention diffs, ISO checks, and oldest-replacement rules.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BackupSlot {
    Temporary,
    Daily,
    Weekly,
    Monthly,
}

impl BackupSlot {
    pub fn as_str(self) -> &'static str {
        match self {
            BackupSlot::Temporary => "temporary",
            BackupSlot::Daily => "daily",
            BackupSlot::Weekly => "weekly",
            BackupSlot::Monthly => "monthly",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "temporary" => Some(BackupSlot::Temporary),
            "daily" => Some(BackupSlot::Daily),
            "weekly" => Some(BackupSlot::Weekly),
            "monthly" => Some(BackupSlot::Monthly),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            BackupSlot::Temporary => TEMPORARY_SLOT_LABEL,
            BackupSlot::Daily => "Daily",
            BackupSlot::Weekly => "Weekly",
            BackupSlot::Monthly => "Monthly",
        }
    }
}

pub const TEMPORARY_SLOT_LABEL: &str = "Temporary (kept up to 48 hours)";

pub const TEMPORARY_BACKUP_TERMS: &str =
    "A temporary backup is kept for up to 48 hours, and at most two can be taken of a server in any seven day period.";

pub const NO_SCHEDULED_BACKUPS_WARNING: &str =
    "This server has no scheduled backups. BinaryLane keeps backups of a server only on a backup schedule: apart from one you take by hand, which is kept for up to 48 hours, it holds no copy of this server's data. Anything lost from the server, such as deleted, overwritten or corrupted data, is lost for good.";

pub const NO_SCHEDULED_BACKUPS_EMPTY: &str =
    "A backup taken now is a temporary one, kept for up to 48 hours. Enable Daily Backups above, or use the Backups section of Change Plan, to keep scheduled backups.";

pub const ISO_IMAGE_RESTRICTION: &str =
    "ISO images can be attached, but cannot be downloaded or restored.";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupRetention {
    pub daily_backups: Option<u64>,
    pub weekly_backups: Option<u64>,
    pub monthly_backups: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupInfoLike {
    #[serde(rename = "type")]
    pub backup_type: Option<String>,
    pub locked: Option<bool>,
    pub iso: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExistingBackup {
    pub id: i64,
    pub created_at: Option<String>,
    pub name: Option<String>,
    pub backup_info: Option<BackupInfoLike>,
}

/// Pre-action backup types need retention both before and after the resize.
pub fn retained_backup_types(
    current: Option<&BackupRetention>,
    pending: Option<&BackupRetention>,
) -> Vec<BackupSlot> {
    let retained = available_backup_slots(pending);
    available_backup_slots(current)
        .into_iter()
        .filter(|slot| retained.contains(slot))
        .collect()
}

/// Scheduled types whose configured retention is being reduced.
pub fn reduced_backup_slots(
    current: Option<&BackupRetention>,
    pending: Option<&BackupRetention>,
) -> Vec<BackupSlot> {
    let c_daily = current.and_then(|x| x.daily_backups).unwrap_or(0);
    let c_weekly = current.and_then(|x| x.weekly_backups).unwrap_or(0);
    let c_monthly = current.and_then(|x| x.monthly_backups).unwrap_or(0);
    let p_daily = pending.and_then(|x| x.daily_backups).unwrap_or(0);
    let p_weekly = pending.and_then(|x| x.weekly_backups).unwrap_or(0);
    let p_monthly = pending.and_then(|x| x.monthly_backups).unwrap_or(0);

    let mut out = Vec::new();
    if p_daily < c_daily {
        out.push(BackupSlot::Daily);
    }
    if p_weekly < c_weekly {
        out.push(BackupSlot::Weekly);
    }
    if p_monthly < c_monthly {
        out.push(BackupSlot::Monthly);
    }
    out
}

/// The backup types permitted by a server's current retention.
pub fn available_backup_slots(options: Option<&BackupRetention>) -> Vec<BackupSlot> {
    let mut out = vec![BackupSlot::Temporary];
    if let Some(o) = options {
        if o.daily_backups.unwrap_or(0) > 0 {
            out.push(BackupSlot::Daily);
        }
        if o.weekly_backups.unwrap_or(0) > 0 {
            out.push(BackupSlot::Weekly);
        }
        if o.monthly_backups.unwrap_or(0) > 0 {
            out.push(BackupSlot::Monthly);
        }
    }
    out
}

/// `BackupInfo.iso` in the public reference rules out Download and Restore.
pub fn is_iso_backup(image: Option<&ExistingBackup>) -> bool {
    image
        .and_then(|i| i.backup_info.as_ref())
        .and_then(|info| info.iso)
        == Some(true)
}

/// Named replacement cannot use a locked, attached or unknown-type image.
pub fn replaceable_backups(existing: &[ExistingBackup], attached_id: Option<i64>) -> Vec<ExistingBackup> {
    existing
        .iter()
        .filter(|backup| {
            let Some(info) = backup.backup_info.as_ref() else {
                return false;
            };
            let Some(t) = info.backup_type.as_deref() else {
                return false;
            };
            BackupSlot::parse(t).is_some()
                && !info.locked.unwrap_or(false)
                && attached_id != Some(backup.id)
        })
        .cloned()
        .collect()
}

/// The slots that are not just permitted but actually empty.
pub fn free_backup_slots(
    options: Option<&BackupRetention>,
    existing: &[ExistingBackup],
) -> Vec<BackupSlot> {
    let held = |t: &str| -> u64 {
        existing
            .iter()
            .filter(|b| {
                b.backup_info
                    .as_ref()
                    .and_then(|i| i.backup_type.as_deref())
                    == Some(t)
            })
            .count() as u64
    };
    let mut out = Vec::new();
    if held("temporary") == 0 {
        out.push(BackupSlot::Temporary);
    }
    if let Some(o) = options {
        if o.daily_backups.unwrap_or(0) > held("daily") {
            out.push(BackupSlot::Daily);
        }
        if o.weekly_backups.unwrap_or(0) > held("weekly") {
            out.push(BackupSlot::Weekly);
        }
        if o.monthly_backups.unwrap_or(0) > held("monthly") {
            out.push(BackupSlot::Monthly);
        }
    }
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OldestReplacement {
    pub backup: ExistingBackup,
    pub certain: bool,
}

/// The backup `replacement_strategy: 'oldest'` replaces when a backup is taken into `slot`.
pub fn replaced_by_oldest(
    slot: BackupSlot,
    options: Option<&BackupRetention>,
    existing: &[ExistingBackup],
    attached_id: Option<i64>,
) -> Option<OldestReplacement> {
    if slot != BackupSlot::Temporary && free_backup_slots(options, existing).contains(&slot) {
        return None;
    }
    let mut candidates: Vec<&ExistingBackup> = existing
        .iter()
        .filter(|b| {
            let Some(info) = b.backup_info.as_ref() else {
                return false;
            };
            info.backup_type.as_deref() == Some(slot.as_str())
                && !info.locked.unwrap_or(false)
                && attached_id != Some(b.id)
        })
        .collect();
    candidates.sort_by(|a, b| {
        let aa = a
            .created_at
            .as_deref()
            .and_then(parse_iso8601_ms)
            .unwrap_or(i64::MAX);
        let bb = b
            .created_at
            .as_deref()
            .and_then(parse_iso8601_ms)
            .unwrap_or(i64::MAX);
        aa.cmp(&bb).then_with(|| a.id.cmp(&b.id))
    });
    candidates.first().map(|&backup| OldestReplacement {
        backup: backup.clone(),
        certain: slot != BackupSlot::Temporary,
    })
}

/// `"Daily - 2026-09-03T10:46:00Z"` for a replace-this-one picker.
pub fn describe_backup(b: &ExistingBackup) -> String {
    let label = b
        .backup_info
        .as_ref()
        .and_then(|i| i.backup_type.as_deref())
        .filter(|s| !s.is_empty())
        .map(|s| {
            let mut chars = s.chars();
            match chars.next() {
                None => "Backup".to_string(),
                Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
            }
        })
        .unwrap_or_else(|| "Backup".to_string());
    let when = b
        .created_at
        .as_deref()
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .or_else(|| b.name.clone())
        .unwrap_or_else(|| b.id.to_string());
    format!("{label} - {when}")
}

/// Minimal pure-Rust ISO-8601 parser returning Unix epoch milliseconds.
/// Supports `YYYY-MM-DD`, `YYYY-MM-DDTHH:MM:SS`, optional fractional seconds, and `Z` / `±HH:MM`.
pub(crate) fn parse_iso8601_ms(input: &str) -> Option<i64> {
    let s = input.trim();
    if s.len() < 10 {
        return None;
    }
    let bytes = s.as_bytes();
    let parse_u = |start: usize, end: usize| -> Option<i64> {
        if end > bytes.len() || !bytes[start..end].iter().all(|b| b.is_ascii_digit()) {
            return None;
        }
        s[start..end].parse::<i64>().ok()
    };
    let year = parse_u(0, 4)?;
    if bytes[4] != b'-' {
        return None;
    }
    let month = parse_u(5, 7)?;
    if bytes[7] != b'-' {
        return None;
    }
    let day = parse_u(8, 10)?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let days = days_from_civil(year, month as u32, day as u32);
    if s.len() == 10 {
        return Some(days * 86_400_000);
    }
    if bytes[10] != b'T' && bytes[10] != b't' && bytes[10] != b' ' {
        return None;
    }
    let hour = parse_u(11, 13)?;
    if bytes.get(13) != Some(&b':') {
        return None;
    }
    let minute = parse_u(14, 16)?;
    if bytes.get(16) != Some(&b':') {
        return None;
    }
    let second = parse_u(17, 19)?;
    if hour > 23 || minute > 59 || second > 60 {
        return None;
    }
    let mut idx = 19;
    let mut millis = 0i64;
    if bytes.get(idx) == Some(&b'.') {
        idx += 1;
        let frac_start = idx;
        while idx < bytes.len() && bytes[idx].is_ascii_digit() {
            idx += 1;
        }
        let frac = &s[frac_start..idx];
        if !frac.is_empty() {
            let mut scale = 100i64;
            for b in frac.bytes().take(3) {
                millis += (b - b'0') as i64 * scale;
                scale /= 10;
            }
        }
    }
    let offset_ms = if idx == bytes.len() || bytes[idx] == b'Z' || bytes[idx] == b'z' {
        0i64
    } else if bytes[idx] == b'+' || bytes[idx] == b'-' {
        let sign = if bytes[idx] == b'+' { -1i64 } else { 1i64 };
        let oh = parse_u(idx + 1, idx + 3)?;
        let om = if bytes.get(idx + 3) == Some(&b':') {
            parse_u(idx + 4, idx + 6)?
        } else if idx + 5 <= bytes.len() {
            parse_u(idx + 3, idx + 5)?
        } else {
            return None;
        };
        sign * (oh * 3600 + om * 60) * 1000
    } else {
        return None;
    };

    Some(days * 86_400_000 + (hour * 3600 + minute * 60 + second) * 1000 + millis + offset_ms)
}

/// Howard Hinnant's civil-to-days algorithm (days since 1970-01-01).
fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as u64;
    let m = month as u64;
    let d = day as u64;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe as i64 - 719_468
}
