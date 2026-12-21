//! Pure fleet-watch state diffing for tray summary updates and native notifications.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

/// Below this much prepaid credit, and falling, the tray warns the user.
pub const LOW_CREDIT_AUD: f64 = 20.0;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrayServerSummary {
    pub id: i64,
    pub name: String,
    pub status: String,
    pub ip: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TrayFleetSummary {
    pub account_name: Option<String>,
    pub running: usize,
    pub off: usize,
    pub other: usize,
    pub in_progress: usize,
    pub awaiting_answer: usize,
    pub failed_invoices: usize,
    pub available_credit: Option<f64>,
    pub servers: Vec<TrayServerSummary>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WatchEvent {
    pub title: String,
    pub body: String,
    pub kind: &'static str,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FleetWatchServer {
    pub id: i64,
    pub name: String,
    pub status: String,
    pub api_status: String,
    pub power_known: bool,
    pub primary_ip: Option<String>,
}

#[derive(Debug, Clone)]
pub struct FleetWatchInput<'a> {
    pub servers: &'a [FleetWatchServer],
    pub is_fetched_after_mount: bool,
    pub in_progress: usize,
    pub awaiting_answer_ids: &'a [i64],
    pub tracked_ids: &'a [i64],
    pub failed_invoices: usize,
    pub account_name: Option<&'a str>,
    pub available_credit: Option<f64>,
    pub profile_id: Option<&'a str>,
}

#[derive(Debug, Clone)]
struct BaselineEntry {
    name: String,
    status: String,
    api_status: String,
    power_known: bool,
}

#[derive(Debug, Clone, Default)]
pub struct FleetWatchState {
    baseline: Option<BTreeMap<i64, BaselineEntry>>,
    baseline_profile: Option<String>,
    credit_was_above: Option<bool>,
    seen_awaiting: Option<BTreeSet<i64>>,
    failed_invoices_was: Option<usize>,
}

fn describe_status_prose(status: &str) -> &str {
    match status {
        "active" => "running",
        "off" => "off",
        "new" => "being provisioned",
        "archive" => "archived",
        other => other,
    }
}

impl FleetWatchState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn observe(&mut self, input: &FleetWatchInput<'_>) -> (TrayFleetSummary, Vec<WatchEvent>) {
        let mut events = Vec::new();
        let account = input.account_name.unwrap_or("this account");

        if self.baseline_profile.as_deref() != input.profile_id {
            self.baseline_profile = input.profile_id.map(ToOwned::to_owned);
            self.baseline = None;
            self.credit_was_above = None;
            self.seen_awaiting = None;
            self.failed_invoices_was = None;
        }

        // Build tray summary.
        let mut running = 0usize;
        let mut off = 0usize;
        let mut other = 0usize;
        for s in input.servers {
            match s.status.as_str() {
                "active" => running += 1,
                "off" => off += 1,
                _ => other += 1,
            }
        }
        let summary = TrayFleetSummary {
            account_name: input.account_name.map(ToOwned::to_owned),
            running,
            off,
            other,
            in_progress: input.in_progress,
            awaiting_answer: input.awaiting_answer_ids.len(),
            failed_invoices: input.failed_invoices,
            available_credit: input.available_credit,
            servers: input
                .servers
                .iter()
                .map(|s| TrayServerSummary {
                    id: s.id,
                    name: s.name.clone(),
                    status: s.status.clone(),
                    ip: s.primary_ip.clone(),
                })
                .collect(),
        };

        // Actions paused on a question started outside BLDesk.
        let now_awaiting: BTreeSet<i64> = input.awaiting_answer_ids.iter().copied().collect();
        if let Some(prev) = &self.seen_awaiting {
            let tracked: BTreeSet<i64> = input.tracked_ids.iter().copied().collect();
            let fresh_count = input
                .awaiting_answer_ids
                .iter()
                .filter(|id| !prev.contains(id) && !tracked.contains(id))
                .count();
            if fresh_count > 0 {
                events.push(WatchEvent {
                    title: if fresh_count == 1 {
                        "An action needs your answer".to_string()
                    } else {
                        format!("{fresh_count} actions need your answer")
                    },
                    body: format!(
                        "BinaryLane paused {} with a question. Open BLDesk to respond.",
                        if fresh_count == 1 { "it" } else { "them" }
                    ),
                    kind: "action",
                });
            }
        }
        self.seen_awaiting = Some(now_awaiting);

        // Failed invoice payments.
        if let Some(was) = self.failed_invoices_was
            && input.failed_invoices > was
        {
            events.push(WatchEvent {
                title: if input.failed_invoices == 1 {
                    "An invoice payment failed".to_string()
                } else {
                    format!("{} invoice payments failed", input.failed_invoices)
                },
                body: format!("Check Billing on {account} before services are affected."),
                kind: "balance",
            });
        }
        self.failed_invoices_was = Some(input.failed_invoices);

        // Server state changes (only after live fetch).
        if input.is_fetched_after_mount {
            let now: BTreeMap<i64, BaselineEntry> = input
                .servers
                .iter()
                .map(|s| {
                    (
                        s.id,
                        BaselineEntry {
                            name: s.name.clone(),
                            status: s.status.clone(),
                            api_status: s.api_status.clone(),
                            power_known: s.power_known,
                        },
                    )
                })
                .collect();
            if let Some(prev) = &self.baseline {
                for (id, cur) in &now {
                    match prev.get(id) {
                        None => events.push(WatchEvent {
                            title: format!("{} appeared", cur.name),
                            body: format!(
                                "New server on {account} \u{2014} {}.",
                                describe_status_prose(&cur.status)
                            ),
                            kind: "server-state",
                        }),
                        Some(was) if was.status != cur.status => {
                            // First power reading settles the baseline rather than announcing a change.
                            if !was.power_known
                                && cur.power_known
                                && was.api_status == cur.api_status
                            {
                                continue;
                            }
                            events.push(WatchEvent {
                                title: format!(
                                    "{} is now {}",
                                    cur.name,
                                    describe_status_prose(&cur.status)
                                ),
                                body: format!("Was {}.", describe_status_prose(&was.status)),
                                kind: "server-state",
                            });
                        }
                        Some(_) => {}
                    }
                }
                for (id, was) in prev {
                    if !now.contains_key(id) {
                        events.push(WatchEvent {
                            title: format!("{} is gone", was.name),
                            body: format!("No longer listed on {account}."),
                            kind: "server-state",
                        });
                    }
                }
            }
            self.baseline = Some(now);
        }

        // Low prepaid credit, only on transition from above to below.
        if let Some(credit) = input.available_credit {
            let above = credit >= LOW_CREDIT_AUD;
            if self.credit_was_above == Some(true) && !above {
                events.push(WatchEvent {
                    title: "Prepaid credit is running low".to_string(),
                    body: format!("${credit:.2} AUD available on {account}."),
                    kind: "balance",
                });
            }
            self.credit_was_above = Some(above);
        }

        (summary, events)
    }
}
