//! Confirmation gates and unforgeable mutation tokens (port of BLDesk's
//! `src/renderer/src/context/ConfirmContext.tsx` and `AGENTS.md` mutation rules).
//!
//! `ConfirmedMutationToken`, `ReviewedCreateServer`, and `ReviewedPalettePlan`
//! all have **private** constructors — the only way to obtain one is through
//! [`ConfirmGate`]. This makes unconfirmed mutating API calls a compile-time error.

use serde::{Deserialize, Serialize};
use thiserror::Error;

pub use crate::history::{
    ChangeId, ChangeOutcome, ChangePatch, ChangeSeverity as Severity, ChangeSource, ChangeTarget,
    ChangeTargetKind, DiffLine, DiffLineKind, FieldChange, HistoryEntry, HistoryStore, NewChange,
    TargetId, summarise_diff,
};

/// Proof that a mutating API action passed explicit confirmation (and History logging when requested).
#[derive(Debug)]
pub struct ConfirmedMutationToken(());

/// Proof that a Create Server request passed the Create Server review form (FEATURES.md #5).
#[derive(Debug)]
pub struct ReviewedCreateServer(());

/// Proof that a command palette batch passed target-list review (FEATURES.md #4/#5).
#[derive(Debug)]
pub struct ReviewedPalettePlan(());

/// Optional "why are you doing this?" prompt inside the confirm dialog.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfirmReasonSpec {
    pub label: String,
    pub options: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail_placeholder: Option<String>,
    #[serde(default)]
    pub require_detail_for: Vec<String>,
}

/// Optional side action shown inside the confirm dialog (e.g. "Copy the zone file first").
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfirmExtraAction {
    pub label: String,
    pub action_id: String,
}

/// Request presented to the single shared confirm dialog before any mutation.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfirmRequest {
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(default)]
    pub notes: Vec<String>,
    #[serde(default)]
    pub changes: Vec<FieldChange>,
    #[serde(default)]
    pub diff: Vec<DiffLine>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub type_to_confirm: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<ConfirmReasonSpec>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub extra_action: Option<ConfirmExtraAction>,
    pub log: bool,
    #[serde(default)]
    pub severity: Severity,
    #[serde(default)]
    pub source: ChangeSource,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub confirm_label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub help_slug: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target: Option<ChangeTarget>,
}

impl ConfirmRequest {
    /// Creates a minimal confirmation request with `log: true` and `Severity::Normal`.
    pub fn new(title: impl Into<String>, target_name: impl Into<String>) -> Self {
        let name = target_name.into();
        Self {
            title: title.into(),
            summary: None,
            notes: Vec::new(),
            changes: Vec::new(),
            diff: Vec::new(),
            type_to_confirm: None,
            reason: None,
            extra_action: None,
            log: true,
            severity: Severity::Normal,
            source: ChangeSource::Ui,
            confirm_label: None,
            help_slug: None,
            profile_id: None,
            target_name: Some(name),
            target: None,
        }
    }

    pub fn severity(mut self, severity: Severity) -> Self {
        self.severity = severity;
        self
    }

    pub fn summary(mut self, summary: impl Into<String>) -> Self {
        self.summary = Some(summary.into());
        self
    }

    pub fn profile(mut self, profile_id: impl Into<String>) -> Self {
        self.profile_id = Some(profile_id.into());
        self
    }

    pub fn target(mut self, target: ChangeTarget) -> Self {
        self.target_name = Some(target.name.clone());
        self.target = Some(target);
        self
    }

    pub fn type_to_confirm(mut self, expected: impl Into<String>) -> Self {
        self.type_to_confirm = Some(expected.into());
        self
    }

    pub fn log(mut self, enabled: bool) -> Self {
        self.log = enabled;
        self
    }

    pub fn notes(mut self, notes: Vec<String>) -> Self {
        self.notes = notes;
        self
    }

    pub fn changes(mut self, changes: Vec<FieldChange>) -> Self {
        self.changes = changes;
        self
    }

    pub fn diff(mut self, diff: Vec<DiffLine>) -> Self {
        self.diff = diff;
        self
    }

    pub fn reason(mut self, reason: ConfirmReasonSpec) -> Self {
        self.reason = Some(reason);
        self
    }

