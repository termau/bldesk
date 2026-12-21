//! Local, per-profile change log (port of BLDesk's `src/renderer/src/lib/changelog.ts`
//! and `src/main/changelog.ts`).
//!
//! Entries are written when a user confirms a mutation and updated as the action
//! settles. Broadcast commands record ONLY the command text against the originating
//! profile — never remote terminal output.

use std::collections::HashMap;
use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

const MAX_PERSISTED_ENTRIES: usize = 5000;
const CHANGE_PROFILE_MAX: usize = 2000;

static ID_COUNTER: AtomicU64 = AtomicU64::new(1);

/// Unique identifier for a History entry.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ChangeId(pub String);

impl ChangeId {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ChangeId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Risk level of a confirmed mutation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ChangeSeverity {
    #[default]
    Normal,
    Destructive,
    Irreversible,
}

/// Lifecycle state of a History entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ChangeOutcome {
    /// Accepted by BinaryLane; the action may still be running.
    Submitted,
    /// Completed successfully.
    Completed,
    /// BinaryLane ran it and reported an error.
    Errored,
    /// The request itself was rejected or never reached BinaryLane.
    Failed,
    /// We stopped being able to follow it (e.g. profile switch or unmount).
    #[serde(rename = "lost")]
    LostTrack,
}

/// Resource kind targeted by a History entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ChangeTargetKind {
    Server,
    Domain,
    Vpc,
    LoadBalancer,
    SshKey,
    Account,
}

/// Numeric or string identifier for a target resource.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum TargetId {
    Number(i64),
    Text(String),
}

impl From<i64> for TargetId {
    fn from(value: i64) -> Self {
        Self::Number(value)
    }
}

impl From<u64> for TargetId {
    fn from(value: u64) -> Self {
        Self::Number(value as i64)
    }
}

impl From<String> for TargetId {
    fn from(value: String) -> Self {
        Self::Text(value)
    }
}

impl From<&str> for TargetId {
    fn from(value: &str) -> Self {
        Self::Text(value.to_owned())
    }
}

/// Resource affected by a History entry.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangeTarget {
    pub kind: ChangeTargetKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<TargetId>,
    pub name: String,
}

impl ChangeTarget {
    pub fn new(kind: ChangeTargetKind, id: Option<TargetId>, name: impl Into<String>) -> Self {
        Self {
            kind,
            id,
            name: name.into(),
        }
    }

    pub fn server(id: i64, name: impl Into<String>) -> Self {
        Self::new(ChangeTargetKind::Server, Some(TargetId::Number(id)), name)
    }
}

/// Before -> after field change shown in confirmations and History.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FieldChange {
    pub label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
}

/// Kind of line in a whole-document diff.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DiffLineKind {
    Context,
    Add,
    Remove,
}

/// Single line of a whole-document diff (e.g. firewall rule lists).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffLine {
    pub kind: DiffLineKind,
    pub text: String,
}

/// Compact summary of additions and removals in a diff.
pub fn summarise_diff(diff: &[DiffLine]) -> String {
    let added = diff.iter().filter(|l| l.kind == DiffLineKind::Add).count();
    let removed = diff
        .iter()
        .filter(|l| l.kind == DiffLineKind::Remove)
        .count();
    match (added, removed) {
        (0, 0) => "no changes".to_owned(),
        (a, 0) => format!("+{a}"),
        (0, r) => format!("−{r}"),
        (a, r) => format!("+{a} / −{r}"),
    }
}

/// Origin of a confirmed mutation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ChangeSource {
    #[default]
    Ui,
    Palette,
}

/// Persisted History entry for a single profile.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryEntry {
    pub id: ChangeId,
    /// RFC 3339 UTC timestamp when confirmed.
    pub at: String,
    pub profile_id: String,
    /// Human-readable verb phrase: e.g. "Rebuild Server OS".
    pub label: String,
    pub target: ChangeTarget,
    pub severity: ChangeSeverity,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub changes: Option<Vec<FieldChange>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub diff: Option<Vec<DiffLine>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub action_id: Option<u64>,
    pub outcome: ChangeOutcome,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    pub source: ChangeSource,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub settled_at: Option<String>,
}

