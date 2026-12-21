//! 15-minute follow-up firewall job state machine (port of BLDesk's `templateJobs.ts`).
//!
//! After BinaryLane accepts a server create from a template, firewall rules can only
//! be applied once the server leaves status `"new"`. This pure state machine tracks
//! polling deadlines, History pinning to the originating profile, and transitions.

use serde::{Deserialize, Serialize};

use super::TemplateFirewallRule;
use crate::history::{
    ChangeId, ChangeOutcome, ChangePatch, ChangeSeverity, ChangeSource, ChangeTarget, HistoryStore,
    NewChange, utc_now_iso,
};

/// Maximum time to wait for a newly created server to leave `"new"` (15 minutes).
pub const TEMPLATE_JOB_TIMEOUT_SECS: u64 = 15 * 60;

/// Polling cadence while waiting for server build completion (10 seconds).
pub const TEMPLATE_JOB_POLL_INTERVAL_SECS: u64 = 10;

/// Lifecycle state of a follow-up template job.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TemplateJobStatus {
    Waiting,
    Applying,
    Done,
    Failed,
}

/// Follow-up job applying firewall rules and local tags after a server is created.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TemplateJob {
    pub id: String,
    pub template_name: String,
    pub profile_id: Option<String>,
    pub server_id: Option<i64>,
    pub server_name: String,
    pub started_at: String,
    pub started_epoch_secs: u64,
    pub timeout_secs: u64,
    pub status: TemplateJobStatus,
    pub detail: String,
    pub firewall_rules: Vec<TemplateFirewallRule>,
    pub tags: Vec<String>,
    pub change_id: Option<ChangeId>,
}

/// Next action emitted by [`TemplateJob::on_server_status`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TemplateJobAction {
    ContinueWaiting,
    ApplyFirewallRules,
    Complete,
    Fail(String),
}

/// Input parameters for starting a follow-up [`TemplateJob`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TemplateJobRequest {
    pub id: String,
    pub template_name: String,
    pub profile_id: Option<String>,
    pub server_id: Option<i64>,
    pub server_name: String,
    pub now_epoch_secs: u64,
    pub firewall_rules: Vec<TemplateFirewallRule>,
    pub tags: Vec<String>,
}

impl TemplateJob {
    /// Creates a new follow-up job for a freshly requested server.
    pub fn start(req: TemplateJobRequest) -> Self {
        let TemplateJobRequest {
            id,
            template_name,
            profile_id,
            server_id,
            server_name,
            now_epoch_secs,
            firewall_rules,
            tags,
        } = req;
        let (status, detail) = if firewall_rules.is_empty() && tags.is_empty() {
            (
                TemplateJobStatus::Done,
                "Server requested. The template had no firewall rules or tags to apply.".to_owned(),
            )
        } else if server_id.is_none() {
            (
                TemplateJobStatus::Failed,
                "BinaryLane did not return the new server’s id, so the firewall rules and tags were not applied. Set them from the server’s Firewall tab.".to_owned(),
            )
        } else if firewall_rules.is_empty() {
            (
                TemplateJobStatus::Done,
                format!("Tagged {}.", tags.join(", ")),
            )
        } else {
            (
                TemplateJobStatus::Waiting,
                format!(
                    "Waiting for {server_name} (#{}) to finish building before applying {} firewall rule{}…",
                    server_id.unwrap(),
                    firewall_rules.len(),
                    if firewall_rules.len() == 1 { "" } else { "s" }
                ),
            )
        };

        Self {
            id,
            template_name,
            profile_id,
            server_id,
            server_name,
            started_at: utc_now_iso(),
            started_epoch_secs: now_epoch_secs,
            timeout_secs: TEMPLATE_JOB_TIMEOUT_SECS,
            status,
            detail,
            firewall_rules,
            tags,
            change_id: None,
        }
    }

    /// Evaluates a polled server status against the 15-minute deadline.
    pub fn on_server_status(
        &mut self,
        server_status: &str,
        now_epoch_secs: u64,
    ) -> TemplateJobAction {
        if self.status != TemplateJobStatus::Waiting {
            return match self.status {
                TemplateJobStatus::Applying => TemplateJobAction::ApplyFirewallRules,
                TemplateJobStatus::Done => TemplateJobAction::Complete,
                TemplateJobStatus::Failed => TemplateJobAction::Fail(self.detail.clone()),
                TemplateJobStatus::Waiting => unreachable!(),
            };
        }

        if server_status != "new" {
            self.status = TemplateJobStatus::Applying;
            self.detail = format!(
                "Applying {} firewall rule{}…",
                self.firewall_rules.len(),
                if self.firewall_rules.len() == 1 {
                    ""
                } else {
                    "s"
                }
            );
            return TemplateJobAction::ApplyFirewallRules;
        }

        if now_epoch_secs.saturating_sub(self.started_epoch_secs) >= self.timeout_secs {
            let msg = "The server was still building after 15 minutes. Apply the rules from its Firewall tab.".to_owned();
            self.status = TemplateJobStatus::Failed;
            self.detail = msg.clone();
            return TemplateJobAction::Fail(msg);
        }

        self.detail = format!(
            "Server is “{server_status}”. Waiting to apply {} firewall rule{}…",
            self.firewall_rules.len(),
            if self.firewall_rules.len() == 1 {
                ""
            } else {
                "s"
            }
        );
        TemplateJobAction::ContinueWaiting
    }

