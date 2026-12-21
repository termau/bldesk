//! In-app failure notification store, notification mute settings, dialog layer
//! stack, and Enter-key guard (port of BLDesk's `failures.ts`, `notifications.ts`,
//! `dialogLayer.ts`, and `enterKey.ts`).

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Maximum failures kept on screen at once (oldest dropped first).
pub const MAX_FAILURES: usize = 5;

/// Single failure notification shown in the active dialog or window corner.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Failure {
    pub id: u64,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    pub count: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct DialogScope {
    token: u64,
    floor: u64,
}

/// Normalises an error message into readable text, or `"Unknown error"` if blank.
pub fn reason_of(reason: Option<&str>) -> Option<String> {
    let raw = reason?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        Some("Unknown error".to_owned())
    } else {
        Some(trimmed.to_owned())
    }
}

/// In-app failure notification store with dialog ownership scoping.
#[derive(Clone, Debug, Default)]
pub struct FailureStore {
    failures: Vec<Failure>,
    scopes: Vec<DialogScope>,
    next_id: u64,
}

impl FailureStore {
    pub fn new() -> Self {
        Self {
            failures: Vec::new(),
            scopes: Vec::new(),
            next_id: 1,
        }
    }

    /// Raises a failure. Repeats of an identical visible failure bump its count
    /// and move it to the newest id so it appears in the currently open dialog.
    pub fn notify(
        &mut self,
        title: impl Into<String>,
        reason: Option<&str>,
        note: Option<String>,
        code: Option<String>,
    ) -> u64 {
        let title = title.into();
        let detail = reason_of(reason);
        let id = self.next_id;
        self.next_id += 1;

        if let Some(pos) = self.failures.iter().position(|f| {
            f.title == title && f.detail == detail && f.note == note && f.code == code
        }) {
            let mut prev = self.failures.remove(pos);
            prev.id = id;
            prev.count += 1;
            self.failures.push(prev);
        } else {
            self.failures.push(Failure {
                id,
                title,
                detail,
                note,
                code,
                count: 1,
            });
            if self.failures.len() > MAX_FAILURES {
                let drop_count = self.failures.len() - MAX_FAILURES;
                self.failures.drain(0..drop_count);
            }
        }
        id
    }

    /// Dismisses a failure by id. Returns `true` if a failure was removed.
    pub fn dismiss(&mut self, id: u64) -> bool {
        let before = self.failures.len();
        self.failures.retain(|f| f.id != id);
        self.failures.len() != before
    }

    /// Drops every failure (e.g. on profile switch).
    pub fn clear(&mut self) {
        self.failures.clear();
    }

    /// Every failure currently held.
    pub fn all(&self) -> &[Failure] {
        &self.failures
    }

    /// Failures shown in the window corner (empty while any dialog is open).
    pub fn floating(&self) -> &[Failure] {
        if self.scopes.is_empty() {
            &self.failures
        } else {
            &[]
        }
    }

    /// Opens a dialog scope owning failures raised from now until it closes.
    pub fn enter_dialog(&mut self, token: u64) {
        self.scopes.push(DialogScope {
            token,
            floor: self.next_id,
        });
    }

    /// Closes a dialog scope; its failures fall back to the dialog beneath or the corner.
    pub fn leave_dialog(&mut self, token: u64) {
        self.scopes.retain(|s| s.token != token);
    }

    /// Failures displayed inside `token` (non-empty only while `token` is the top dialog).
    pub fn for_dialog(&self, token: u64) -> Vec<&Failure> {
        let Some(top) = self.scopes.last() else {
            return Vec::new();
        };
        if top.token != token {
            return Vec::new();
        }
        self.failures.iter().filter(|f| f.id >= top.floor).collect()
    }
}

// ---------------------------------------------------------------------------
// Notification mute settings (port of src/shared/notifications.ts)
// ---------------------------------------------------------------------------

/// Kinds of desktop notifications BLDesk emits.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum NotificationKind {
    ServerState,
    Action,
    Balance,
    #[default]
    General,
    Update,
}

/// Tray and notification mute settings.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TraySettings {
    pub launch_at_login: bool,
    pub close_to_tray: bool,
    pub notifications_enabled: bool,
    pub notify_server_state: bool,
    pub notify_actions: bool,
    pub notify_balance: bool,
    pub notify_general: bool,
    pub notify_updates: bool,
}

impl Default for TraySettings {
    fn default() -> Self {
        Self {
            launch_at_login: false,
            close_to_tray: true,
            notifications_enabled: true,
            notify_server_state: true,
            notify_actions: true,
            notify_balance: true,
            notify_general: true,
            notify_updates: true,
        }
    }
}

impl TraySettings {
    /// Returns whether a notification of `kind` is allowed under these settings.
    pub fn allows(&self, kind: NotificationKind) -> bool {
        if !self.notifications_enabled {
            return false;
        }
        match kind {
            NotificationKind::ServerState => self.notify_server_state,
            NotificationKind::Action => self.notify_actions,
            NotificationKind::Balance => self.notify_balance,
            NotificationKind::General => self.notify_general,
            NotificationKind::Update => self.notify_updates,
        }
    }