/// Input used when appending a new entry to [`HistoryStore`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewChange {
    pub label: String,
    pub target: ChangeTarget,
    pub severity: ChangeSeverity,
    pub summary: Option<String>,
    pub changes: Option<Vec<FieldChange>>,
    pub diff: Option<Vec<DiffLine>>,
    pub action_id: Option<u64>,
    pub outcome: ChangeOutcome,
    pub detail: Option<String>,
    pub source: ChangeSource,
}

impl NewChange {
    pub fn submitted(
        label: impl Into<String>,
        target: ChangeTarget,
        severity: ChangeSeverity,
    ) -> Self {
        Self {
            label: label.into(),
            target,
            severity,
            summary: None,
            changes: None,
            diff: None,
            action_id: None,
            outcome: ChangeOutcome::Submitted,
            detail: None,
            source: ChangeSource::Ui,
        }
    }
}

/// Patch applied to an existing History entry.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ChangePatch {
    pub outcome: Option<ChangeOutcome>,
    pub detail: Option<String>,
    pub action_id: Option<u64>,
    pub target: Option<ChangeTarget>,
}

/// Local, per-profile History store with optional JSONL disk backing.
#[derive(Debug, Default)]
pub struct HistoryStore {
    entries_by_profile: HashMap<String, Vec<HistoryEntry>>,
    /// Maps each recorded `ChangeId` to its originating `profile_id` so late
    /// settlements always update the originating profile even after switching.
    change_profile: HashMap<String, String>,
    insertion_order: Vec<String>,
    disk_dir: Option<PathBuf>,
}

impl HistoryStore {
    /// Creates an in-memory History store.
    pub fn in_memory() -> Self {
        Self::default()
    }

    /// Creates a History store backed by `<base_dir>/changelog/<profile>.jsonl`.
    pub fn with_data_dir(base_dir: impl AsRef<Path>) -> Self {
        let dir = base_dir.as_ref().join("changelog");
        Self {
            disk_dir: Some(dir),
            ..Self::default()
        }
    }

    /// Records a change against `profile_id` and returns its [`ChangeId`].
    pub fn record(&mut self, profile_id: &str, change: NewChange) -> ChangeId {
        self.ensure_loaded(profile_id);
        let id = next_change_id();
        let entry = HistoryEntry {
            id: id.clone(),
            at: utc_now_iso(),
            profile_id: profile_id.to_owned(),
            label: change.label,
            target: change.target,
            severity: change.severity,
            summary: change.summary,
            changes: change.changes,
            diff: change.diff,
            action_id: change.action_id,
            outcome: change.outcome,
            detail: change.detail,
            source: change.source,
            settled_at: if change.outcome == ChangeOutcome::Submitted {
                None
            } else {
                Some(utc_now_iso())
            },
        };

        self.track_profile(&id.0, profile_id);
        self.append_disk(profile_id, &entry);
        let list = self
            .entries_by_profile
            .entry(profile_id.to_owned())
            .or_default();
        list.push(entry);
        if list.len() > MAX_PERSISTED_ENTRIES {
            let excess = list.len() - MAX_PERSISTED_ENTRIES;
            list.drain(0..excess);
            self.rewrite_disk(profile_id);
        }
        id
    }

    /// Logs a broadcast command text against the originating profile.
    ///
    /// Security invariant: ONLY the command text and target names are recorded;
    /// remote terminal output MUST never be passed to or stored in History.
    pub fn record_broadcast_command(
        &mut self,
        profile_id: &str,
        target_names: &[String],
        command: &str,
        source: ChangeSource,
    ) -> ChangeId {
        let summary = format!(
            "Targets: {}. Command: {}",
            if target_names.is_empty() {
                "none".to_owned()
            } else {
                target_names.join(", ")
            },
            command
        );
        self.record(
            profile_id,
            NewChange {
                label: "Broadcast SSH command".to_owned(),
                target: ChangeTarget::new(
                    ChangeTargetKind::Account,
                    None,
                    if target_names.len() == 1 {
                        target_names[0].clone()
                    } else {
                        format!("{} servers", target_names.len())
                    },
                ),
                severity: ChangeSeverity::Destructive,
                summary: Some(summary),
                changes: None,
                diff: None,
                action_id: None,
                outcome: ChangeOutcome::Submitted,
                detail: None,
                source,
            },
        )
    }

