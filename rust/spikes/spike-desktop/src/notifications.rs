//! Notification settings and per-kind mute filtering matching BLDesk's
//! `src/shared/notifications.ts` & `src/main/tray.ts`.

use rune_notify::{Identity, Notification, Urgency};

pub const SPIKE_APP_ID: &str = "au.com.binarylane.bldesk-rune-spike";
pub const SPIKE_APP_NAME: &str = "BLDesk Rune Spike";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotificationKind {
    ServerState,
    Actions,
    Balance,
    General,
    Updates,
}

impl NotificationKind {
    pub const ALL: [Self; 5] = [
        Self::ServerState,
        Self::Actions,
        Self::Balance,
        Self::General,
        Self::Updates,
    ];

    pub const fn id(self) -> &'static str {
        match self {
            Self::ServerState => "notify-server-state",
            Self::Actions => "notify-actions",
            Self::Balance => "notify-balance",
            Self::General => "notify-general",
            Self::Updates => "notify-updates",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::ServerState => "Notify when a server changes state",
            Self::Actions => "Notify when an action finishes or fails",
            Self::Balance => "Notify about billing (low credit, failed payments)",
            Self::General => "Notify about changes you make in BLDesk",
            Self::Updates => "Notify when a BLDesk update is ready",
        }
    }

    pub const fn short_label(self) -> &'static str {
        match self {
            Self::ServerState => "Server state",
            Self::Actions => "Actions",
            Self::Balance => "Billing",
            Self::General => "General",
            Self::Updates => "Updates",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TraySettings {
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
    pub fn kind_enabled(&self, kind: NotificationKind) -> bool {
        match kind {
            NotificationKind::ServerState => self.notify_server_state,
            NotificationKind::Actions => self.notify_actions,
            NotificationKind::Balance => self.notify_balance,
            NotificationKind::General => self.notify_general,
            NotificationKind::Updates => self.notify_updates,
        }
    }

    pub fn set_kind_enabled(&mut self, kind: NotificationKind, enabled: bool) {
        match kind {
            NotificationKind::ServerState => self.notify_server_state = enabled,
            NotificationKind::Actions => self.notify_actions = enabled,
            NotificationKind::Balance => self.notify_balance = enabled,
            NotificationKind::General => self.notify_general = enabled,
            NotificationKind::Updates => self.notify_updates = enabled,
        }
    }

    pub fn toggle_kind(&mut self, kind: NotificationKind) {
        let next = !self.kind_enabled(kind);
        self.set_kind_enabled(kind, next);
    }

    /// Mirrors BLDesk's `notificationAllowed(settings, kind)`: master switch overrides all
    /// without erasing individual category preferences.
    pub fn allowed(&self, kind: Option<NotificationKind>) -> bool {
        if !self.notifications_enabled {
            return false;
        }
        match kind {
            Some(k) => self.kind_enabled(k),
            None => true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotifyOutcome {
    Muted,
    BackendUnavailable,
    Posted,
    Rejected,
}

pub fn register_identity() -> Result<(), String> {
    rune_notify::register(&Identity::new(SPIKE_APP_ID, SPIKE_APP_NAME))
}

/// Applies per-kind mute filtering before calling `rune_notify::post`.
pub fn send_filtered(
    settings: &TraySettings,
    kind: Option<NotificationKind>,
    id: &str,
    title: &str,
    body: &str,
    urgency: Urgency,
) -> NotifyOutcome {
    if !settings.allowed(kind) {
        return NotifyOutcome::Muted;
    }
    if !rune_notify::available() {
        return NotifyOutcome::BackendUnavailable;
    }
    let n = Notification::new(id, title)
        .body(body)
        .group(kind.map_or("general", NotificationKind::short_label))
        .urgency(urgency);
    if rune_notify::post(&n) {
        NotifyOutcome::Posted
    } else {
        NotifyOutcome::Rejected
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn master_switch_mutes_all_while_preserving_per_kind_flags() {
        let mut s = TraySettings::default();
        s.set_kind_enabled(NotificationKind::Balance, false);
        assert!(s.allowed(Some(NotificationKind::ServerState)));
        assert!(!s.allowed(Some(NotificationKind::Balance)));
        assert!(s.allowed(None));

        s.notifications_enabled = false;
        assert!(!s.allowed(Some(NotificationKind::ServerState)));
        assert!(!s.allowed(Some(NotificationKind::Actions)));
        assert!(!s.allowed(None));

        // Re-enabling master restores individual switches.
        s.notifications_enabled = true;
        assert!(s.allowed(Some(NotificationKind::ServerState)));
        assert!(!s.allowed(Some(NotificationKind::Balance)));
    }
}