    /// Records the History entry pinned to the originating profile before applying rules.
    pub fn record_apply_start(&mut self, history: &mut HistoryStore) -> Option<ChangeId> {
        let profile_id = self.profile_id.as_deref()?;
        let server_id = self.server_id?;
        let summary = if self.tags.is_empty() {
            format!("From template “{}”", self.template_name)
        } else {
            format!(
                "From template “{}”; tagged {}",
                self.template_name,
                self.tags.join(", ")
            )
        };
        let id = history.record(
            profile_id,
            NewChange {
                label: "Apply template firewall rules".to_owned(),
                target: ChangeTarget::server(server_id, self.server_name.clone()),
                severity: ChangeSeverity::Destructive,
                summary: Some(summary),
                changes: None,
                diff: None,
                action_id: None,
                outcome: ChangeOutcome::Submitted,
                detail: None,
                source: ChangeSource::Ui,
            },
        );
        self.change_id = Some(id.clone());
        Some(id)
    }

    /// Marks the job as completed and settles the pinned History entry.
    pub fn mark_done(&mut self, action_id: Option<u64>, history: &mut HistoryStore) {
        let n = self.firewall_rules.len();
        let detail = format!(
            "{n} firewall rule{} applied.",
            if n == 1 { "" } else { "s" }
        );
        self.status = TemplateJobStatus::Done;
        self.detail = detail.clone();
        if let Some(cid) = &self.change_id {
            history.update(
                cid,
                ChangePatch {
                    outcome: Some(ChangeOutcome::Completed),
                    detail: Some(detail),
                    action_id,
                    target: None,
                },
            );
        }
    }

    /// Marks the job as failed and settles the pinned History entry.
    pub fn mark_failed(&mut self, err: &str, history: &mut HistoryStore) {
        let detail = format!(
            "Firewall rules were not applied: {err}. Set them from the server’s Firewall tab."
        );
        self.status = TemplateJobStatus::Failed;
        self.detail = detail.clone();
        if let Some(cid) = &self.change_id {
            history.update(
                cid,
                ChangePatch {
                    outcome: Some(ChangeOutcome::Failed),
                    detail: Some(err.to_owned()),
                    action_id: None,
                    target: None,
                },
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_rule() -> TemplateFirewallRule {
        TemplateFirewallRule {
            action: "drop".into(),
            protocol: "all".into(),
            destination_ports: None,
            source_addresses: vec!["0.0.0.0/0".into()],
            destination_addresses: vec!["0.0.0.0/0".into()],
            description: None,
        }
    }

    #[test]
    fn waits_up_to_15_minutes_then_fails_cleanly() {
        let mut job = TemplateJob::start(TemplateJobRequest {
            id: "job-1".into(),
            template_name: "Ubuntu baseline".into(),
            profile_id: Some("acct-a".into()),
            server_id: Some(900),
            server_name: "web-1".into(),
            now_epoch_secs: 1_000,
            firewall_rules: vec![sample_rule()],
            tags: vec!["baseline".into()],
        });
        assert_eq!(job.status, TemplateJobStatus::Waiting);
        assert_eq!(
            job.on_server_status("new", 1_000 + 899),
            TemplateJobAction::ContinueWaiting
        );
        assert!(matches!(
            job.on_server_status("new", 1_000 + 900),
            TemplateJobAction::Fail(_)
        ));
        assert_eq!(job.status, TemplateJobStatus::Failed);
    }

    #[test]
    fn transitions_to_apply_and_records_history_against_originating_profile() {
        let mut history = HistoryStore::in_memory();
        let mut job = TemplateJob::start(TemplateJobRequest {
            id: "job-2".into(),
            template_name: "Docker host".into(),
            profile_id: Some("acct-origin".into()),
            server_id: Some(901),
            server_name: "docker-1".into(),
            now_epoch_secs: 1_000,
            firewall_rules: vec![sample_rule()],
            tags: vec!["docker".into()],
        });
        assert_eq!(
            job.on_server_status("active", 1_020),
            TemplateJobAction::ApplyFirewallRules
        );
        let cid = job.record_apply_start(&mut history).unwrap();
        job.mark_done(Some(555), &mut history);
        assert_eq!(job.status, TemplateJobStatus::Done);
        let rows = history.list("acct-origin", 10);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, cid);
        assert_eq!(rows[0].outcome, ChangeOutcome::Completed);
        assert_eq!(rows[0].action_id, Some(555));
        assert!(history.list("acct-other", 10).is_empty());
    }
}
