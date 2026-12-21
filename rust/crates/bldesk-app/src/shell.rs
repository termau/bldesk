//! Desktop shell, dual-nav layout, shared `Modal` / `ConfirmDialog`, `ActionTracker`,
//! `ActionInteractionPrompt`, `FailureBanner`, D-Bus Tray helper, and `AppIntent` router
//! (owned by `@app-shell`).

use std::collections::HashSet;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};

use bldesk_core::api::schema::{Action, ActionStatus, DiagnosticAction, UserInteractionType};
use bldesk_core::confirm::{ChangeOutcome, ChangePatch, ConfirmGate, DiffLineKind, Severity};
use bldesk_core::deeplink::{DeepLink, parse_deep_link};
use bldesk_core::failures::{NotificationKind, TraySettings};
use bldesk_core::fleet::action_labels::UNPUBLISHED_ACTION_NOTE;
use bldesk_core::storage::{SaveProfileRequest, UnavailableKeyring};
use bldesk_core::tags::{plan_tags_import, read_tags_file, with_tag};
use bldesk_core::{APP_ID, APP_NAME};
use rune::tok::{radius, type_};
use rune::{
    Color, Cursor, Cx, El, Key, KeyEvent, ScrollSpec, TextEdit, TrayIcon, TrayItem, TraySpec, Tx,
    col, el, row, spacer, text,
};
use rune_kit::{Kit, TextInput};
use rune_notify::{Identity, Notification, Urgency};

use crate::async_io::{AsyncResult, AsyncRunner};
use crate::icons::{UiIcon, logo_full_el, logo_icon_el, ui_icon};
use crate::state::{
    ActiveSection, AppIntent, AppState, ConfirmDialogState, LocalTagMutation, PendingMutation,
    ServerTab, TrackedAction,
};
use crate::theme::{
    ThemePalette, badge, danger_btn, error_banner, font, primary_btn, secondary_btn, status_dot,
};
use crate::views::auth::{self, AuthState, PendingProfileSave};
use crate::views::help::{self, AskStatus, HelpUiState};
use crate::views::history::{self, HistoryUiState};
use crate::views::palette::{self, PaletteStage, PaletteState};
use crate::views::settings::{self, SettingsUiState};
use crate::zoom::{ZoomAction, apply_zoom, clamp_zoom, step_zoom, zoom_action_for_key};

/// Threshold effective logical width below which dual-column nav switches to compact top nav
/// (matches Electron at `1024×680 @ 150%` = `682.7pt`).
pub const COMPACT_NAV_WIDTH: f32 = 768.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ApiConnStatus {
    #[default]
    Checking,
    Online,
    Refused,
    Unreachable,
}

/// Shell-owned state embedded in `AppState::shell`.
pub struct ShellState {
    pub runner: Mutex<AsyncRunner>,
    pub auth_tx: mpsc::Sender<Result<PendingProfileSave, String>>,
    pub auth_rx: Mutex<mpsc::Receiver<Result<PendingProfileSave, String>>>,
    pub auth: AuthState,
    pub history: HistoryUiState,
    pub settings: SettingsUiState,
    pub palette: PaletteState,
    pub help: HelpUiState,
    pub pending_delete_profile_id: Option<String>,
    pub pending_clear_history_profile_id: Option<String>,
    pub suppressed_interaction_ids: Vec<i64>,
    pub auth_error_banner: Option<String>,
    pub last_deep_link: Option<String>,
    pub tray_status: Option<String>,
    pub api_status: ApiConnStatus,
    pub active_dialog_token: u64,
    pub next_dialog_token: u64,
    pub extra_action_notice: Option<String>,
    pub last_copied: Option<String>,
}

impl Default for ShellState {
    fn default() -> Self {
        let (auth_tx, auth_rx) = mpsc::channel();
        Self {
            runner: Mutex::new(AsyncRunner::new()),
            auth_tx,
            auth_rx: Mutex::new(auth_rx),
            auth: AuthState::default(),
            history: HistoryUiState::default(),
            settings: SettingsUiState::default(),
            palette: PaletteState::default(),
            help: HelpUiState::default(),
            pending_delete_profile_id: None,
            pending_clear_history_profile_id: None,
            suppressed_interaction_ids: Vec::new(),
            auth_error_banner: None,
            last_deep_link: None,
            tray_status: None,
            api_status: ApiConnStatus::Online,
            active_dialog_token: 0,
            next_dialog_token: 1,
            extra_action_notice: None,
            last_copied: None,
        }
    }
}

impl ShellState {
    #[allow(clippy::too_many_arguments)]
    pub fn runner_dispatch_palette(
        &self,
        base_url: String,
        token: String,
        server_ids: Vec<i64>,
        body: bldesk_core::api::schema::SubmittableActionBody,
        label: String,
        change_id: Option<bldesk_core::confirm::ChangeId>,
        reviewed: bldesk_core::confirm::ReviewedPalettePlan,
    ) {
        if let Ok(r) = self.runner.lock() {
            r.dispatch_palette_batch(
                base_url, token, server_ids, body, label, change_id, reviewed,
            );
        }
    }

    fn enter_dialog_scope(&mut self, failures: &mut bldesk_core::failures::FailureStore) {
        if self.active_dialog_token == 0 {
            let tok = self.next_dialog_token;
            self.next_dialog_token += 1;
            self.active_dialog_token = tok;
            failures.enter_dialog(tok);
        }
    }

    fn leave_dialog_scope(&mut self, failures: &mut bldesk_core::failures::FailureStore) {
        if self.active_dialog_token != 0 {
            failures.leave_dialog(self.active_dialog_token);
            self.active_dialog_token = 0;
        }
    }
}

/// Switches the active profile, clears transient auth/failure banners, and triggers a fleet refresh.
pub fn switch_profile(s: &mut AppState, profile_id: &str) {
    let old_pid = s.active_profile_id();
    if old_pid != profile_id {
        s.history.close_pending_as_lost(
            &old_pid,
            "BLDesk stopped following this action when the account or its token changed. Its result is on BinaryLane: check the account's actions there.",
        );
    }
    if let Err(e) = s.vault.set_active_profile(profile_id) {
        s.shell.auth.error_msg = Some(e.to_string());
        return;
    }
    s.profiles = s.vault.list_profiles();
    if let Some(active) = s.vault.active_profile() {
        s.active_profile = Some(active.summary);
        s.active_token = (!active.token.is_empty()).then_some(active.token);
    }
    s.failures.clear();
    s.shell.auth_error_banner = None;
    s.active_actions.clear();
    if !s.headless && s.active_token.is_none() {
        if let Ok(r) = s.shell.runner.lock() {
            r.keyring_load(profile_id.to_owned());
        }
    } else if s.active_token.is_some() {
        handle_intent(s, AppIntent::RefreshFleet);
    }
}

/// Persists a validated profile (refusing plaintext unless `allow_unencrypted` is explicitly set).
pub fn persist_profile(s: &mut AppState, pending: PendingProfileSave, allow_unencrypted: bool) {
    let save_req = SaveProfileRequest {
        name: pending.name.clone(),
        token: pending.token.clone(),
        email: pending.email.clone(),
        is_default: Some(pending.is_default),
        profile_id: pending.profile_id.clone(),
        allow_unencrypted,
    };
    match s.vault.save_profile(save_req) {
        Ok(id) => {
            if !s.headless
                && let Ok(r) = s.shell.runner.lock()
            {
                r.keyring_save(id.clone(), pending.token.clone());
            }
            s.profiles = s.vault.list_profiles();
            s.active_profile = s.profiles.iter().find(|p| p.id == id).cloned();
            s.active_token = Some(pending.token);
            s.shell.auth.encryption_unavailable = false;
            s.shell.auth.allow_unencrypted = false;
            s.shell.auth.success_msg = Some(format!(
                "Account \"{}\" connected successfully!",
                pending.name
            ));
            s.shell.auth.profile_name = TextEdit::new("");
            s.shell.auth.token_input = TextEdit::new("");
            s.shell.auth.updating = None;
            handle_intent(s, AppIntent::RefreshFleet);
        }
        Err(bldesk_core::storage::VaultError::EncryptionUnavailable) => {
            s.shell.auth.encryption_unavailable = true;
            s.shell.auth.pending_save = Some(pending);
            s.shell.auth.error_msg = Some(
                "This system has no working keyring, so BLDesk cannot encrypt the token. Unlock a Secret Service keyring or explicitly opt in to unencrypted storage."
                    .to_owned(),
            );
        }
        Err(e) => {
            s.shell.auth.error_msg = Some(e.to_string());
        }
    }
    let _ = UnavailableKeyring;
}

/// Applies a `bldesk-rune://` deep link cleanly to navigation state.
pub fn apply_deep_link(s: &mut AppState, raw: &str) {
    s.shell.last_deep_link = Some(raw.to_owned());
    let Some(link) = parse_deep_link(raw) else {
        s.toast = Some(format!("Rejected invalid deep link: {raw}"));
        return;
    };
    match link {
        DeepLink::Help { slug, heading } => {
            s.nav.section = ActiveSection::Help;
            s.nav.active_help_slug = slug;
            s.nav.active_help_anchor = heading;
            s.shell.help.tab = crate::views::help::HelpTab::Docs;
        }
        DeepLink::Server {
            server_id,
            sub_tab,
            account: _,
        } => {
            s.nav.section = ActiveSection::Servers;
            s.nav.selected_server_id = Some(server_id as i64);
            s.nav.server_tab = sub_tab
                .as_deref()
                .and_then(ServerTab::from_slug)
                .unwrap_or(ServerTab::Overview);
        }
        DeepLink::Console { server_id, .. } => {
            s.nav.section = ActiveSection::Servers;
            s.nav.selected_server_id = Some(server_id as i64);
            s.nav.server_tab = ServerTab::Recovery;
        }
        DeepLink::Ssh { server_id, .. } => {
            s.nav.section = ActiveSection::Servers;
            s.nav.selected_server_id = Some(server_id as i64);
            s.nav.server_tab = ServerTab::Terminal;
        }
        DeepLink::Tab { tab, .. } => {
            if let Some(sec) = ActiveSection::from_slug(&tab) {
                s.nav.section = sec;
                s.nav.selected_server_id = None;
            }
        }
        DeepLink::Home { .. } => {
            s.nav.section = ActiveSection::Servers;
            s.nav.selected_server_id = None;
        }
    }
}