    pub fn extra_action(mut self, label: impl Into<String>, action_id: impl Into<String>) -> Self {
        self.extra_action = Some(ConfirmExtraAction {
            label: label.into(),
            action_id: action_id.into(),
        });
        self
    }

    /// Returns the text the user must type to approve this request, if any.
    ///
    /// Explicit `type_to_confirm` always applies; `Irreversible` requests require
    /// typing the target's name when `type_to_confirm` is not set.
    pub fn required_confirmation_text(&self) -> Option<&str> {
        if let Some(explicit) = self.type_to_confirm.as_deref() {
            return Some(explicit);
        }
        if self.severity == Severity::Irreversible {
            return self
                .target_name
                .as_deref()
                .or_else(|| self.target.as_ref().map(|t| t.name.as_str()));
        }
        None
    }

    /// Whether focus should land on Cancel first (destructive/irreversible without text/reason gate).
    pub fn cancel_focused_first(&self) -> bool {
        self.severity != Severity::Normal
            && self.required_confirmation_text().is_none()
            && self.reason.is_none()
    }
}

/// Reasons [`ConfirmGate`] refuses to mint a mutation token.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum ConfirmError {
    #[error("Irreversible confirmation requires a target name or explicit type_to_confirm text.")]
    MissingTargetName,
    #[error("Typed confirmation did not match \"{expected}\".")]
    TypeToConfirmMismatch { expected: String, got: String },
    #[error("Reason \"{choice}\" requires additional detail.")]
    ReasonDetailRequired { choice: String },
    #[error("A profile_id is required when recording a change in History.")]
    MissingProfileId,
    #[error("A reviewed palette plan must include at least one target.")]
    EmptyTargets,
}

/// Sole authority allowed to mint [`ConfirmedMutationToken`],
/// [`ReviewedCreateServer`], and [`ReviewedPalettePlan`].
pub struct ConfirmGate;

impl ConfirmGate {
    /// Validates a confirmation request (enforcing exact typed confirmation for
    /// `Irreversible` requests), writes a [`HistoryEntry`] when `req.log == true`,
    /// and returns an unforgeable [`ConfirmedMutationToken`].
    pub fn approve(
        req: &ConfirmRequest,
        typed_input: Option<&str>,
        history: &mut HistoryStore,
    ) -> Result<(ConfirmedMutationToken, Option<ChangeId>), ConfirmError> {
        let (token, change_id, _) =
            Self::approve_with_reason(req, typed_input, None, None, history)?;
        Ok((token, change_id))
    }

    /// Same as [`ConfirmGate::approve`], plus optional reason selection/detail
    /// appended to the recorded History summary.
    pub fn approve_with_reason(
        req: &ConfirmRequest,
        typed_input: Option<&str>,
        reason_choice: Option<&str>,
        reason_detail: Option<&str>,
        history: &mut HistoryStore,
    ) -> Result<(ConfirmedMutationToken, Option<ChangeId>, Option<String>), ConfirmError> {
        // 1. Enforce exact typed confirmation when required.
        if req.severity == Severity::Irreversible && req.required_confirmation_text().is_none() {
            return Err(ConfirmError::MissingTargetName);
        }
        if let Some(expected) = req.required_confirmation_text() {
            let got = typed_input.unwrap_or("").trim();
            if got != expected.trim() {
                return Err(ConfirmError::TypeToConfirmMismatch {
                    expected: expected.to_owned(),
                    got: got.to_owned(),
                });
            }
        }

        // 2. Compose & validate optional reason.
        let composed_reason = if let Some(spec) = &req.reason {
            let choice = reason_choice
                .or_else(|| spec.options.first().map(String::as_str))
                .unwrap_or("")
                .trim();
            let detail = reason_detail.unwrap_or("").trim();
            let detail_needed = spec.require_detail_for.iter().any(|opt| opt == choice);
            if detail_needed && detail.is_empty() {
                return Err(ConfirmError::ReasonDetailRequired {
                    choice: choice.to_owned(),
                });
            }
            if detail_needed {
                Some(detail.to_owned())
            } else if !detail.is_empty() {
                Some(format!("{choice}: {detail}"))
            } else if !choice.is_empty() {
                Some(choice.to_owned())
            } else {
                None
            }
        } else {
            None
        };

        // 3. Write History entry whenever `log == true`.
        let change_id = if req.log {
            let profile_id = req
                .profile_id
                .as_deref()
                .filter(|p| !p.trim().is_empty())
                .ok_or(ConfirmError::MissingProfileId)?;
            let target = req.target.clone().unwrap_or_else(|| {
                let name = req.target_name.clone().unwrap_or_else(|| req.title.clone());
                ChangeTarget::new(ChangeTargetKind::Account, None, name)
            });
            let mut summary_parts = Vec::new();
            if let Some(s) = &req.summary
                && !s.trim().is_empty()
            {
                summary_parts.push(s.trim().to_owned());
            }
            if let Some(r) = &composed_reason {
                summary_parts.push(format!("Reason: {r}"));
            }
            let summary = if summary_parts.is_empty() {
                None
            } else {
                Some(summary_parts.join(" "))
            };
            let id = history.record(
                profile_id,
                NewChange {
                    label: req.title.clone(),
                    target,
                    severity: req.severity,
                    summary,
                    changes: (!req.changes.is_empty()).then(|| req.changes.clone()),
                    diff: (!req.diff.is_empty()).then(|| req.diff.clone()),
                    action_id: None,
                    outcome: ChangeOutcome::Submitted,
                    detail: None,
                    source: req.source,
                },
            );
            Some(id)
        } else {
            None
        };

        Ok((ConfirmedMutationToken(()), change_id, composed_reason))
    }