    /// Reads settings defensively from JSON: missing or non-boolean fields fall back to defaults.
    pub fn from_json_defensive(raw: &Value) -> Self {
        let mut out = Self::default();
        let Some(obj) = raw.as_object() else {
            return out;
        };
        if let Some(v) = obj.get("launchAtLogin").and_then(Value::as_bool) {
            out.launch_at_login = v;
        }
        if let Some(v) = obj.get("closeToTray").and_then(Value::as_bool) {
            out.close_to_tray = v;
        }
        if let Some(v) = obj.get("notificationsEnabled").and_then(Value::as_bool) {
            out.notifications_enabled = v;
        }
        if let Some(v) = obj.get("notifyServerState").and_then(Value::as_bool) {
            out.notify_server_state = v;
        }
        if let Some(v) = obj.get("notifyActions").and_then(Value::as_bool) {
            out.notify_actions = v;
        }
        if let Some(v) = obj.get("notifyBalance").and_then(Value::as_bool) {
            out.notify_balance = v;
        }
        if let Some(v) = obj.get("notifyGeneral").and_then(Value::as_bool) {
            out.notify_general = v;
        }
        if let Some(v) = obj.get("notifyUpdates").and_then(Value::as_bool) {
            out.notify_updates = v;
        }
        out
    }
}

// ---------------------------------------------------------------------------
// Dialog layer stack (port of src/renderer/src/lib/dialogLayer.ts)
// ---------------------------------------------------------------------------

/// Tracks open modal/palette/drawer layers so only the topmost layer accepts Escape/Back.
#[derive(Clone, Debug, Default)]
pub struct DialogLayerStack {
    layers: Vec<u64>,
}

impl DialogLayerStack {
    pub fn hold(&mut self, id: u64) {
        self.layers.push(id);
    }

    pub fn release(&mut self, id: u64) {
        if let Some(pos) = self.layers.iter().rposition(|&x| x == id) {
            self.layers.remove(pos);
        }
    }

    pub fn is_top(&self, id: u64) -> bool {
        self.layers.last() == Some(&id)
    }

    pub fn top(&self) -> Option<u64> {
        self.layers.last().copied()
    }

    pub fn len(&self) -> usize {
        self.layers.len()
    }

    pub fn is_empty(&self) -> bool {
        self.layers.is_empty()
    }
}

// ---------------------------------------------------------------------------
// Enter-key guard (port of src/renderer/src/lib/enterKey.ts)
// ---------------------------------------------------------------------------

/// Prevents the Enter keystroke that opened a dialog from also confirming it.
#[derive(Clone, Debug)]
pub struct EnterKeyGuard {
    armed: bool,
}

impl EnterKeyGuard {
    pub fn new(enter_was_down: bool) -> Self {
        Self {
            armed: enter_was_down,
        }
    }

    pub fn cancels_enter_press(&self, key: &str) -> bool {
        self.armed && key == "Enter"
    }

    pub fn key_up(&mut self, key: &str) {
        if key == "Enter" {
            self.armed = false;
        }
    }

    pub fn reset(&mut self) {
        self.armed = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failure_store_dedups_caps_and_scopes_to_dialogs() {
        let mut store = FailureStore::new();
        store.notify("Earlier", Some("x"), None, None);
        store.enter_dialog(10);
        store.notify("During", Some("y"), None, None);
        assert!(store.floating().is_empty());
        assert_eq!(store.for_dialog(10).len(), 1);
        assert_eq!(store.for_dialog(10)[0].title, "During");

        // Repeat moves into current dialog and bumps count.
        store.notify("Earlier", Some("x"), None, None);
        assert_eq!(store.for_dialog(10).len(), 2);
        assert_eq!(store.for_dialog(10)[1].count, 2);

        store.leave_dialog(10);
        assert_eq!(store.floating().len(), 2);

        for i in 0..(MAX_FAILURES + 3) {
            store.notify(format!("F{i}"), Some("err"), None, None);
        }
        assert_eq!(store.all().len(), MAX_FAILURES);
        assert_eq!(store.all()[0].title, "F3");
    }

    #[test]
    fn notification_settings_master_switch_and_defensive_parse() {
        let defaults = TraySettings::default();
        assert!(defaults.allows(NotificationKind::Action));
        let muted = TraySettings {
            notifications_enabled: false,
            ..defaults.clone()
        };
        assert!(!muted.allows(NotificationKind::ServerState));
        assert!(!muted.allows(NotificationKind::General));

        let partial = serde_json::json!({
            "launchAtLogin": true,
            "notifyBalance": false,
            "notifyActions": "invalid"
        });
        let parsed = TraySettings::from_json_defensive(&partial);
        assert!(parsed.launch_at_login);
        assert!(!parsed.notify_balance);
        assert!(parsed.notify_actions);
        assert!(parsed.notify_general);
    }

    #[test]
    fn dialog_layer_and_enter_key_guard() {
        let mut stack = DialogLayerStack::default();
        stack.hold(1);
        stack.hold(2);
        assert!(stack.is_top(2));
        assert!(!stack.is_top(1));
        stack.release(2);
        assert!(stack.is_top(1));
        stack.release(1);
        assert!(stack.is_empty());

        let mut guard = EnterKeyGuard::new(true);
        assert!(guard.cancels_enter_press("Enter"));
        assert!(!guard.cancels_enter_press("a"));
        guard.key_up("a");
        assert!(guard.cancels_enter_press("Enter"));
        guard.key_up("Enter");
        assert!(!guard.cancels_enter_press("Enter"));
    }
}