/// Central intent handler routed from every view in `bldesk-app`.
pub fn handle_intent(s: &mut AppState, intent: AppIntent) {
    match intent {
        AppIntent::Navigate(sec) => {
            s.nav.section = sec;
            if sec != ActiveSection::Servers {
                s.nav.selected_server_id = None;
            }
            if matches!(sec, ActiveSection::Heatmap | ActiveSection::Servers)
                && s.active_token.is_some()
                && !s.fleet.loading
            {
                let now_secs = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_secs())
                    .unwrap_or(0);
                let stale = s
                    .fleet
                    .last_refresh_unix
                    .is_none_or(|ts| now_secs.saturating_sub(ts) >= 30);
                if stale {
                    handle_intent(s, AppIntent::RefreshFleet);
                }
            }
        }
        AppIntent::OpenServer(id, tab) => {
            s.nav.section = ActiveSection::Servers;
            s.nav.selected_server_id = Some(id);
            s.nav.server_tab = tab;
        }
        AppIntent::OpenConfirm(mut req, pending) => {
            if req.profile_id.is_none() {
                req.profile_id = Some(s.active_profile_id());
            }
            // Enforce AGENTS.md accepted-exception disclosure for unpublished actions.
            if let PendingMutation::ServerAction { body, .. } = &pending
                && body.action_type() == "enable_rescue_mode"
                && !req.notes.iter().any(|n| n.contains("not in BinaryLane"))
            {
                req.notes.push(UNPUBLISHED_ACTION_NOTE.to_owned());
            }
            let selected_reason = req.reason.as_ref().and_then(|r| r.options.first().cloned());
            s.confirm = Some(ConfirmDialogState {
                request: req,
                pending,
                typed_input: TextEdit::new(""),
                selected_reason,
                reason_detail: TextEdit::new(""),
                validation_error: None,
            });
            s.shell.enter_dialog_scope(&mut s.failures);
        }
        AppIntent::OpenCreateServer(tpl) => {
            crate::views::fleet::open_create_server(s, tpl);
            s.shell.enter_dialog_scope(&mut s.failures);
        }
        AppIntent::OpenHelp(slug) => {
            s.nav.section = ActiveSection::Help;
            s.nav.active_help_slug = slug;
            s.nav.active_help_anchor = None;
            s.shell.help.tab = crate::views::help::HelpTab::Docs;
            s.shell.help.query = TextEdit::new("");
        }
        AppIntent::OpenHelpAnchor(slug, anchor) => {
            s.nav.section = ActiveSection::Help;
            s.nav.active_help_slug = slug;
            s.nav.active_help_anchor = anchor;
            s.shell.help.tab = crate::views::help::HelpTab::Docs;
            s.shell.help.query = TextEdit::new("");
        }
        AppIntent::OpenSsh(id) => {
            s.nav.section = ActiveSection::Servers;
            s.nav.selected_server_id = Some(id);
            s.nav.server_tab = ServerTab::Terminal;
        }
        AppIntent::OpenPalette => {
            if s.confirm.is_none() && !s.shell.auth.is_open {
                s.shell.palette.open();
            }
        }
        AppIntent::OpenConsole(id) => {
            s.nav.section = ActiveSection::Servers;
            s.nav.selected_server_id = Some(id);
            s.nav.server_tab = ServerTab::Recovery;
            s.toast = Some(format!("Console requested for server #{id}"));
        }
        AppIntent::RefreshFleet => {
            if let Some(tok) = s.active_token.clone() {
                s.fleet.loading = true;
                s.shell.api_status = ApiConnStatus::Checking;
                if let Ok(r) = s.shell.runner.lock() {
                    r.fetch_fleet(s.api_base_url.clone(), tok);
                }
            }
        }
        AppIntent::RefreshServer(id) => {
            if let Some(tok) = s.active_token.clone()
                && let Ok(r) = s.shell.runner.lock()
            {
                r.fetch_server_detail(s.api_base_url.clone(), tok, id);
            }
        }
        AppIntent::LoadSampleSets {
            server_id,
            range_key: _,
        } => {
            if let Some(tok) = s.active_token.clone()
                && let Ok(r) = s.shell.runner.lock()
            {
                r.fetch_sample_sets(
                    s.api_base_url.clone(),
                    tok,
                    server_id,
                    bldesk_core::api::schema::SampleSetsQuery::default(),
                );
            }
        }
        AppIntent::LoadDomainRecords(domain) => {
            if let Some(tok) = s.active_token.clone()
                && let Ok(r) = s.shell.runner.lock()
            {
                r.fetch_domain_records(s.api_base_url.clone(), tok, domain);
            }
        }
        AppIntent::LoadVpcMembers(vpc_id) => {
            if let Some(tok) = s.active_token.clone()
                && let Ok(r) = s.shell.runner.lock()
            {
                r.fetch_vpc_members(s.api_base_url.clone(), tok, vpc_id);
            }
        }
        AppIntent::SubmitDiagnostic(server_id, action) => {
            if let Some(tok) = s.active_token.clone()
                && let Ok(r) = s.shell.runner.lock()
            {
                r.run_diagnostic(s.api_base_url.clone(), tok, server_id, action);
            }
        }
        AppIntent::ProbeReachability {
            server_id,
            host,
            port,
        } => {
            if let Ok(r) = s.shell.runner.lock() {
                r.probe_tcp(server_id, host, port);
            }
        }
        AppIntent::RunTraceroute { server_id, host } => {
            if let Ok(r) = s.shell.runner.lock() {
                r.run_traceroute(server_id, host);
            }
        }
        AppIntent::GenerateKeyPair { name, comment } => {
            if let Ok(r) = s.shell.runner.lock() {
                r.generate_ssh_keypair(name, comment);
            }
        }
        AppIntent::AskHelp(query) => {
            s.nav.section = ActiveSection::Help;
            s.shell.help.tab = crate::views::help::HelpTab::Ask;
            s.shell.help.query = TextEdit::new(query.clone());
            s.shell.help.ask_status = AskStatus::Loading;
            if let Ok(r) = s.shell.runner.lock() {
                r.ask_help(query);
            }
        }
        AppIntent::ProceedAction(action_id) => {
            s.shell.suppressed_interaction_ids.push(action_id);
            s.interaction_prompt = None;
            s.toast = Some(format!("Response submitted for action #{action_id}"));
        }
        AppIntent::NotifyFailure { title, detail } => {
            s.failures.notify(title, Some(&detail), None, None);
        }
        AppIntent::CopyText { label, text } => {
            s.shell.last_copied = Some(text);
            s.toast = Some(format!("Copied {label}"));
        }
        AppIntent::OpenExternalUrl(url) => {
            s.toast = Some(format!("External link: {url}"));
        }
        AppIntent::ExportFile {
            suggested_name,
            contents: _,
        } => {
            s.toast = Some(format!("Prepared export: {suggested_name}"));
        }
        AppIntent::ApplyLocalTag(tag_mut) => {
            apply_local_tag_mutation(s, tag_mut);
        }
        AppIntent::SetZoom(next) => {
            s.zoom = clamp_zoom(next);
        }
        AppIntent::ToggleDark => {
            s.dark = !s.dark;
        }
        AppIntent::StatusToast(msg) => {
            s.toast = Some(msg);
        }
    }
}

fn apply_local_tag_mutation(s: &mut AppState, mutation: LocalTagMutation) {
    match mutation {
        LocalTagMutation::SetTag {
            server_ids,
            tag,
            present,
        } => {
            s.tags = with_tag(&s.tags, &server_ids, &tag, present);
        }
        LocalTagMutation::SetColor { tag, color } => {
            s.tag_colors.insert(tag, color);
        }
        LocalTagMutation::RenameTag { old_name, new_name } => {
            let ids: Vec<i64> = s
                .tags
                .iter()
                .filter(|(_, list)| list.iter().any(|t| t == &old_name))
                .map(|(id, _)| *id)
                .collect();
            let removed = with_tag(&s.tags, &ids, &old_name, false);
            s.tags = with_tag(&removed, &ids, &new_name, true);
        }
        LocalTagMutation::ImportTagsJson(raw) => {
            if let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw)
                && let Ok(parsed) = read_tags_file(&val)
            {
                let live_ids: HashSet<i64> = s.fleet.servers.iter().map(|srv| srv.id).collect();
                let plan = plan_tags_import(&s.tags, &s.tag_colors, &parsed, &live_ids);
                s.tags = plan.tags;
                s.tag_colors = plan.colors;
                s.shell.settings.import_tags_open = false;
                s.shell.settings.tag_status =
                    format!("Imported tags onto {} server(s).", plan.changed.len());
            }
        }
    }
}

/// Approves the currently open `ConfirmDialog` through `ConfirmGate::approve_with_reason`.
pub fn approve_confirm_dialog(s: &mut AppState) {
    let Some(dialog) = s.confirm.as_ref() else {
        return;
    };
    let typed = Some(dialog.typed_input.text.as_str());
    let reason_choice = dialog.selected_reason.as_deref();
    let reason_detail = Some(dialog.reason_detail.text.as_str());

    let approved = ConfirmGate::approve_with_reason(
        &dialog.request,
        typed,
        reason_choice,
        reason_detail,
        &mut s.history,
    );

    let (token, change_id, _reason) = match approved {
        Ok(triple) => triple,
        Err(err) => {
            if let Some(d) = s.confirm.as_mut() {
                d.validation_error = Some(err.to_string());
            }
            return;
        }
    };

    // Pop dialog cleanly and release its failure scope.
    let dialog = s.confirm.take().expect("dialog checked above");
    s.shell.leave_dialog_scope(&mut s.failures);

    // Handle shell-owned local-only confirmations (profile deletion, history clear, tag import).
    if let Some(pid) = s.shell.pending_delete_profile_id.take() {
        let _ = s.vault.delete_profile(&pid);
        if !s.headless
            && let Ok(r) = s.shell.runner.lock()
        {
            r.keyring_delete(pid.clone());
        }
        s.profiles = s.vault.list_profiles();
        if s.active_profile.as_ref().is_some_and(|p| p.id == pid) {
            s.active_profile = s.vault.active_profile().map(|a| a.summary);
            s.active_token = None;
        }
        s.toast = Some("Profile removed".to_owned());
        return;
    }

    if let Some(pid) = s.shell.pending_clear_history_profile_id.take() {
        s.history.clear(&pid);
        s.toast = Some("History cleared".to_owned());
        return;
    }

    if let PendingMutation::LocalOnly { tag_action } = dialog.pending {
        if let Some(ta) = tag_action {
            apply_local_tag_mutation(s, ta);
        }
        return;
    }

    // Dispatch mutating API request off-thread with the unforgeable `ConfirmedMutationToken`.
    if let Some(api_token) = s.active_token.clone() {
        let label = dialog.request.title.clone();
        if let Ok(r) = s.shell.runner.lock() {
            r.dispatch_confirmed(
                s.api_base_url.clone(),
                api_token,
                dialog.pending,
                change_id.clone(),
                token,
            );
        }
        s.toast = Some(format!("{label} submitted"));
    } else {
        // Offline / demo fixture mode: update the recorded History entry cleanly.
        if let Some(cid) = change_id {
            s.history.update(
                &cid,
                ChangePatch {
                    outcome: Some(ChangeOutcome::Completed),
                    detail: Some("Confirmed in offline demo mode.".to_owned()),
                    ..Default::default()
                },
            );
        }
        s.toast = Some(format!("{} confirmed (offline mode)", dialog.request.title));
    }
}