    /// Updates a previously recorded entry in its originating profile.
    ///
    /// Returns `true` if the entry was found and updated.
    pub fn update(&mut self, id: &ChangeId, patch: ChangePatch) -> bool {
        let Some(profile_id) = self.change_profile.get(&id.0).cloned() else {
            return false;
        };
        self.update_for_profile(&profile_id, id, patch)
    }

    /// Updates an entry explicitly scoped to `profile_id` (enforcing per-profile isolation).
    pub fn update_for_profile(
        &mut self,
        profile_id: &str,
        id: &ChangeId,
        patch: ChangePatch,
    ) -> bool {
        self.ensure_loaded(profile_id);
        let Some(list) = self.entries_by_profile.get_mut(profile_id) else {
            return false;
        };
        let Some(entry) = list.iter_mut().find(|e| e.id == *id) else {
            return false;
        };
        if let Some(outcome) = patch.outcome {
            entry.outcome = outcome;
            entry.settled_at = Some(utc_now_iso());
        }
        if patch.detail.is_some() {
            entry.detail = patch.detail;
        }
        if patch.action_id.is_some() {
            entry.action_id = patch.action_id;
        }
        if let Some(target) = patch.target {
            entry.target = target;
        }
        self.rewrite_disk(profile_id);
        true
    }

    /// Marks every still-`Submitted` entry in `profile_id` as `LostTrack`.
    /// Used on profile switch or teardown so orphaned entries never stay `Submitted` forever.
    pub fn close_pending_as_lost(&mut self, profile_id: &str, reason: &str) -> usize {
        self.ensure_loaded(profile_id);
        let now = utc_now_iso();
        let mut count = 0;
        if let Some(list) = self.entries_by_profile.get_mut(profile_id) {
            for entry in list.iter_mut() {
                if entry.outcome == ChangeOutcome::Submitted {
                    entry.outcome = ChangeOutcome::LostTrack;
                    entry.detail = Some(reason.to_owned());
                    entry.settled_at = Some(now.clone());
                    count += 1;
                }
            }
        }
        if count > 0 {
            self.rewrite_disk(profile_id);
        }
        count
    }

    /// Lists entries for `profile_id`, newest first, capped at `limit`.
    pub fn list(&self, profile_id: &str, limit: usize) -> Vec<HistoryEntry> {
        let entries = if let Some(list) = self.entries_by_profile.get(profile_id) {
            list.clone()
        } else {
            self.read_disk(profile_id)
        };
        let mut sorted = entries;
        // Preserve reverse chronological order; break ties by reverse insertion order.
        sorted.reverse();
        sorted.sort_by(|a, b| b.at.cmp(&a.at));
        sorted.truncate(limit);
        sorted
    }

    /// Returns the originating profile for a recorded `ChangeId`, if known in memory.
    pub fn profile_for(&self, id: &ChangeId) -> Option<&str> {
        self.change_profile.get(&id.0).map(String::as_str)
    }

    /// Clears all History entries for `profile_id`, leaving other profiles untouched.
    pub fn clear(&mut self, profile_id: &str) {
        self.entries_by_profile.remove(profile_id);
        self.change_profile.retain(|_, p| p != profile_id);
        if let Some(path) = self.profile_file(profile_id) {
            let _ = fs::remove_file(path);
        }
    }

    fn track_profile(&mut self, change_id: &str, profile_id: &str) {
        self.change_profile
            .insert(change_id.to_owned(), profile_id.to_owned());
        self.insertion_order.push(change_id.to_owned());
        if self.insertion_order.len() > CHANGE_PROFILE_MAX {
            let oldest = self.insertion_order.remove(0);
            self.change_profile.remove(&oldest);
        }
    }

    fn profile_file(&self, profile_id: &str) -> Option<PathBuf> {
        let dir = self.disk_dir.as_ref()?;
        let safe: String = profile_id
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-') {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        Some(dir.join(format!("{safe}.jsonl")))
    }

    fn ensure_loaded(&mut self, profile_id: &str) {
        if self.entries_by_profile.contains_key(profile_id) {
            return;
        }
        let loaded = self.read_disk(profile_id);
        for entry in &loaded {
            self.track_profile(&entry.id.0, profile_id);
        }
        self.entries_by_profile
            .insert(profile_id.to_owned(), loaded);
    }

