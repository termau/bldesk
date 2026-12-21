//! When a server's scheduled backups run (`backup_settings` / `change_backup_schedule`).
//!
//! All three values are in Australia/Sydney time for every region.
//! Hour is 0..=23, weekday is 0..=6 (Sunday = 0), day of month is 1..=28.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::backups::slots::BackupRetention;

pub const WEEKDAYS: &[&str] = &[
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupSchedule {
    pub hour: i64,
    pub day_of_week: i64,
    pub day_of_month: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ScheduleField {
    Hour,
    DayOfWeek,
    DayOfMonth,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScheduleEdits {
    pub hour: Option<i64>,
    pub day_of_week: Option<i64>,
    pub day_of_month: Option<i64>,
}

/// The fields of `ChangeBackupSchedule` apart from `type`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScheduleBody {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub backup_hour_of_day: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub backup_day_of_week: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub backup_day_of_month: Option<i64>,
}

fn exact_int(v: Option<&Value>) -> Option<i64> {
    match v {
        Some(Value::Number(n)) => n.as_i64(),
        _ => None,
    }
}

/// Read the schedule from a server JSON object (`backup_settings`).
pub fn read_backup_schedule(server: &Value) -> Option<BackupSchedule> {
    let settings = server.get("backup_settings")?.as_object()?;
    let hour = exact_int(settings.get("backup_hour_of_day"))?;
    let day_of_week = exact_int(settings.get("backup_day_of_week"))?;
    let day_of_month = exact_int(settings.get("backup_day_of_month"))?;
    Some(BackupSchedule {
        hour,
        day_of_week,
        day_of_month,
    })
}

/// Which of the three apply to a server based on its configured retention.
pub fn schedule_fields(options: Option<&BackupRetention>) -> Vec<ScheduleField> {
    let Some(o) = options else {
        return vec![ScheduleField::Hour];
    };
    let daily = o.daily_backups.unwrap_or(0) > 0;
    let weekly = o.weekly_backups.unwrap_or(0) > 0;
    let monthly = o.monthly_backups.unwrap_or(0) > 0;
    if !(daily || weekly || monthly) {
        return Vec::new();
    }
    let mut out = vec![ScheduleField::Hour];
    if weekly {
        out.push(ScheduleField::DayOfWeek);
    }
    if monthly {
        out.push(ScheduleField::DayOfMonth);
    }
    out
}

/// `0` is `"midnight"`, `12` is `"noon"`, rest are `"2 am"` / `"2 pm"`.
pub fn format_hour(hour: i64) -> String {
    match hour {
        0 => "midnight".to_string(),
        12 => "noon".to_string(),
        h if h < 12 => format!("{h} am"),
        h => format!("{} pm", h - 12),
    }
}

/// Sunday is 0. A number outside 0..=6 is shown as `"day {n}"`.
pub fn format_weekday(day: i64) -> String {
    if (0..=6).contains(&day) {
        WEEKDAYS[day as usize].to_string()
    } else {
        format!("day {day}")
    }
}

/// `"1st"`, `"2nd"`, `"3rd"`, `"4th"`, `"11th"`, `"12th"`, `"13th"`, `"21st"`, ...
pub fn format_day_of_month(day: i64) -> String {
    let tens = day.rem_euclid(100);
    let suffix = if (11..=13).contains(&tens) {
        "th"
    } else {
        match day.rem_euclid(10) {
            1 => "st",
            2 => "nd",
            3 => "rd",
            _ => "th",
        }
    };
    format!("{day}{suffix}")
}

/// The values a field's selector offers, plus `current` if outside the standard range.
pub fn options_for(field: ScheduleField, current: i64) -> Vec<i64> {
    let (min, max) = match field {
        ScheduleField::Hour => (0, 23),
        ScheduleField::DayOfWeek => (0, 6),
        ScheduleField::DayOfMonth => (1, 28),
    };
    let mut all: Vec<i64> = (min..=max).collect();
    if !all.contains(&current) {
        all.insert(0, current);
    }
    all
}

/// Record choosing `value` for `field`; choosing the live value clears the edit.
pub fn set_schedule_edit(
    edits: &ScheduleEdits,
    field: ScheduleField,
    value: i64,
    live: BackupSchedule,
) -> ScheduleEdits {
    let mut next = edits.clone();
    match field {
        ScheduleField::Hour => {
            next.hour = if value == live.hour {
                None
            } else {
                Some(value)
            };
        }
        ScheduleField::DayOfWeek => {
            next.day_of_week = if value == live.day_of_week {
                None
            } else {
                Some(value)
            };
        }
        ScheduleField::DayOfMonth => {
            next.day_of_month = if value == live.day_of_month {
                None
            } else {
                Some(value)
            };
        }
    }
    next
}

/// The live schedule overlaid with the user's untouched-safe edits.
pub fn schedule_draft(live: BackupSchedule, edits: &ScheduleEdits) -> BackupSchedule {
    BackupSchedule {
        hour: edits.hour.unwrap_or(live.hour),
        day_of_week: edits.day_of_week.unwrap_or(live.day_of_week),
        day_of_month: edits.day_of_month.unwrap_or(live.day_of_month),
    }
}

/// Fields that differ between `current` and `next`, restricted to `fields`.
pub fn changed_fields(
    current: BackupSchedule,
    next: BackupSchedule,
    fields: &[ScheduleField],
) -> Vec<ScheduleField> {
    fields
        .iter()
        .copied()
        .filter(|&f| match f {
            ScheduleField::Hour => current.hour != next.hour,
            ScheduleField::DayOfWeek => current.day_of_week != next.day_of_week,
            ScheduleField::DayOfMonth => current.day_of_month != next.day_of_month,
        })
        .collect()
}

/// Build the `change_backup_schedule` body with only the changed fields set.
pub fn schedule_body_fields(next: BackupSchedule, changed: &[ScheduleField]) -> ScheduleBody {
    ScheduleBody {
        backup_hour_of_day: changed.contains(&ScheduleField::Hour).then_some(next.hour),
        backup_day_of_week: changed
            .contains(&ScheduleField::DayOfWeek)
            .then_some(next.day_of_week),
        backup_day_of_month: changed
            .contains(&ScheduleField::DayOfMonth)
            .then_some(next.day_of_month),
    }
}