/// Closes the currently open `ConfirmDialog` without running its mutation.
pub fn cancel_confirm_dialog(s: &mut AppState) {
    s.confirm = None;
    s.shell.pending_delete_profile_id = None;
    s.shell.pending_clear_history_profile_id = None;
    s.shell.leave_dialog_scope(&mut s.failures);
}

/// Drains background thread results and queued sub-view intents into `AppState`.
/// Returns `true` ONLY when state actually changed so Rune draws nothing when idle.
pub fn poll_async(s: &mut AppState) -> bool {
    let mut changed = false;

    // 0. Drain intents queued by peer views (@app-fleet, @app-detail, @app-detail terminal).
    let fleet_intents = s.fleet_ui.take_intents();
    if !fleet_intents.is_empty() {
        changed = true;
        for intent in fleet_intents {
            handle_intent(s, intent);
        }
    }
    let detail_intents = crate::views::detail::drain_intents(s);
    if !detail_intents.is_empty() {
        changed = true;
        for intent in detail_intents {
            handle_intent(s, intent);
        }
    }
    if crate::views::terminal::poll(s) {
        changed = true;
    }

    // 1. Auth token validation completions
    let auth_done: Vec<Result<PendingProfileSave, String>> = s
        .shell
        .auth_rx
        .lock()
        .map(|rx| {
            let mut out = Vec::new();
            while let Ok(item) = rx.try_recv() {
                out.push(item);
            }
            out
        })
        .unwrap_or_default();

    if !auth_done.is_empty() {
        changed = true;
    }
    for res in auth_done {
        s.shell.auth.is_validating = false;
        match res {
            Ok(pending) => persist_profile(s, pending, false),
            Err(err) => s.shell.auth.error_msg = Some(err),
        }
    }

    // 2. AsyncRunner completions
    let results: Vec<AsyncResult> = s.shell.runner.lock().map(|r| r.drain()).unwrap_or_default();

    if !results.is_empty() {
        changed = true;
    }

    for res in results {
        match res {
            AsyncResult::FleetLoaded(Ok(data)) => {
                // Check for actions requiring user interaction.
                let waiting = data.actions.iter().find(|a| {
                    a.user_interaction_required.is_some()
                        && !s.shell.suppressed_interaction_ids.contains(&a.id)
                });
                s.interaction_prompt = waiting.cloned();
                s.fleet = data;
                s.shell.api_status = ApiConnStatus::Online;
                s.shell.auth_error_banner = None;
            }
            AsyncResult::FleetLoaded(Err(err)) => {
                s.fleet.loading = false;
                if matches!(err.status, Some(401 | 403)) {
                    s.shell.api_status = ApiConnStatus::Refused;
                    s.shell.auth_error_banner = Some(
                        "API token authorization failed. Please verify or update your token in settings."
                            .to_owned(),
                    );
                } else {
                    s.shell.api_status = ApiConnStatus::Unreachable;
                }
                s.fleet.last_error = Some(err.to_string());
                s.failures.notify(
                    "Could not refresh fleet",
                    Some(&err.to_string()),
                    None,
                    None,
                );
            }
            AsyncResult::ServerDetailLoaded {
                server_id,
                firewalls,
                backups,
                user_data,
                threshold_alerts,
                kernels,
                software,
            } => {
                if let Some(f) = firewalls {
                    s.fleet.server_firewalls.insert(server_id, f);
                }
                if let Some(b) = backups {
                    s.fleet.server_backups.insert(server_id, b);
                }
                if let Some(u) = user_data {
                    s.fleet.server_user_data.insert(server_id, u);
                }
                if let Some(a) = threshold_alerts {
                    s.fleet.server_threshold_alerts.insert(server_id, a);
                }
                if let Some(k) = kernels {
                    s.fleet.server_kernels.insert(server_id, k);
                }
                if let Some(sw) = software {
                    s.fleet.server_software.insert(server_id, sw);
                }
            }
            AsyncResult::SampleSetsLoaded { server_id, result } => {
                if let Ok(sets) = result {
                    s.fleet.sample_sets.insert(server_id, sets);
                }
            }
            AsyncResult::DomainRecordsLoaded {
                domain_name,
                result,
            } => {
                if let Ok(recs) = result {
                    s.fleet.domain_records.insert(domain_name, recs);
                }
            }
            AsyncResult::VpcMembersLoaded { vpc_id, result } => {
                if let Ok(members) = result {
                    s.fleet.vpc_members.insert(vpc_id, members);
                }
            }
            AsyncResult::MutationFinished {
                label,
                change_id,
                action,
                result,
            } => match result {
                Ok(msg) => {
                    if let Some(act) = action {
                        let status = act.status.as_str().to_owned();
                        let requires_interaction = act.user_interaction_required.is_some();
                        if requires_interaction {
                            s.interaction_prompt = Some(act.clone());
                        }
                        s.active_actions.push(TrackedAction {
                            id: act.id,
                            server_id: act.resource_id,
                            label: label.clone(),
                            action_type: act.r#type.clone(),
                            status: status.clone(),
                            change_id: change_id.clone(),
                            profile_id: s.active_profile_id(),
                            error_message: act.error_message.clone(),
                            requires_interaction,
                        });
                        if let Some(cid) = change_id {
                            let outcome = match act.status {
                                ActionStatus::Completed => Some(ChangeOutcome::Completed),
                                ActionStatus::Errored => Some(ChangeOutcome::Errored),
                                ActionStatus::InProgress => Some(ChangeOutcome::Submitted),
                            };
                            s.history.update(
                                &cid,
                                ChangePatch {
                                    outcome,
                                    action_id: Some(act.id as u64),
                                    detail: act.error_message,
                                    ..Default::default()
                                },
                            );
                        }
                    } else if let Some(cid) = change_id {
                        s.history.update(
                            &cid,
                            ChangePatch {
                                outcome: Some(ChangeOutcome::Completed),
                                detail: Some(msg.clone()),
                                ..Default::default()
                            },
                        );
                    }
                    s.toast = Some(format!("{label}: {msg}"));
                    send_filtered_notification(
                        &s.tray_settings,
                        NotificationKind::Action,
                        &format!("bldesk-action-{label}"),
                        &format!("{label} updated"),
                        &msg,
                        Urgency::Normal,
                    );
                }
                Err(err) => {
                    if let Some(cid) = change_id {
                        s.history.update(
                            &cid,
                            ChangePatch {
                                outcome: Some(ChangeOutcome::Failed),
                                detail: Some(err.to_string()),
                                ..Default::default()
                            },
                        );
                    }
                    s.failures.notify(
                        format!("{label} failed"),
                        Some(&err.to_string()),
                        None,
                        None,
                    );
                }
            },
            AsyncResult::DiagnosticFinished {
                server_id,
                action,
                result,
            } => {
                let kind = match action {
                    DiagnosticAction::Ping => "ping",
                    DiagnosticAction::IsRunning => "is_running",
                    DiagnosticAction::Uptime => "uptime",
                };
                match result {
                    Ok(act) => {
                        s.toast = Some(format!(
                            "Diagnostic {kind} on #{server_id}: {}",
                            act.result_data.as_deref().unwrap_or(act.status.as_str())
                        ));
                    }
                    Err(err) => {
                        s.failures.notify(
                            format!("Diagnostic {kind} failed"),
                            Some(&err.to_string()),
                            None,
                            None,
                        );
                    }
                }
            }
            AsyncResult::ReachabilityResult {
                server_id,
                port,
                detail,
                ..
            } => {
                s.toast = Some(format!("Server #{server_id} TCP {port}: {detail}"));
            }
            AsyncResult::TracerouteResult {
                server_id, output, ..
            } => match output {
                Ok(out) => {
                    s.toast = Some(format!(
                        "Traceroute for #{server_id} complete ({} lines)",
                        out.lines().count()
                    ));
                }
                Err(err) => {
                    s.failures
                        .notify("Traceroute failed", Some(&err), None, None);
                }
            },
            AsyncResult::KeygenResult(res) => match res {
                Ok(path) => s.toast = Some(format!("Generated SSH key: {}", path.display())),
                Err(err) => {
                    let _ = s
                        .failures
                        .notify("ssh-keygen failed", Some(&err), None, None);
                }
            },
            AsyncResult::KeyringLoaded { profile_id, result } => {
                if let Ok(Some(tok)) = result {
                    s.active_token = Some(tok);
                    if s.active_profile
                        .as_ref()
                        .is_some_and(|p| p.id == profile_id)
                    {
                        handle_intent(s, AppIntent::RefreshFleet);
                    }
                }
            }
            AsyncResult::KeyringSaved { .. } | AsyncResult::KeyringDeleted { .. } => {}
            AsyncResult::HelpSuggest(Ok(items)) => {
                s.shell.help.suggestions = items;
            }
            AsyncResult::HelpSuggest(Err(_)) => {}
            AsyncResult::HelpAnswer(Ok(ans)) => {
                s.shell.help.ask_answer = Some(ans);
                s.shell.help.ask_status = AskStatus::Done;
            }
            AsyncResult::HelpAnswer(Err(err)) => {
                s.shell.help.ask_status = AskStatus::Error(err);
            }
        }
    }
    changed
}

/// `AppSpec::poll` callback draining async completions and sub-view intents.
pub fn poll_tick(s: &mut AppState, _dt: f64, _tx: &mut Tx) -> bool {
    let mut changed = poll_async(s);
    // Match Electron's 60s live metrics refresh while viewing Fleet Heatmap.
    if !s.headless
        && s.nav.section == ActiveSection::Heatmap
        && s.active_token.is_some()
        && !s.fleet.loading
    {
        let now_secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        if s.fleet
            .last_refresh_unix
            .is_some_and(|ts| now_secs.saturating_sub(ts) >= 60)
        {
            handle_intent(s, AppIntent::RefreshFleet);
            changed = true;
        }
    }
    changed || has_pending_work(s)
}

/// Returns `true` when any background work or live PTY is currently active.
pub fn has_pending_work(s: &AppState) -> bool {
    s.fleet.loading
        || s.shell.auth.is_validating
        || !s.active_actions.is_empty()
        || s.shell.help.ask_status == AskStatus::Loading
}

