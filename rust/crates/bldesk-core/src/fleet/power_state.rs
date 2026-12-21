//! Power state, inferred client-side from latest performance sample freshness.
//!
//! `Server.status` on the BinaryLane API does not track power for guest-initiated poweroff;
//! sample sets stop advancing when a VM stops.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::backups::slots::parse_iso8601_ms;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PowerState {
    On,
    Off,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PowerSource {
    Sample,
    Diagnostic,
    Api,
}

/// Latest bucket is five minutes and publishes shortly after it closes; three buckets is comfortably past that.
pub const STALE_AFTER_MS: i64 = 15 * 60 * 1000;
/// How often the fleet sweep re-reads every server's latest sample.
pub const SWEEP_INTERVAL_MS: u64 = 2 * 60 * 1000;
/// An `is_running` verdict outranks the sweep for this long, then the sweep takes over again.
pub const OVERRIDE_TTL_MS: i64 = 20 * 60 * 1000;
/// Let the hypervisor finish before asking whether the VM is up.
pub const CONFIRM_DELAY_MS: u64 = 8_000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PowerObservation {
    pub state: PowerState,
    pub source: PowerSource,
    pub last_sample_end: Option<String>,
    pub observed_at_ms: i64,
}

/// Classify a latest-sample period end against `now_ms` (Unix epoch milliseconds).
pub fn infer_from_sample(period_end: Option<&str>, now_ms: i64) -> PowerState {
    let Some(end_str) = period_end else {
        return PowerState::Unknown;
    };
    let Some(end_ms) = parse_iso8601_ms(end_str) else {
        return PowerState::Unknown;
    };
    if now_ms - end_ms > STALE_AFTER_MS {
        PowerState::Off
    } else {
        PowerState::On
    }
}

/// The status a view should show. API `new` / `archive` are trusted; for `active` / `off`
/// the inferred power state wins when known.
pub fn effective_status(api_status: &str, inferred: Option<PowerState>) -> &str {
    if api_status == "new" || api_status == "archive" {
        return api_status;
    }
    match inferred {
        Some(PowerState::Off) => "off",
        Some(PowerState::On) => "active",
        _ => api_status,
    }
}

/// Merge sweep observations with recent `is_running` diagnostic overrides.
pub fn merge_power_observations(
    sample_obs: &BTreeMap<i64, PowerObservation>,
    overrides: &BTreeMap<i64, PowerObservation>,
    now_ms: i64,
) -> BTreeMap<i64, PowerObservation> {
    let mut merged = sample_obs.clone();
    for (&id, o) in overrides {
        if now_ms - o.observed_at_ms > OVERRIDE_TTL_MS {
            continue;
        }
        if let Some(sample) = sample_obs.get(&id)
            && let Some(end_str) = sample.last_sample_end.as_deref()
            && let Some(end_ms) = parse_iso8601_ms(end_str)
            && end_ms > o.observed_at_ms
        {
            continue;
        }
        merged.insert(id, o.clone());
    }
    merged
}