    /// Mints a [`ReviewedCreateServer`] token after the Create Server review form
    /// submits, recording the creation in History (documented exception in `FEATURES.md` #5).
    pub fn approve_create_server(
        server_name: &str,
        summary: &str,
        changes: Vec<FieldChange>,
        profile_id: &str,
        history: &mut HistoryStore,
    ) -> Result<(ReviewedCreateServer, ChangeId), ConfirmError> {
        if profile_id.trim().is_empty() {
            return Err(ConfirmError::MissingProfileId);
        }
        let name = server_name.trim();
        if name.is_empty() {
            return Err(ConfirmError::MissingTargetName);
        }
        let id = history.record(
            profile_id,
            NewChange {
                label: "Create server".to_owned(),
                target: ChangeTarget::new(ChangeTargetKind::Server, None, name),
                severity: Severity::Normal,
                summary: (!summary.trim().is_empty()).then(|| summary.trim().to_owned()),
                changes: (!changes.is_empty()).then_some(changes),
                diff: None,
                action_id: None,
                outcome: ChangeOutcome::Submitted,
                detail: None,
                source: ChangeSource::Ui,
            },
        );
        Ok((ReviewedCreateServer(()), id))
    }

    /// Mints a [`ReviewedPalettePlan`] token after the user reviews a palette
    /// target list (documented pattern in `FEATURES.md` #4/#5).
    pub fn approve_palette_plan(
        verb_label: &str,
        target_names: &[String],
        summary: &str,
        severity: Severity,
        typed_input: Option<&str>,
        profile_id: &str,
        history: &mut HistoryStore,
    ) -> Result<(ReviewedPalettePlan, ChangeId), ConfirmError> {
        if target_names.is_empty() {
            return Err(ConfirmError::EmptyTargets);
        }
        if profile_id.trim().is_empty() {
            return Err(ConfirmError::MissingProfileId);
        }
        if severity == Severity::Irreversible {
            let expected = target_names.join(", ");
            let got = typed_input.unwrap_or("").trim();
            if got != expected {
                return Err(ConfirmError::TypeToConfirmMismatch {
                    expected,
                    got: got.to_owned(),
                });
            }
        }
        let target_label = if target_names.len() == 1 {
            target_names[0].clone()
        } else {
            format!("{} servers", target_names.len())
        };
        let full_summary = if summary.trim().is_empty() {
            format!("Targets: {}", target_names.join(", "))
        } else {
            format!("{} Targets: {}", summary.trim(), target_names.join(", "))
        };
        let id = history.record(
            profile_id,
            NewChange {
                label: verb_label.to_owned(),
                target: ChangeTarget::new(ChangeTargetKind::Server, None, target_label),
                severity,
                summary: Some(full_summary),
                changes: None,
                diff: None,
                action_id: None,
                outcome: ChangeOutcome::Submitted,
                detail: None,
                source: ChangeSource::Palette,
            },
        );
        Ok((ReviewedPalettePlan(()), id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn irreversible_requires_exact_typed_target_name() {
        let mut history = HistoryStore::in_memory();
        let req = ConfirmRequest::new("Cancel server", "prod-web-1")
            .severity(Severity::Irreversible)
            .profile("p1")
            .target(ChangeTarget::server(42, "prod-web-1"));

        assert!(ConfirmGate::approve(&req, None, &mut history).is_err());
        assert!(ConfirmGate::approve(&req, Some("PROD-WEB-1"), &mut history).is_err());
        assert!(ConfirmGate::approve(&req, Some("prod-web-2"), &mut history).is_err());
        assert!(history.list("p1", 10).is_empty());

        let (_token, change_id) =
            ConfirmGate::approve(&req, Some("  prod-web-1  "), &mut history).unwrap();
        let id = change_id.expect("log == true must record a History entry");
        let rows = history.list("p1", 10);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, id);
        assert_eq!(rows[0].severity, Severity::Irreversible);
    }

    #[test]
    fn normal_and_destructive_cancel_focus_and_unlogged_behavior() {
        let mut history = HistoryStore::in_memory();
        let normal = ConfirmRequest::new("Power on", "web-1").log(false);
        assert!(!normal.cancel_focused_first());
        let (_token, id) = ConfirmGate::approve(&normal, None, &mut history).unwrap();
        assert!(id.is_none());

        let destructive = ConfirmRequest::new("Power off", "web-1")
            .severity(Severity::Destructive)
            .profile("p1");
        assert!(destructive.cancel_focused_first());
        let (_token, id) = ConfirmGate::approve(&destructive, None, &mut history).unwrap();
        assert!(id.is_some());
    }

    #[test]
    fn reason_requires_detail_when_configured() {
        let mut history = HistoryStore::in_memory();
        let req = ConfirmRequest::new("Cancel server", "db-1")
            .profile("p1")
            .reason(ConfirmReasonSpec {
                label: "Why?".to_owned(),
                options: vec!["Cost".to_owned(), "Other".to_owned()],
                detail_placeholder: None,
                require_detail_for: vec!["Other".to_owned()],
            });

        assert!(matches!(
            ConfirmGate::approve_with_reason(&req, None, Some("Other"), Some("   "), &mut history),
            Err(ConfirmError::ReasonDetailRequired { .. })
        ));
        let (_tok, cid, reason) = ConfirmGate::approve_with_reason(
            &req,
            None,
            Some("Other"),
            Some("Consolidating clusters"),
            &mut history,
        )
        .unwrap();
        assert_eq!(reason.as_deref(), Some("Consolidating clusters"));
        let entry = history.list("p1", 10).into_iter().next().unwrap();
        assert_eq!(entry.id, cid.unwrap());
        assert!(
            entry
                .summary
                .unwrap()
                .contains("Reason: Consolidating clusters")
        );
    }

    #[test]
    fn create_server_and_palette_plan_gates() {
        let mut history = HistoryStore::in_memory();
        let (_tok, id) = ConfirmGate::approve_create_server(
            "api-01",
            "std-2vcpu in syd",
            vec![FieldChange {
                label: "Plan".to_owned(),
                from: None,
                to: Some("std-2vcpu".to_owned()),
            }],
            "p1",
            &mut history,
        )
        .unwrap();
        assert_eq!(history.list("p1", 10)[0].id, id);

        let targets = vec!["web-1".to_owned(), "web-2".to_owned()];
        assert!(matches!(
            ConfirmGate::approve_palette_plan(
                "Reboot",
                &[],
                "",
                Severity::Destructive,
                None,
                "p1",
                &mut history
            ),
            Err(ConfirmError::EmptyTargets)
        ));
        let (_ptok, pid) = ConfirmGate::approve_palette_plan(
            "Reboot",
            &targets,
            "Batch reboot",
            Severity::Destructive,
            None,
            "p1",
            &mut history,
        )
        .unwrap();
        let entry = history
            .list("p1", 10)
            .into_iter()
            .find(|e| e.id == pid)
            .unwrap();
        assert_eq!(entry.source, ChangeSource::Palette);
        assert!(entry.summary.unwrap().contains("web-1, web-2"));
    }
}