/// Global keyboard handler for bounded zoom, `Ctrl+K` palette, and layered Escape dismissal.
pub fn on_key(s: &mut AppState, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if let Some(action) = zoom_action_for_key(ev) {
        s.zoom = step_zoom(s.zoom, action);
        return true;
    }
    if ev.key == Key::Command('k') || ev.key == Key::Command('K') {
        if s.shell.palette.is_open {
            if s.shell.palette.stage != PaletteStage::Confirm {
                s.shell.palette.close();
            }
        } else if s.confirm.is_none() && !s.shell.auth.is_open && s.interaction_prompt.is_none() {
            s.shell.palette.open();
        }
        return true;
    }
    if ev.key == Key::Escape {
        if s.confirm.is_some() {
            cancel_confirm_dialog(s);
            return true;
        }
        if s.shell.palette.is_open {
            if s.shell.palette.stage == PaletteStage::Confirm {
                s.shell.palette.stage = PaletteStage::Input;
            } else {
                s.shell.palette.close();
            }
            return true;
        }
        if s.shell.auth.is_open {
            s.shell.auth.close();
            s.shell.leave_dialog_scope(&mut s.failures);
            return true;
        }
    }
    if s.nav.section == ActiveSection::Servers
        && s.nav.selected_server_id.is_some()
        && s.nav.server_tab == ServerTab::Terminal
        && crate::views::terminal::handle_key(s, ev, tx)
    {
        return true;
    }
    false
}

/// Registers notification identity safely (no-op in headless environments).
pub fn register_notify_identity() {
    if !rune::is_headless() {
        let _ = rune_notify::register(&Identity::new(APP_ID, APP_NAME));
    }
}

/// Posts a desktop notification honoring the master + per-category mute switches.
pub fn send_filtered_notification(
    settings: &TraySettings,
    kind: NotificationKind,
    id: &str,
    title: &str,
    body: &str,
    urgency: Urgency,
) {
    if rune::is_headless() || !settings.allows(kind) || !rune_notify::available() {
        return;
    }
    let n = Notification::new(id, title)
        .body(body)
        .group(match kind {
            NotificationKind::ServerState => "Server state",
            NotificationKind::Action => "Actions",
            NotificationKind::Balance => "Billing",
            NotificationKind::General => "General",
            NotificationKind::Update => "Updates",
        })
        .urgency(urgency);
    let _ = rune_notify::post(&n);
}

/// Generates a 32x32 RGBA tray icon matching the BinaryLane palette.
pub fn make_tray_icon(alert: bool) -> TrayIcon {
    const SIDE: u32 = 32;
    let mut rgba = vec![0u8; (SIDE * SIDE * 4) as usize];
    let bg = if alert {
        [0xdc, 0x26, 0x26, 0xff]
    } else {
        [0x01, 0x7c, 0xb6, 0xff]
    };
    let fg = [0xff, 0xff, 0xff, 0xff];
    for y in 0..SIDE {
        for x in 0..SIDE {
            let idx = ((y * SIDE + x) * 4) as usize;
            let in_pad = (3..SIDE - 3).contains(&x) && (3..SIDE - 3).contains(&y);
            let corner = !(6..SIDE - 6).contains(&x) && !(6..SIDE - 6).contains(&y);
            if in_pad && !corner {
                let bar1 = (10..22).contains(&x) && (10..13).contains(&y);
                let bar2 = (10..19).contains(&x) && (15..18).contains(&y);
                let bar3 = (10..22).contains(&x) && (20..23).contains(&y);
                rgba[idx..idx + 4].copy_from_slice(if bar1 || bar2 || bar3 { &fg } else { &bg });
            }
        }
    }
    TrayIcon::rgba(SIDE, SIDE, rgba)
}

/// Builds the Linux D-Bus StatusNotifierItem + `com.canonical.dbusmenu` spec with nested `Servers` submenu.
pub fn build_tray_spec(s: &AppState) -> TraySpec {
    let running = s
        .fleet
        .servers
        .iter()
        .filter(|srv| srv.status.as_str() == "active")
        .count();
    let off = s
        .fleet
        .servers
        .iter()
        .filter(|srv| srv.status.as_str() == "off")
        .count();
    let mut items = vec![
        TrayItem::Action {
            id: "header-counts".into(),
            label: format!("● {running} running · ○ {off} off"),
            enabled: false,
        },
        TrayItem::Separator,
        TrayItem::Action {
            id: "open-dashboard".into(),
            label: "Open Dashboard".into(),
            enabled: true,
        },
    ];
    if !s.fleet.servers.is_empty() {
        let server_items = s
            .fleet
            .servers
            .iter()
            .map(|srv| {
                let ip = srv.networks.v4.first().map(|n| n.ip_address.clone());
                let dot = match srv.status.as_str() {
                    "active" => "●",
                    "off" => "○",
                    _ => "◌",
                };
                TrayItem::Submenu {
                    label: format!("{dot} {}", srv.name),
                    enabled: true,
                    items: vec![
                        TrayItem::Action {
                            id: format!("server-open:{}", srv.id),
                            label: "Open in BLDesk".into(),
                            enabled: true,
                        },
                        TrayItem::Action {
                            id: format!("server-copy-ip:{}", srv.id),
                            label: ip
                                .as_deref()
                                .map_or_else(|| "Copy IP".into(), |i| format!("Copy IP  {i}")),
                            enabled: ip.is_some(),
                        },
                        TrayItem::Action {
                            id: format!("server-ssh:{}", srv.id),
                            label: "SSH as root".into(),
                            enabled: srv.status.as_str() == "active",
                        },
                    ],
                }
            })
            .collect();
        items.push(TrayItem::Submenu {
            label: "Servers".into(),
            enabled: true,
            items: server_items,
        });
    }
    items.push(TrayItem::Separator);
    items.push(TrayItem::Check {
        id: "toggle-close-to-tray".into(),
        label: "Keep running in tray when window is closed".into(),
        enabled: true,
        checked: s.close_to_tray,
    });
    items.push(TrayItem::Check {
        id: "toggle-notifications".into(),
        label: "Show notifications".into(),
        enabled: true,
        checked: s.tray_settings.notifications_enabled,
    });
    items.push(TrayItem::Separator);
    items.push(TrayItem::Action {
        id: "quit".into(),
        label: format!("Quit {APP_NAME}"),
        enabled: true,
    });
    let alert = s.interaction_prompt.is_some() || !s.fleet.unpaid_invoices.is_empty();
    TraySpec::new(APP_ID, APP_NAME, make_tray_icon(alert))
        .tooltip(format!("{APP_NAME} — {running} running, {off} off"))
        .menu(items)
}

/// Shared Modal overlay shell (the ONE dialog shell for the entire app, per `AGENTS.md`).
/// Renders sticky header, inline `FailureBanner` strip above body, scrollable body, sticky footer.
#[allow(clippy::too_many_arguments)]
pub fn shared_modal(
    key: &str,
    title: impl Into<String>,
    head_color: Color,
    max_width: f32,
    p: &ThemePalette,
    failures: &[&bldesk_core::failures::Failure],
    header_right: Option<El>,
    body: El,
    footer: Option<El>,
    on_close: Option<fn(&mut AppState)>,
) -> El {
    shared_modal_with_max_height(
        key,
        title,
        head_color,
        max_width,
        620.0,
        p,
        failures,
        header_right,
        body,
        footer,
        on_close,
    )
}

#[allow(clippy::too_many_arguments)]
fn shared_modal_with_max_height(
    key: &str,
    title: impl Into<String>,
    head_color: Color,
    max_width: f32,
    max_height: f32,
    p: &ThemePalette,
    failures: &[&bldesk_core::failures::Failure],
    header_right: Option<El>,
    body: El,
    footer: Option<El>,
    on_close: Option<fn(&mut AppState)>,
) -> El {
    let mut header = row().w_full().px(16.0).py(12.0).gap(10.0).center_y().child(
        text(title.into())
            .role("heading")
            .level(2)
            .font(type_::TITLE)
            .color(head_color)
            .grow(1.0)
            .shrink(),
    );
    if let Some(hr) = header_right {
        header = header.child(hr);
    }
    if let Some(close_fn) = on_close {
        header = header.child(
            el().key(format!("{key}-close"))
                .role("button")
                .label("Close")
                .focusable(true)
                .press_on_return()
                .cursor(Cursor::Pointer)
                .size(28.0, 28.0)
                .radius(6.0)
                .hover_fill(p.hover)
                .center()
                .on_press(close_fn)
                .child(ui_icon(UiIcon::X, 16.0, p.text_muted)),
        );
    }

    let body_max_h = (max_height - if footer.is_some() { 116.0 } else { 64.0 }).max(180.0);

    let mut panel = col()
        .key(format!("{key}-panel"))
        .role("dialog")
        .w(max_width)
        .max_w(max_width)
        .max_h(max_height)
        .radius(10.0)
        .fill(p.surface)
        .border(1.0, p.border)
        .child(header)
        .child(el().w_full().h(1.0).fill(p.border));

    // Failures raised while this dialog is open render ABOVE the body so buttons are never covered.
    if !failures.is_empty() {
        let mut fail_strip = col()
            .key(format!("{key}-failures"))
            .w_full()
            .padding(10.0)
            .gap(6.0)
            .fill(p.danger_soft);
        for f in failures {
            let fid = f.id;
            fail_strip = fail_strip.child(
                row()
                    .w_full()
                    .gap(8.0)
                    .center_y()
                    .child(error_banner(f.title.clone(), f.detail.as_deref(), p).grow(1.0))
                    .child(
                        secondary_btn(format!("dismiss-dlg-fail-{fid}"), "×", p).on_press(
                            move |st: &mut AppState| {
                                st.failures.dismiss(fid);
                            },
                        ),
                    ),
            );
        }
        panel = panel
            .child(fail_strip)
            .child(el().w_full().h(1.0).fill(p.danger.alpha(0.4)));
    }

    panel = panel.child(
        col()
            .key(format!("{key}-scroll-body"))
            .w_full()
            .min_h(0.0)
            .max_h(body_max_h)
            .scroll(ScrollSpec::default())
            .child(body),
    );

    if let Some(foot) = footer {
        panel = panel
            .child(el().w_full().h(1.0).fill(p.border))
            .child(el().w_full().fill(p.surface_alt).child(foot));
    }

    let mut backdrop = el()
        .key(format!("{key}-backdrop"))
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .padding(24.0)
        .fill(Color::BLACK.alpha(0.6))
        .center()
        .child(panel);
    if let Some(close_fn) = on_close {
        backdrop = backdrop.on_press(close_fn);
    }
    backdrop
}

