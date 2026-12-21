//! Threshold alerts comparison, wording, unit formatting, validation, and edit state.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ThresholdAlert {
    pub alert_type: String,
    pub name: String,
    pub unit: String,
    #[serde(default)]
    pub description: String,
    pub enabled: bool,
    pub value: f64,
    pub current_value: Option<f64>,
    pub last_raised: Option<String>,
    pub last_cleared: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ThresholdAlertRequest {
    pub alert_type: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RaisedAlert {
    #[serde(rename = "type")]
    pub alert_type: String,
    pub name: String,
    pub current: String,
    pub threshold: String,
    pub last_raised: Option<String>,
}

/// `%` sits against its number; a worded unit is separated by a space.
pub fn format_alert_value(value: f64, unit: &str) -> String {
    let num = if value.fract() == 0.0 && value.abs() < 1e15 {
        format!("{}", value as i64)
    } else {
        format!("{value}")
    };
    if unit == "%" {
        format!("{num}%")
    } else {
        format!("{num} {unit}").trim().to_string()
    }
}

/// An enabled alert whose latest measured value is at or above its threshold.
pub fn is_alert_exceeded(alert: &ThresholdAlert) -> bool {
    alert.enabled
        && alert
            .current_value
            .is_some_and(|cur| cur >= alert.value)
}

pub fn raised_alerts(alerts: &[ThresholdAlert]) -> Vec<RaisedAlert> {
    alerts
        .iter()
        .filter(|a| is_alert_exceeded(a))
        .map(|alert| RaisedAlert {
            alert_type: alert.alert_type.clone(),
            name: if alert.name.is_empty() {
                alert.alert_type.clone()
            } else {
                alert.name.clone()
            },
            current: format_alert_value(alert.current_value.unwrap_or(0.0), &alert.unit),
            threshold: format_alert_value(alert.value, &alert.unit),
            last_raised: alert.last_raised.clone(),
        })
        .collect()
}

pub fn describe_raised_alert(alert: &RaisedAlert) -> String {
    format!("{} {} (alert at {})", alert.name, alert.current, alert.threshold)
}

/// The server page's wording, matching mPanel's banner.
pub fn describe_reached_alert(alert: &RaisedAlert) -> String {
    format!(
        "{} has reached {} (alert threshold is {})",
        alert.name, alert.current, alert.threshold
    )
}

/// Count on a server's alert pill. `None` while loading/failed, empty when none is at threshold.
pub fn alert_count_label(raised: Option<&[RaisedAlert]>) -> String {
    match raised {
        None | Some([]) => "Alert triggered".to_string(),
        Some(list) => format!(
            "{} {} triggered",
            list.len(),
            if list.len() == 1 { "alert" } else { "alerts" }
        ),
    }
}

/// Hover/screen-reader summary for the threshold alert marker.
pub fn alert_summary(raised: Option<&[RaisedAlert]>) -> String {
    match raised {
        None => "BinaryLane reports a threshold alert on this server".to_string(),
        Some([]) => "BinaryLane reports a threshold alert on this server; none of its enabled alerts is at its threshold in the latest reading".to_string(),
        Some(list) => format!(
            "Threshold alert: {}",
            list.iter()
                .map(describe_raised_alert)
                .collect::<Vec<_>>()
                .join("; ")
        ),
    }
}

/// What the user changed in one rule's row. `value: Some(None)` represents a cleared box.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AlertEdit {
    pub enabled: Option<bool>,
    /// `None` = untouched, `Some(None)` = cleared box, `Some(Some(v))` = typed value.
    pub value: Option<Option<f64>>,
}

pub fn short_unit(unit: &str) -> &str {
    match unit {
        "requests/second" => "req/s",
        "kilobytes/second" => "kB/s",
        other => other,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AlertValueLimits {
    pub min: i64,
    pub max: Option<i64>,
}

/// Percentage tops out at 100 except `memory-used` (includes swap).
pub fn alert_value_limits(alert_type: &str, unit: &str) -> AlertValueLimits {
    if unit == "%" && alert_type != "memory-used" {
        AlertValueLimits {
            min: 1,
            max: Some(100),
        }
    } else {
        AlertValueLimits { min: 1, max: None }
    }
}

pub fn describe_rule(enabled: bool, value: f64, unit: &str) -> String {
    if enabled {
        format!("on at {}", format_alert_value(value, short_unit(unit)))
    } else {
        "off".to_string()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct AlertChange {
    pub alert_type: String,
    pub name: String,
    pub request: ThresholdAlertRequest,
    pub from: String,
    pub to: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PendingAlertChanges {
    pub changes: Vec<AlertChange>,
    pub invalid: Vec<String>,
}

pub fn pending_alert_changes(
    alerts: &[ThresholdAlert],
    edits: &BTreeMap<String, AlertEdit>,
) -> PendingAlertChanges {
    let mut changes = Vec::new();
    let mut invalid = Vec::new();

    for alert in alerts {
        let Some(edit) = edits.get(&alert.alert_type) else {
            continue;
        };
        let enabled = edit.enabled.unwrap_or(alert.enabled);
        let value_opt = match edit.value {
            None => Some(alert.value),
            Some(v) => v,
        };
        let limits = alert_value_limits(&alert.alert_type, &alert.unit);
        let valid_value = match value_opt {
            Some(v)
                if v.is_finite()
                    && v.fract() == 0.0
                    && v >= limits.min as f64
                    && limits.max.is_none_or(|m| v <= m as f64) =>
            {
                v
            }
            _ => {
                invalid.push(alert.alert_type.clone());
                continue;
            }
        };
        let enabled_changed = enabled != alert.enabled;
        let value_changed = valid_value != alert.value;
        if !enabled_changed && !value_changed {
            continue;
        }
        changes.push(AlertChange {
            alert_type: alert.alert_type.clone(),
            name: if alert.name.is_empty() {
                alert.alert_type.clone()
            } else {
                alert.name.clone()
            },
            request: ThresholdAlertRequest {
                alert_type: alert.alert_type.clone(),
                enabled: enabled_changed.then_some(enabled),
                value: value_changed.then_some(valid_value),
            },
            from: describe_rule(alert.enabled, alert.value, &alert.unit),
            to: describe_rule(enabled, valid_value, &alert.unit),
        });
    }

    PendingAlertChanges { changes, invalid }
}

/// Apply an edit patch without mutating `edits`; fields put back to live values are dropped.
pub fn apply_alert_edit(
    alerts: &[ThresholdAlert],
    edits: &BTreeMap<String, AlertEdit>,
    alert_type: &str,
    patch: AlertEdit,
) -> BTreeMap<String, AlertEdit> {
    let mut merged = edits.get(alert_type).cloned().unwrap_or_default();
    if patch.enabled.is_some() {
        merged.enabled = patch.enabled;
    }
    if patch.value.is_some() {
        merged.value = patch.value;
    }
    if let Some(rule) = alerts.iter().find(|a| a.alert_type == alert_type) {
        if merged.enabled == Some(rule.enabled) {
            merged.enabled = None;
        }
        if let Some(Some(v)) = merged.value
            && v == rule.value
        {
            merged.value = None;
        }
    }
    let mut next = edits.clone();
    if merged.enabled.is_none() && merged.value.is_none() {
        next.remove(alert_type);
    } else {
        next.insert(alert_type.to_string(), merged);
    }
    next
}