    fn read_disk(&self, profile_id: &str) -> Vec<HistoryEntry> {
        let Some(path) = self.profile_file(profile_id) else {
            return Vec::new();
        };
        let Ok(content) = fs::read_to_string(path) else {
            return Vec::new();
        };
        content
            .lines()
            .filter(|l| !l.trim().is_empty())
            .filter_map(|line| serde_json::from_str::<HistoryEntry>(line).ok())
            .collect()
    }

    fn append_disk(&self, profile_id: &str, entry: &HistoryEntry) {
        let Some(path) = self.profile_file(profile_id) else {
            return;
        };
        if let Some(parent) = path.parent() {
            let _ = ensure_owner_dir(parent);
        }
        let Ok(json) = serde_json::to_string(entry) else {
            return;
        };
        let mut opts = OpenOptions::new();
        opts.create(true).append(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        if let Ok(mut file) = opts.open(&path) {
            let _ = writeln!(file, "{json}");
        }
    }

    fn rewrite_disk(&self, profile_id: &str) {
        let Some(path) = self.profile_file(profile_id) else {
            return;
        };
        let Some(list) = self.entries_by_profile.get(profile_id) else {
            return;
        };
        if let Some(parent) = path.parent() {
            let _ = ensure_owner_dir(parent);
        }
        let mut buf = String::new();
        for entry in list {
            if let Ok(json) = serde_json::to_string(entry) {
                buf.push_str(&json);
                buf.push('\n');
            }
        }
        let _ = write_owner_file_atomic(&path, buf.as_bytes());
    }
}

fn next_change_id() -> ChangeId {
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let seq = ID_COUNTER.fetch_add(1, Ordering::Relaxed);
    ChangeId(format!("chg_{millis:x}_{seq:x}"))
}

pub(crate) fn ensure_owner_dir(dir: &Path) -> std::io::Result<()> {
    fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
    }
    Ok(())
}