fn view_confirm_dialog(s: &AppState, dialog: &ConfirmDialogState, p: &ThemePalette, k: &Kit) -> El {
    let req = &dialog.request;
    let (sev_fg, sev_bg) = p.severity_colors(req.severity);
    let sev_label = match req.severity {
        Severity::Normal => "NORMAL",
        Severity::Destructive => "DESTRUCTIVE",
        Severity::Irreversible => "IRREVERSIBLE",
    };

    let required_text = req.required_confirmation_text();
    let typed_ok = match required_text {
        Some(expected) => dialog.typed_input.text.trim() == expected.trim(),
        None => true,
    };
    let reason_choice = dialog
        .selected_reason
        .as_deref()
        .or_else(|| {
            req.reason
                .as_ref()
                .and_then(|r| r.options.first().map(String::as_str))
        })
        .unwrap_or("");
    let detail_needed = req
        .reason
        .as_ref()
        .is_some_and(|r| r.require_detail_for.iter().any(|o| o == reason_choice));
    let reason_ok = !detail_needed || !dialog.reason_detail.text.trim().is_empty();
    let can_confirm = typed_ok && reason_ok;

    let mut body = col().w_full().padding(16.0).gap(12.0).child(
        row()
            .w_full()
            .gap(8.0)
            .center_y()
            .child(badge(sev_label, sev_fg, sev_bg))
            .child(
                text(req.target_name.clone().unwrap_or_default())
                    .font(type_::MONO_CAPTION)
                    .color(p.text_muted)
                    .min_w(0.0)
                    .shrink()
                    .truncate(),
            ),
    );

    if let Some(summary) = &req.summary {
        body = body.child(text(summary.clone()).font(type_::BODY).color(p.text).wrap());
    }

    if !req.notes.is_empty() || req.extra_action.is_some() {
        let mut notes_box = col()
            .w_full()
            .padding(10.0)
            .gap(6.0)
            .radius(radius::SM)
            .fill(p.warning_soft)
            .border(1.0, p.warning.alpha(0.5));
        for note in &req.notes {
            notes_box = notes_box.child(
                text(format!("• {note}"))
                    .font(type_::LABEL)
                    .color(p.warning)
                    .wrap(),
            );
        }
        if let Some(extra) = &req.extra_action {
            let lbl = extra.label.clone();
            notes_box = notes_box.child(
                secondary_btn("confirm-extra-action", lbl.clone(), p).on_press(
                    move |st: &mut AppState| {
                        st.shell.extra_action_notice = Some(format!("Action ran: {lbl}"));
                    },
                ),
            );
        }
        body = body.child(notes_box);
    }

    if !req.changes.is_empty() {
        let mut tbl = col()
            .w_full()
            .padding(10.0)
            .gap(6.0)
            .radius(radius::SM)
            .fill(p.surface_alt)
            .border(1.0, p.border);
        for ch in &req.changes {
            let mut r = row().w_full().gap(8.0).child(
                text(ch.label.clone())
                    .font(type_::LABEL)
                    .color(p.text_muted)
                    .w(140.0),
            );
            if let Some(from) = &ch.from {
                r = r.child(text(from.clone()).font(type_::MONO_CAPTION).color(p.danger));
            }
            if ch.from.is_some() && ch.to.is_some() {
                r = r.child(text("→").font(type_::LABEL).color(p.text_dim));
            }
            if let Some(to) = &ch.to {
                r = r.child(text(to.clone()).font(type_::MONO_CAPTION).color(p.success));
            }
            tbl = tbl.child(r);
        }
        body = body.child(tbl);
    }

    if !req.diff.is_empty() {
        let mut diff_box = col()
            .w_full()
            .padding(8.0)
            .gap(2.0)
            .radius(radius::SM)
            .fill(p.bg)
            .border(1.0, p.border);
        for line in &req.diff {
            let (prefix, fg, bg) = match line.kind {
                DiffLineKind::Add => ("+ ", p.success, p.success_soft),
                DiffLineKind::Remove => ("− ", p.danger, p.danger_soft),
                DiffLineKind::Context => ("  ", p.text_muted, Color::TRANSPARENT),
            };
            diff_box = diff_box.child(
                el().w_full().px(4.0).fill(bg).child(
                    text(format!("{prefix}{}", line.text))
                        .font(type_::MONO_CAPTION)
                        .color(fg)
                        .wrap(),
                ),
            );
        }
        body = body.child(diff_box);
    }

    if let Some(reason_spec) = &req.reason {
        let mut reason_pills = row().w_full().gap(6.0).flex_wrap();
        for (idx, opt) in reason_spec.options.iter().enumerate() {
            let active = opt == reason_choice;
            let opt_val = opt.clone();
            let btn = if active {
                primary_btn(format!("confirm-reason-opt-{idx}"), opt.clone(), p)
            } else {
                secondary_btn(format!("confirm-reason-opt-{idx}"), opt.clone(), p)
            };
            reason_pills = reason_pills.child(btn.on_press(move |st: &mut AppState| {
                if let Some(d) = st.confirm.as_mut() {
                    d.selected_reason = Some(opt_val.clone());
                }
            }));
        }
        let detail_ph = if detail_needed {
            "Tell us more (required)".to_owned()
        } else {
            reason_spec
                .detail_placeholder
                .clone()
                .unwrap_or_else(|| "Anything to add? (optional)".to_owned())
        };
        body = body.child(
            col()
                .w_full()
                .gap(6.0)
                .child(
                    text(reason_spec.label.clone())
                        .font(type_::LABEL)
                        .color(p.text_muted),
                )
                .child(reason_pills)
                .child(
                    TextInput::new(&dialog.reason_detail)
                        .placeholder(detail_ph)
                        .width(None)
                        .on_edit(|st: &mut AppState| {
                            &mut st.confirm.as_mut().expect("confirm open").reason_detail
                        })
                        .build(k)
                        .key("confirm-reason-detail"),
                ),
        );
    }

    if let Some(expected) = required_text {
        body = body.child(
            col()
                .key("confirm-type-gate")
                .w_full()
                .gap(6.0)
                .child(
                    text(format!("Type {expected} to confirm"))
                        .font(type_::LABEL)
                        .color(p.danger),
                )
                .child(
                    TextInput::new(&dialog.typed_input)
                        .placeholder(expected.to_owned())
                        .width(None)
                        .on_edit(|st: &mut AppState| {
                            &mut st.confirm.as_mut().expect("confirm open").typed_input
                        })
                        .build(k)
                        .key("confirm-type-input"),
                ),
        );
    }

    if let Some(err) = &dialog.validation_error {
        body = body.child(error_banner("Confirmation rejected", Some(err.as_str()), p));
    }

    let confirm_label = req.confirm_label.clone().unwrap_or_else(|| {
        if req.severity == Severity::Normal {
            "Confirm".to_owned()
        } else {
            req.title.clone()
        }
    });
    let footer_note = format!(
        "{}{}",
        if req.severity == Severity::Irreversible {
            "No undo. "
        } else {
            ""
        },
        if req.log { "Recorded in History." } else { "" }
    );
    let confirm_btn = if req.severity == Severity::Normal {
        primary_btn("confirm-approve-btn", confirm_label, p)
    } else {
        danger_btn("confirm-approve-btn", confirm_label, p)
    };
    let confirm_btn = if can_confirm {
        confirm_btn.on_press(approve_confirm_dialog)
    } else {
        confirm_btn.opacity(0.4)
    };

    let footer = row()
        .w_full()
        .px(16.0)
        .py(12.0)
        .gap(8.0)
        .center_y()
        .child(text(footer_note).font(type_::LABEL).color(p.text_dim))
        .child(spacer())
        .child(secondary_btn("confirm-cancel-btn", "Cancel", p).on_press(cancel_confirm_dialog))
        .child(confirm_btn);

    let dlg_failures = s.failures.for_dialog(s.shell.active_dialog_token);
    shared_modal(
        "confirm-modal",
        req.title.clone(),
        sev_fg,
        540.0,
        p,
        &dlg_failures,
        None,
        body,
        Some(footer),
        Some(cancel_confirm_dialog),
    )
}

fn view_interaction_prompt(s: &AppState, act: &Action, p: &ThemePalette) -> El {
    let itype = act
        .user_interaction_required
        .as_ref()
        .map(|u| u.interaction_type);
    let (heading, explanation, question, confirm_lbl, decline_lbl, danger) = match itype {
        Some(UserInteractionType::ContinueAfterPingFailure) => (
            "Server did not answer after it was created",
            "BinaryLane finished creating this server but got no reply when it pinged it. Often the server is up and simply is not answering pings — a firewall rule, or an image that blocks ICMP. It can also mean the server did not boot.",
            "Assume the server was created successfully despite the failed ping?",
            "Assume it succeeded",
            "Do not assume",
            false,
        ),
        Some(UserInteractionType::AllowUncleanPowerOff) => (
            "Server would not shut down cleanly",
            "BinaryLane asked this server to shut down and it did not comply. An unclean power off is the equivalent of pulling the plug: anything not yet written to disk is lost, and the filesystem may need repair on the next boot.",
            "Permit an unclean power off?",
            "Force power off",
            "Do not force it",
            true,
        ),
        None => (
            "BinaryLane needs an answer to continue",
            "This action is paused until you answer.",
            "Proceed with this action?",
            "Yes, continue",
            "No",
            false,
        ),
    };
    let aid = act.id;
    let body = col()
        .w_full()
        .padding(16.0)
        .gap(10.0)
        .child(
            text(format!("{} · action #{aid}", act.title))
                .font(type_::LABEL)
                .color(p.text_muted),
        )
        .child(text(explanation).font(type_::BODY).color(p.text).wrap())
        .child(text(question).font(type_::LABEL).color(p.text).wrap())
        .child(
            text(
                "This action stays paused until it is answered — it will not continue on its own.",
            )
            .font(type_::LABEL)
            .color(p.text_muted)
            .wrap(),
        );
    let proceed_btn = if danger {
        danger_btn("interaction-proceed-yes", confirm_lbl, p)
    } else {
        primary_btn("interaction-proceed-yes", confirm_lbl, p)
    };
    let footer = row()
        .w_full()
        .px(16.0)
        .py(12.0)
        .gap(8.0)
        .center_y()
        .child(
            secondary_btn("interaction-defer", "Decide later", p).on_press(
                move |st: &mut AppState| {
                    st.shell.suppressed_interaction_ids.push(aid);
                    st.interaction_prompt = None;
                },
            ),
        )
        .child(spacer())
        .child(
            secondary_btn("interaction-proceed-no", decline_lbl, p).on_press(
                move |st: &mut AppState| {
                    handle_intent(st, AppIntent::ProceedAction(aid));
                },
            ),
        )
        .child(proceed_btn.on_press(move |st: &mut AppState| {
            handle_intent(st, AppIntent::ProceedAction(aid));
        }));

    let dlg_failures = s.failures.for_dialog(s.shell.active_dialog_token);
    shared_modal(
        "interaction-modal",
        heading,
        if danger { p.danger } else { p.accent },
        520.0,
        p,
        &dlg_failures,
        None,
        body,
        Some(footer),
        None,
    )
}

/// Desktop sidebar section order and Lucide icons matching Electron BLDesk's `Sidebar.tsx`.
/// (`Settings` lives in the TitleBar gear icon on desktop, and in the compact strip on narrow windows.)
const SIDEBAR_SECTIONS: &[(ActiveSection, UiIcon, &str)] = &[
    (ActiveSection::Servers, UiIcon::Server, "Servers"),
    (
        ActiveSection::Templates,
        UiIcon::LayoutTemplate,
        "Templates",
    ),
    (ActiveSection::Vpcs, UiIcon::Network, "VPCs"),
    (ActiveSection::Firewall, UiIcon::Shield, "Firewall"),
    (
        ActiveSection::LoadBalancers,
        UiIcon::Layers,
        "Load Balancers",
    ),
    (ActiveSection::NetworkMap, UiIcon::Waypoints, "Network Map"),
    (ActiveSection::Heatmap, UiIcon::Heatmap, "Fleet Heatmap"),
    (ActiveSection::Dns, UiIcon::Globe, "DNS & Domains"),
    (ActiveSection::SshKeys, UiIcon::Key, "SSH Keys"),
    (
        ActiveSection::Billing,
        UiIcon::Receipt,
        "Billing & Invoices",
    ),
    (
        ActiveSection::Account,
        UiIcon::UserCircle,
        "Account Details",
    ),
    (ActiveSection::History, UiIcon::History, "History"),
    (ActiveSection::Help, UiIcon::HelpCircle, "Help"),
];

fn section_icon(sec: ActiveSection) -> UiIcon {
    match sec {
        ActiveSection::Servers => UiIcon::Server,
        ActiveSection::Templates => UiIcon::LayoutTemplate,
        ActiveSection::Vpcs => UiIcon::Network,
        ActiveSection::Firewall => UiIcon::Shield,
        ActiveSection::LoadBalancers => UiIcon::Layers,
        ActiveSection::NetworkMap => UiIcon::Waypoints,
        ActiveSection::Heatmap => UiIcon::Heatmap,
        ActiveSection::Dns => UiIcon::Globe,
        ActiveSection::SshKeys => UiIcon::Key,
        ActiveSection::Billing => UiIcon::Receipt,
        ActiveSection::Account => UiIcon::UserCircle,
        ActiveSection::History => UiIcon::History,
        ActiveSection::Help => UiIcon::HelpCircle,
        ActiveSection::Settings => UiIcon::Settings,
    }
}

fn server_subtab_label(tab: ServerTab) -> &'static str {
    match tab {
        ServerTab::Overview => "Overview",
        ServerTab::Terminal => "Remote Access",
        ServerTab::Usage => "Usage & Metrics",
        ServerTab::CloudInit => "Cloud-init",
        ServerTab::Network => "Network",
        ServerTab::Backups => "Backups",
        ServerTab::Firewall => "Firewall Rules",
        ServerTab::Settings => "Settings",
        ServerTab::Recovery => "Recovery & Rescue",
        ServerTab::ChangePlan => "Change Plan",
        ServerTab::Cancel => "Cancel Server",
    }
}

fn chrome_icon_btn(
    key: impl Into<String>,
    label: &str,
    icon: UiIcon,
    color: Color,
    active: bool,
    p: &ThemePalette,
) -> El {
    el().key(key.into())
        .role("button")
        .label(label.to_owned())
        .help(label.to_owned())
        .focusable(true)
        .press_on_return()
        .cursor(Cursor::Pointer)
        .size(28.0, 28.0)
        .radius(6.0)
        .fill(if active {
            p.chrome_active_bg
        } else {
            Color::TRANSPARENT
        })
        .hover_fill(p.chrome_hover)
        .press_fill(Color::WHITE.alpha(0.14))
        .center()
        .shrink()
        .child(ui_icon(icon, 15.0, color))
}

fn view_dark_mode_toggle(s: &AppState, p: &ThemePalette, collapsed: bool) -> El {
    if collapsed {
        let icon = if s.dark { UiIcon::Moon } else { UiIcon::Sun };
        let color = if s.dark {
            p.brand_gold
        } else {
            Color::srgb_u8(0xfb, 0xbf, 0x24)
        };
        return el()
            .key("titlebar-theme-btn")
            .role("button")
            .label(if s.dark {
                "Switch to Light Mode"
            } else {
                "Switch to Dark Mode"
            })
            .help(if s.dark {
                "Switch to Light Mode"
            } else {
                "Switch to Dark Mode"
            })
            .focusable(true)
            .press_on_return()
            .cursor(Cursor::Pointer)
            .w_full()
            .py(8.0)
            .radius(6.0)
            .hover_fill(p.chrome_hover)
            .center()
            .on_press(|st: &mut AppState| {
                st.dark = !st.dark;
            })
            .child(ui_icon(icon, 16.0, color));
    }

    let knob = el().size(12.0, 12.0).radius(6.0).fill(Color::WHITE);
    let mut track = row()
        .size(32.0, 16.0)
        .px(2.0)
        .radius(999.0)
        .center_y()
        .fill(if s.dark {
            p.brand_blue
        } else {
            Color::srgb_u8(71, 85, 105)
        });
    if s.dark {
        track = track.child(spacer()).child(knob);
    } else {
        track = track.child(knob).child(spacer());
    }

    row()
        .w_full()
        .py(4.0)
        .gap(8.0)
        .center()
        .child(ui_icon(
            UiIcon::Sun,
            14.0,
            if !s.dark {
                Color::srgb_u8(0xfb, 0xbf, 0x24)
            } else {
                Color::srgb_u8(108, 117, 125)
            },
        ))
        .child(
            el().key("titlebar-theme-btn")
                .role("button")
                .label(if s.dark {
                    "Switch to Light Mode"
                } else {
                    "Switch to Dark Mode"
                })
                .help("Toggle dark mode")
                .focusable(true)
                .press_on_return()
                .cursor(Cursor::Pointer)
                .on_press(|st: &mut AppState| {
                    st.dark = !st.dark;
                })
                .child(track),
        )
        .child(ui_icon(
            UiIcon::Moon,
            14.0,
            if s.dark {
                p.brand_gold
            } else {
                Color::srgb_u8(108, 117, 125)
            },
        ))
}

fn view_titlebar(s: &AppState, p: &ThemePalette, compact: bool) -> El {
    let zoom_pct = (s.zoom * 100.0).round() as u32;
    let settings_active = s.nav.section == ActiveSection::Settings;

    let mut wordmark = row()
        .gap(0.0)
        .center_y()
        .shrink()
        .child(text("binary").font(font::BRAND).color(p.brand_gold))
        .child(text("lane").font(font::BRAND).color(Color::WHITE));
    if !compact {
        wordmark = wordmark.child(
            el().ml(6.0)
                .px(6.0)
                .py(2.0)
                .radius(4.0)
                .fill(Color::BLACK.alpha(0.30))
                .border(1.0, p.chrome_divider)
                .shrink()
                .child(
                    text("BLDesk")
                        .font(type_::MONO_CAPTION)
                        .color(p.chrome_muted),
                ),
        );
    }

    let brand = row()
        .gap(8.0)
        .center_y()
        .shrink()
        .child(logo_icon_el(20.0))
        .child(wordmark);

    // Center Command Palette trigger pill
    let mut pal_content = row()
        .gap(8.0)
        .center_y()
        .child(ui_icon(UiIcon::Search, 14.0, p.chrome_muted))
        .child(
            text(if compact {
                "Search..."
            } else {
                "Search servers, DNS, actions..."
            })
            .font(font::LABEL)
            .color(p.chrome_muted),
        );
    if !compact {
        pal_content = pal_content.child(
            el().ml(12.0)
                .px(6.0)
                .py(1.5)
                .radius(4.0)
                .fill(Color::BLACK.alpha(0.40))
                .border(1.0, Color::WHITE.alpha(0.14))
                .shrink()
                .child(text("Ctrl+K").font(font::TINY).color(p.chrome_muted)),
        );
    }

    let palette_btn = el()
        .key("titlebar-palette-btn")
        .role("button")
        .label("Search servers, DNS, actions")
        .focusable(true)
        .press_on_return()
        .cursor(Cursor::Pointer)
        .px(12.0)
        .py(5.0)
        .radius(6.0)
        .fill(Color::BLACK.alpha(0.25))
        .border(1.0, p.chrome_divider)
        .hover_fill(Color::BLACK.alpha(0.40))
        .press_fill(Color::BLACK.alpha(0.50))
        .shrink()
        .on_press(|st: &mut AppState| {
            handle_intent(st, AppIntent::OpenPalette);
        })
        .child(pal_content);

    // Cohesive dark-chrome zoom segmented control (keeps zoom-out / zoom-reset / zoom-in keys)
    let zoom_seg_btn = |key: &str, label: String, w: f32| {
        el().key(key.to_owned())
            .role("button")
            .label(label.clone())
            .focusable(true)
            .press_on_return()
            .cursor(Cursor::Pointer)
            .w(w)
            .h(24.0)
            .hover_fill(Color::WHITE.alpha(0.10))
            .center()
            .child(text(label).font(font::BADGE).color(p.chrome_muted))
    };

    let zoom_pill = row()
        .h(26.0)
        .radius(6.0)
        .fill(Color::BLACK.alpha(0.25))
        .border(1.0, p.chrome_divider)
        .center_y()
        .shrink()
        .child(
            zoom_seg_btn("zoom-out", "−".to_owned(), 24.0).on_press(|st: &mut AppState| {
                st.zoom = step_zoom(st.zoom, ZoomAction::Out);
            }),
        )
        .child(el().w(1.0).h(14.0).fill(p.chrome_divider))
        .child(
            zoom_seg_btn("zoom-reset", format!("{zoom_pct}%"), 44.0).on_press(
                |st: &mut AppState| {
                    st.zoom = step_zoom(st.zoom, ZoomAction::Reset);
                },
            ),
        )
        .child(el().w(1.0).h(14.0).fill(p.chrome_divider))
        .child(
            zoom_seg_btn("zoom-in", "+".to_owned(), 24.0).on_press(|st: &mut AppState| {
                st.zoom = step_zoom(st.zoom, ZoomAction::In);
            }),
        );

    // Profile switcher pill (or blue Connect button when unauthenticated)
    let connected_label: Option<String> = s
        .active_profile
        .as_ref()
        .map(|pr| pr.name.clone())
        .or_else(|| {
            s.active_token.as_ref().map(|_| {
                s.fleet
                    .account
                    .as_ref()
                    .map(|a| a.email.clone())
                    .filter(|e| !e.trim().is_empty())
                    .unwrap_or_else(|| "API Token".to_owned())
            })
        });
    let profile_btn = if let Some(label) = connected_label {
        el().key("titlebar-profile-btn")
            .role("button")
            .label(format!("Active profile: {label}"))
            .focusable(true)
            .press_on_return()
            .cursor(Cursor::Pointer)
            .h(26.0)
            .px(8.0)
            .radius(6.0)
            .fill(Color::BLACK.alpha(0.30))
            .border(1.0, p.chrome_divider)
            .hover_fill(Color::BLACK.alpha(0.45))
            .center_y()
            .shrink()
            .on_press(|st: &mut AppState| {
                st.shell.auth.open(!st.profiles.is_empty());
                st.shell.enter_dialog_scope(&mut st.failures);
            })
            .child(
                row()
                    .gap(6.0)
                    .center_y()
                    .child(ui_icon(
                        UiIcon::ShieldCheck,
                        14.0,
                        Color::srgb_u8(0x34, 0xd3, 0x99),
                    ))
                    .child(
                        text(label)
                            .font(font::LABEL)
                            .color(p.chrome_text)
                            .max_w(160.0)
                            .truncate(),
                    )
                    .child(ui_icon(UiIcon::KeyRound, 12.0, p.chrome_muted)),
            )
    } else {
        el().key("titlebar-profile-btn")
            .role("button")
            .label("Connect")
            .focusable(true)
            .press_on_return()
            .cursor(Cursor::Pointer)
            .h(26.0)
            .px(10.0)
            .radius(6.0)
            .fill(p.brand_blue)
            .hover_fill(p.brand_blue_hover)
            .center_y()
            .shrink()
            .on_press(|st: &mut AppState| {
                st.shell.auth.open(!st.profiles.is_empty());
                st.shell.enter_dialog_scope(&mut st.failures);
            })
            .child(
                row()
                    .gap(6.0)
                    .center_y()
                    .child(ui_icon(UiIcon::KeyRound, 13.0, Color::WHITE))
                    .child(text("Connect").font(font::LABEL).color(Color::WHITE)),
            )
    };

    row()
        .key("titlebar")
        .w_full()
        .h(44.0)
        .shrink()
        .px(if compact { 8.0 } else { 12.0 })
        .gap(if compact { 6.0 } else { 8.0 })
        .center_y()
        .fill(p.chrome_bg)
        .child(brand)
        .child(spacer())
        .child(palette_btn)
        .child(spacer())
        .child(
            row()
                .gap(6.0)
                .center_y()
                .shrink()
                .child(zoom_pill)
                .child(profile_btn)
                .child(
                    chrome_icon_btn(
                        "titlebar-refresh-btn",
                        "Refresh fleet",
                        UiIcon::Refresh,
                        p.chrome_muted,
                        false,
                        p,
                    )
                    .on_press(|st: &mut AppState| {
                        handle_intent(st, AppIntent::RefreshFleet);
                    }),
                )
                .child(
                    chrome_icon_btn(
                        "titlebar-help-btn",
                        "Help",
                        UiIcon::HelpCircle,
                        p.chrome_muted,
                        false,
                        p,
                    )
                    .on_press(|st: &mut AppState| {
                        handle_intent(st, AppIntent::OpenHelp("getting-started".to_owned()));
                    }),
                )
                .child(
                    chrome_icon_btn(
                        "titlebar-settings-btn",
                        "Settings",
                        UiIcon::Settings,
                        if settings_active {
                            p.brand_gold
                        } else {
                            p.chrome_muted
                        },
                        settings_active,
                        p,
                    )
                    .on_press(|st: &mut AppState| {
                        handle_intent(st, AppIntent::Navigate(ActiveSection::Settings));
                    }),
                ),
        )
}