pub(crate) fn write_owner_file_atomic(path: &Path, data: &[u8]) -> std::io::Result<()> {
    let seq = ID_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp = path.with_extension(format!("tmp-{}-{seq}", std::process::id()));
    let mut opts = OpenOptions::new();
    opts.create(true).truncate(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    {
        let mut file = opts.open(&tmp)?;
        file.write_all(data)?;
        let _ = file.sync_all();
    }
    if let Err(err) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

/// Returns the current UTC wall-clock time as RFC 3339 (`YYYY-MM-DDTHH:MM:SS.sssZ`).
pub(crate) fn utc_now_iso() -> String {
    let dur = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    format_unix_millis_iso(dur.as_millis() as i64)
}

/// Formats Unix epoch milliseconds as RFC 3339 UTC using Howard Hinnant's civil-from-days formula.
pub(crate) fn format_unix_millis_iso(unix_millis: i64) -> String {
    let secs = unix_millis.div_euclid(1000);
    let millis = unix_millis.rem_euclid(1000);
    let days = secs.div_euclid(86_400);
    let sod = secs.rem_euclid(86_400);

    let hour = sod / 3600;
    let minute = (sod % 3600) / 60;
    let second = sod % 60;

    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };

    format!("{y:04}-{m:02}-{d:02}T{hour:02}:{minute:02}:{second:02}.{millis:03}Z")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_known_unix_epoch_timestamps() {
        assert_eq!(format_unix_millis_iso(0), "1970-01-01T00:00:00.000Z");
        assert_eq!(
            format_unix_millis_iso(1_767_225_600_123),
            "2026-01-01T00:00:00.123Z"
        );
    }

    #[test]
    fn per_profile_isolation_and_originating_profile_updates() {
        let mut store = HistoryStore::in_memory();
        let a = store.record(
            "profile-a",
            NewChange::submitted(
                "Reboot",
                ChangeTarget::server(8100, "web-1"),
                ChangeSeverity::Destructive,
            ),
        );
        let b = store.record(
            "profile-b",
            NewChange::submitted(
                "Power on",
                ChangeTarget::server(8100, "web-1"),
                ChangeSeverity::Normal,
            ),
        );

        assert_eq!(store.list("profile-a", 10).len(), 1);
        assert_eq!(store.list("profile-b", 10).len(), 1);
        assert_eq!(store.list("profile-a", 10)[0].id, a);
        assert_eq!(store.list("profile-b", 10)[0].id, b);

        // Updating via ChangeId always targets originating profile.
        assert!(store.update(
            &a,
            ChangePatch {
                outcome: Some(ChangeOutcome::Completed),
                detail: Some("Server is running.".to_owned()),
                action_id: Some(73001),
                target: None,
            }
        ));
        // Wrong profile cannot mutate another profile's entry.
        assert!(!store.update_for_profile(
            "profile-b",
            &a,
            ChangePatch {
                outcome: Some(ChangeOutcome::Errored),
                ..Default::default()
            }
        ));

        let a_row = &store.list("profile-a", 10)[0];
        let b_row = &store.list("profile-b", 10)[0];
        assert_eq!(a_row.outcome, ChangeOutcome::Completed);
        assert_eq!(a_row.action_id, Some(73001));
        assert_eq!(a_row.detail.as_deref(), Some("Server is running."));
        assert!(a_row.settled_at.is_some());
        assert_eq!(b_row.outcome, ChangeOutcome::Submitted);
    }

    #[test]
    fn close_pending_marks_only_submitted_entries_as_lost_in_originating_profile() {
        let mut store = HistoryStore::in_memory();
        let done = store.record(
            "p1",
            NewChange::submitted(
                "Reboot",
                ChangeTarget::server(1, "a"),
                ChangeSeverity::Normal,
            ),
        );
        let _pending = store.record(
            "p1",
            NewChange::submitted(
                "Rebuild",
                ChangeTarget::server(2, "b"),
                ChangeSeverity::Irreversible,
            ),
        );
        let _other = store.record(
            "p2",
            NewChange::submitted(
                "Reboot",
                ChangeTarget::server(3, "c"),
                ChangeSeverity::Normal,
            ),
        );
        store.update(
            &done,
            ChangePatch {
                outcome: Some(ChangeOutcome::Completed),
                ..Default::default()
            },
        );

        let closed = store.close_pending_as_lost("p1", "App stopped following on profile switch.");
        assert_eq!(closed, 1);

        let p1 = store.list("p1", 10);
        assert!(p1.iter().any(|e| e.outcome == ChangeOutcome::Completed));
        assert!(p1.iter().any(|e| e.outcome == ChangeOutcome::LostTrack));
        assert_eq!(store.list("p2", 10)[0].outcome, ChangeOutcome::Submitted);
    }

    #[test]
    fn broadcast_command_logs_only_command_text_against_originating_profile() {
        let mut store = HistoryStore::in_memory();
        let targets = vec!["web-1".to_owned(), "web-2".to_owned()];
        let id = store.record_broadcast_command("p-ops", &targets, "uptime", ChangeSource::Palette);
        let rows = store.list("p-ops", 10);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, id);
        assert_eq!(rows[0].source, ChangeSource::Palette);
        assert!(rows[0].summary.as_deref().unwrap().contains("uptime"));
        assert_eq!(store.list("other", 10).len(), 0);
    }

    #[test]
    fn jsonl_persistence_round_trips_and_skips_torn_lines() {
        let tmp = std::env::temp_dir().join(format!("bldesk_hist_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        {
            let mut store = HistoryStore::with_data_dir(&tmp);
            let id = store.record(
                "acct/1",
                NewChange::submitted(
                    "Delete rule",
                    ChangeTarget::server(99, "edge"),
                    ChangeSeverity::Destructive,
                ),
            );
            store.update(
                &id,
                ChangePatch {
                    outcome: Some(ChangeOutcome::Failed),
                    detail: Some("HTTP 422".to_owned()),
                    ..Default::default()
                },
            );
        }
        // Append a torn line to verify recovery.
        let file = tmp.join("changelog").join("acct_1.jsonl");
        let mut f = OpenOptions::new().append(true).open(&file).unwrap();
        writeln!(f, "{{torn json").unwrap();

        let reloaded = HistoryStore::with_data_dir(&tmp);
        let rows = reloaded.list("acct/1", 10);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].outcome, ChangeOutcome::Failed);
        assert_eq!(rows[0].detail.as_deref(), Some("HTTP 422"));

        let _ = fs::remove_dir_all(&tmp);
    }
}