fn view_nav_sections(s: &AppState, p: &ThemePalette, collapsed: bool) -> El {
    let logo_header = el().w_full().h(56.0).shrink().center().child(if collapsed {
        logo_icon_el(19.0)
    } else {
        logo_full_el(28.0)
    });

    let mut items = col()
        .key("nav-col-sections-scroll")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec::default())
        .padding(8.0)
        .gap(2.0);

    for &(sec, icon, label) in SIDEBAR_SECTIONS {
        let active = s.nav.section == sec;
        let icon_color = if active {
            p.brand_gold
        } else {
            Color::srgb_u8(203, 213, 225) // slate-300
        };
        let label_color = if active { p.brand_gold } else { p.chrome_text };

        let content = if collapsed {
            el().w_full()
                .center()
                .child(ui_icon(icon, 16.0, icon_color))
        } else {
            let mut r = row()
                .w_full()
                .gap(12.0)
                .center_y()
                .child(ui_icon(icon, 16.0, icon_color))
                .child(
                    text(label)
                        .font(if active { font::NAV_ACTIVE } else { font::NAV })
                        .color(label_color)
                        .shrink()
                        .truncate(),
                );
            if sec == ActiveSection::Servers && !s.fleet.servers.is_empty() {
                r = r.child(spacer()).child(
                    el().px(6.0)
                        .py(1.0)
                        .radius(4.0)
                        .fill(if active {
                            p.brand_gold.alpha(0.20)
                        } else {
                            Color::BLACK.alpha(0.30)
                        })
                        .shrink()
                        .child(
                            text(s.fleet.servers.len().to_string())
                                .font(font::BADGE)
                                .color(if active {
                                    p.brand_gold
                                } else {
                                    Color::srgb_u8(203, 213, 225)
                                }),
                        ),
                );
            }
            r
        };

        let mut btn = el()
            .key(format!("nav-sec-{}", sec.slug()))
            .role("button")
            .label(label)
            .focusable(true)
            .press_on_return()
            .cursor(Cursor::Pointer)
            .w_full()
            .px(if collapsed { 0.0 } else { 12.0 })
            .py(if collapsed { 10.0 } else { 9.0 })
            .radius(6.0)
            .fill(if active {
                Color::WHITE.alpha(0.09)
            } else {
                Color::TRANSPARENT
            })
            .hover_fill(if active {
                Color::WHITE.alpha(0.11)
            } else {
                Color::WHITE.alpha(0.06)
            })
            .on_press(move |st: &mut AppState| {
                handle_intent(st, AppIntent::Navigate(sec));
            })
            .child(content);
        if collapsed {
            btn = btn.help(label);
        }
        items = items.child(btn);
    }

    let (status_color, status_label) = match s.shell.api_status {
        ApiConnStatus::Online => (Color::srgb_u8(0x10, 0xb9, 0x81), "API Online"),
        ApiConnStatus::Checking => (Color::srgb_u8(0xfb, 0xbf, 0x24), "Checking API"),
        ApiConnStatus::Refused => (Color::srgb_u8(0xf4, 0x3f, 0x5e), "API refused"),
        ApiConnStatus::Unreachable => (Color::srgb_u8(0xf4, 0x3f, 0x5e), "API offline"),
    };

    let mut footer = col()
        .w_full()
        .shrink()
        .padding(8.0)
        .gap(5.0)
        .child(view_dark_mode_toggle(s, p, collapsed));

    if !collapsed {
        footer = footer
            .child(
                row()
                    .w_full()
                    .px(10.0)
                    .py(6.0)
                    .gap(8.0)
                    .center_y()
                    .radius(4.0)
                    .fill(Color::BLACK.alpha(0.20))
                    .child(status_dot(status_color, 7.0))
                    .child(
                        text(status_label)
                            .font(font::BADGE)
                            .color(Color::srgb_u8(203, 213, 225)),
                    )
                    .child(spacer())
                    .child(ui_icon(UiIcon::Activity, 14.0, p.chrome_muted)),
            )
            .child(
                el().key("nav-mpanel-btn")
                    .role("button")
                    .label("Open mPanel Web")
                    .focusable(true)
                    .press_on_return()
                    .cursor(Cursor::Pointer)
                    .w_full()
                    .px(10.0)
                    .py(6.0)
                    .radius(4.0)
                    .border(1.0, p.chrome_divider)
                    .hover_fill(Color::WHITE.alpha(0.06))
                    .center()
                    .on_press(|st: &mut AppState| {
                        handle_intent(
                            st,
                            AppIntent::OpenExternalUrl("https://home.binarylane.com.au".to_owned()),
                        );
                    })
                    .child(
                        row()
                            .gap(6.0)
                            .center_y()
                            .child(
                                text("Open mPanel Web")
                                    .font(font::LABEL)
                                    .color(Color::srgb_u8(203, 213, 225)),
                            )
                            .child(ui_icon(UiIcon::ExternalLink, 12.0, p.chrome_muted)),
                    ),
            )
            .child(
                row()
                    .w_full()
                    .px(6.0)
                    .pt(2.0)
                    .center_y()
                    .justify_between()
                    .child(text("BLDesk").font(font::TINY).color(p.chrome_muted))
                    .child(
                        text(format!("v{}", env!("CARGO_PKG_VERSION")))
                            .font(font::TINY)
                            .color(Color::srgb_u8(203, 213, 225)),
                    ),
            );
    }

    col()
        .key("nav-col-sections")
        .w(if collapsed { 64.0 } else { 224.0 })
        .h_full()
        .min_h(0.0)
        .shrink()
        .fill(p.chrome_bg)
        .child(logo_header)
        .child(el().w_full().h(1.0).fill(p.chrome_divider))
        .child(items)
        .child(el().w_full().h(1.0).fill(p.chrome_divider))
        .child(footer)
}

fn view_nav_secondary(s: &AppState, p: &ThemePalette, sid: i64) -> El {
    let srv_name = s
        .fleet
        .server(sid)
        .map(|srv| srv.name.clone())
        .unwrap_or_else(|| format!("Server #{sid}"));

    let header = col()
        .w_full()
        .shrink()
        .padding(12.0)
        .gap(6.0)
        .child(
            el().key("nav-back-all-servers")
                .role("button")
                .label("All Servers")
                .focusable(true)
                .press_on_return()
                .cursor(Cursor::Pointer)
                .on_press(|st: &mut AppState| {
                    st.nav.selected_server_id = None;
                })
                .child(
                    row()
                        .gap(4.0)
                        .center_y()
                        .child(ui_icon(UiIcon::ChevronLeft, 14.0, p.link))
                        .child(text("All Servers").font(font::LABEL).color(p.link)),
                ),
        )
        .child(
            text(srv_name)
                .font(font::CARD_TITLE)
                .color(p.text)
                .w_full()
                .min_w(0.0)
                .truncate(),
        );

    let mut scroll_col = col()
        .key("nav-col-servers-scroll")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec::default())
        .padding(8.0)
        .gap(2.0);

    let inactive_fg = if p.dark {
        Color::srgb_u8(206, 212, 218)
    } else {
        Color::srgb_u8(73, 80, 87)
    };

    for &tab in ServerTab::ALL {
        let active = s.nav.server_tab == tab;
        scroll_col = scroll_col.child(
            el().key(format!("nav-srvtab-{}", tab.slug()))
                .role("button")
                .label(server_subtab_label(tab))
                .focusable(true)
                .press_on_return()
                .cursor(Cursor::Pointer)
                .w_full()
                .px(12.0)
                .py(7.0)
                .radius(4.0)
                .fill(if active {
                    p.brand_blue
                } else {
                    Color::TRANSPARENT
                })
                .hover_fill(if active {
                    p.brand_blue_hover
                } else if p.dark {
                    Color::WHITE.alpha(0.06)
                } else {
                    Color::BLACK.alpha(0.05)
                })
                .on_press(move |st: &mut AppState| {
                    st.nav.server_tab = tab;
                })
                .child(
                    text(server_subtab_label(tab))
                        .font(if active {
                            font::SUBNAV_ACTIVE
                        } else {
                            font::SUBNAV
                        })
                        .color(if active { Color::WHITE } else { inactive_fg }),
                ),
        );
    }

    col()
        .key("nav-col-servers")
        .w(160.0)
        .h_full()
        .min_h(0.0)
        .shrink()
        .fill(p.subnav)
        .child(header)
        .child(el().w_full().h(1.0).fill(p.border))
        .child(scroll_col)
}

fn view_compact_nav(s: &AppState, p: &ThemePalette) -> El {
    let mut strip = row()
        .key("nav-compact-strip")
        .w_full()
        .shrink()
        .px(8.0)
        .py(6.0)
        .gap(4.0)
        .center_y()
        .flex_wrap()
        .fill(p.chrome_bg);
    for &sec in ActiveSection::ALL {
        let active = s.nav.section == sec;
        let fg = if active {
            p.brand_gold
        } else {
            Color::srgb_u8(203, 213, 225)
        };
        strip = strip.child(
            el().key(format!("compact-sec-{}", sec.slug()))
                .role("button")
                .label(sec.label())
                .focusable(true)
                .press_on_return()
                .cursor(Cursor::Pointer)
                .px(8.0)
                .py(5.0)
                .radius(6.0)
                .fill(if active {
                    Color::WHITE.alpha(0.10)
                } else {
                    Color::TRANSPARENT
                })
                .hover_fill(Color::WHITE.alpha(0.07))
                .on_press(move |st: &mut AppState| {
                    handle_intent(st, AppIntent::Navigate(sec));
                })
                .child(
                    row()
                        .gap(5.0)
                        .center_y()
                        .child(ui_icon(section_icon(sec), 13.0, fg))
                        .child(text(sec.label()).font(font::BADGE).color(if active {
                            p.brand_gold
                        } else {
                            p.chrome_text
                        })),
                ),
        );
    }
    col()
        .w_full()
        .shrink()
        .child(strip)
        .child(el().w_full().h(1.0).fill(Color::BLACK.alpha(0.30)))
}

fn view_action_tracker_bar(s: &AppState, p: &ThemePalette) -> Option<El> {
    if s.active_actions.is_empty() && s.toast.is_none() {
        return None;
    }
    let mut bar = row()
        .key("action-tracker-bar")
        .w_full()
        .shrink()
        .px(12.0)
        .py(6.0)
        .gap(10.0)
        .center_y()
        .fill(p.surface);
    if let Some(act) = s.active_actions.last() {
        let (lbl, fg, bg) = if act.requires_interaction {
            ("Needs answer", p.warning, p.warning_soft)
        } else if act.status == "errored" {
            ("Errored", p.danger, p.danger_soft)
        } else if act.status == "completed" {
            ("Completed", p.success, p.success_soft)
        } else {
            ("Running", p.accent, p.accent_soft)
        };
        bar = bar.child(badge(lbl, fg, bg)).child(
            text(format!("{} (#{})", act.label, act.id))
                .font(type_::LABEL)
                .color(p.text),
        );
    }
    if let Some(msg) = &s.toast {
        bar = bar.child(text(msg.clone()).font(type_::LABEL).color(p.text_muted));
    }
    bar = bar.child(spacer()).child(
        secondary_btn("action-tracker-dismiss", "Dismiss", p).on_press(|st: &mut AppState| {
            st.toast = None;
            st.active_actions.retain(|a| a.status == "in-progress");
        }),
    );
    Some(bar)
}

fn view_center(
    s: &AppState,
    p: &ThemePalette,
    k: &Kit,
    cx: &mut Cx<AppState>,
    layer: &mut Vec<El>,
) -> El {
    match s.nav.section {
        ActiveSection::History => history::view(s, p, k, handle_intent),
        ActiveSection::Settings => settings::view(s, p, k, handle_intent),
        ActiveSection::Help => help::view(s, p, k, handle_intent),
        ActiveSection::Servers => {
            if s.nav.selected_server_id.is_some() {
                crate::views::detail::view(s, cx)
            } else {
                crate::views::fleet::view_servers(s, cx)
            }
        }
        ActiveSection::Heatmap => crate::views::fleet::view_heatmap(s, cx),
        ActiveSection::Templates => crate::views::fleet::view_templates(s, cx),
        ActiveSection::Firewall => {
            crate::views::network::view_firewall(s, p, k, layer, handle_intent)
        }
        ActiveSection::NetworkMap => {
            let win = cx.window_size();
            let vp = [(win.0 - 244.0).max(400.0), (win.1 - 120.0).max(320.0)];
            crate::views::network::view_network_map(s, p, k, vp, handle_intent)
        }
        ActiveSection::Vpcs => crate::views::network::view_vpcs(s, p, k, layer, handle_intent),
        ActiveSection::LoadBalancers => {
            crate::views::network::view_load_balancers(s, p, k, layer, handle_intent)
        }
        ActiveSection::Dns => crate::views::network::view_dns(s, p, k, layer, handle_intent),
        ActiveSection::SshKeys => crate::views::network::view_ssh_keys(s, p, k, handle_intent),
        ActiveSection::Account => crate::views::network::view_account(s, p, handle_intent),
        ActiveSection::Billing => crate::views::network::view_billing(s, p, handle_intent),
    }
}

/// Top-level Rune view function for `bldesk-app`.
pub fn view(s: &AppState, cx: &mut Cx<AppState>) -> El {
    let _applied_zoom = apply_zoom(cx, s.zoom);
    let win_size = cx.window_size();
    let effective_w = win_size.0;
    let compact = effective_w < COMPACT_NAV_WIDTH;
    let p = ThemePalette::for_mode(s.dark);
    let k = p.to_kit();

    let mut root = col()
        .key("root")
        .w_full()
        .h_full()
        .fill(p.bg)
        .child(view_titlebar(s, &p, compact))
        .child(el().w_full().h(1.0).fill(Color::BLACK.alpha(0.30)));

    if let Some(auth_err) = &s.shell.auth_error_banner {
        root = root.child(
            row()
                .key("auth-error-banner")
                .w_full()
                .shrink()
                .px(14.0)
                .py(8.0)
                .gap(10.0)
                .center_y()
                .fill(p.warning_soft)
                .child(
                    text(auth_err.clone())
                        .font(type_::LABEL)
                        .color(p.warning)
                        .grow(1.0)
                        .shrink(),
                )
                .child(
                    primary_btn("auth-banner-update", "Update API Token", &p).on_press(
                        |st: &mut AppState| {
                            st.shell.auth.open(!st.profiles.is_empty());
                            st.shell.enter_dialog_scope(&mut st.failures);
                        },
                    ),
                )
                .child(secondary_btn("auth-banner-dismiss", "×", &p).on_press(
                    |st: &mut AppState| {
                        st.shell.auth_error_banner = None;
                    },
                )),
        );
    }

    let mut layer: Vec<El> = Vec::new();
    let center = view_center(s, &p, &k, cx, &mut layer);

    if compact {
        root = root.child(view_compact_nav(s, &p));
        root = root.child(
            el().key("main-viewport")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .min_w(0.0)
                .child(center),
        );
    } else {
        let selected_sid = (s.nav.section == ActiveSection::Servers)
            .then_some(s.nav.selected_server_id)
            .flatten();
        let has_sub_nav = selected_sid.is_some();

        let mut ws = row()
            .key("workspace-row")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .child(view_nav_sections(s, &p, has_sub_nav))
            .child(el().w(1.0).h_full().fill(Color::BLACK.alpha(0.25)));

        if let Some(sid) = selected_sid {
            ws = ws
                .child(view_nav_secondary(s, &p, sid))
                .child(el().w(1.0).h_full().fill(p.border));
        }

        ws = ws.child(
            el().key("main-viewport")
                .grow(1.0)
                .min_w(0.0)
                .h_full()
                .min_h(0.0)
                .child(center),
        );
        root = root.child(ws);
    }

    if let Some(bar) = view_action_tracker_bar(s, &p) {
        root = root.child(bar);
    }

    for overlay in layer {
        root = root.child(overlay);
    }

    // Floating bottom-right FailureBanners (ONLY when no modal dialog is open).
    let floating = s.failures.floating();
    if !floating.is_empty() && s.confirm.is_none() && !s.shell.auth.is_open {
        let mut stack = col()
            .key("floating-failures")
            .pin(None, None, Some(16.0), Some(16.0))
            .w(340.0)
            .gap(8.0);
        for f in floating {
            let fid = f.id;
            stack = stack.child(
                row()
                    .w_full()
                    .gap(6.0)
                    .padding(10.0)
                    .radius(radius::MD)
                    .fill(p.surface)
                    .border(1.0, p.danger)
                    .child(error_banner(f.title.clone(), f.detail.as_deref(), &p).grow(1.0))
                    .child(
                        secondary_btn(format!("dismiss-fail-{fid}"), "×", &p).on_press(
                            move |st: &mut AppState| {
                                st.failures.dismiss(fid);
                            },
                        ),
                    ),
            );
        }
        root = root.child(stack);
    }

    // Command Palette overlay (Ctrl+K)
    if s.shell.palette.is_open {
        root = root.child(palette::view_overlay(s, &p, &k, handle_intent));
    }

    // Single shared Modal shell — Auth, InteractionPrompt, ConfirmDialog
    if s.shell.auth.is_open {
        let dlg_failures = s.failures.for_dialog(s.shell.active_dialog_token);
        root = root.child(shared_modal(
            "auth-modal",
            "API Token Vault",
            p.text,
            460.0,
            &p,
            &dlg_failures,
            None,
            auth::view_modal_body(s, &p, &k, handle_intent),
            None,
            Some(|st: &mut AppState| {
                st.shell.auth.close();
                st.shell.leave_dialog_scope(&mut st.failures);
            }),
        ));
    }

    // Create Server modal inside the single shared Modal shell.
    if s.fleet_ui.is_create_open()
        && s.confirm.is_none()
        && !s.shell.auth.is_open
        && s.interaction_prompt.is_none()
    {
        let create_w = (win_size.0 - 48.0).clamp(320.0, 920.0);
        let create_h = (win_size.1 - 72.0).clamp(280.0, 740.0);
        let dlg_failures = s.failures.for_dialog(s.shell.active_dialog_token);
        let create_body = crate::views::fleet::view_create_server_body(s, cx);
        root = root.child(shared_modal_with_max_height(
            "create-server-modal",
            "Add a Cloud Server",
            p.text,
            create_w,
            create_h,
            &p,
            &dlg_failures,
            None,
            create_body,
            None,
            Some(|st: &mut AppState| {
                st.fleet_ui.create.is_open = false;
                st.shell.leave_dialog_scope(&mut st.failures);
            }),
        ));
    }

    if let Some(act) = &s.interaction_prompt
        && s.confirm.is_none()
        && !s.shell.auth.is_open
    {
        root = root.child(view_interaction_prompt(s, act, &p));
    }

    if let Some(dialog) = &s.confirm {
        root = root.child(view_confirm_dialog(s, dialog, &p, &k));
    }

    root
}

/// Ensures `Arc<Mutex<Option<Tray>>>` is re-exported cleanly for `main.rs`.
pub type TraySlot = Arc<Mutex<Option<rune::Tray>>>;
