//! Parallel Broadcast SSH panel (`BroadcastPanel.tsx`).
//!
//! Security invariants:
//! - Always passes command via SSH post-authentication `remote_command` argument, NEVER keystrokes.
//! - Requires explicit `Severity::Destructive` confirmation through the shared `ConfirmDialog`
//!   (minted via `ConfirmGate`).
//! - Records command text and per-host exit codes in the originating profile's History — NEVER
//!   remote stdout/stderr output!

use std::collections::BTreeSet;
use std::sync::Arc;

use bldesk_core::api::schema::Server;
use bldesk_core::confirm::{
    ChangeId, ChangeOutcome, ChangePatch, ChangeTarget, ConfirmRequest, FieldChange, Severity,
};
use bldesk_core::pty::{PtySession, SessionStatus};
use bldesk_core::ssh::{LocalSshKeyMeta, SshTarget};
use bldesk_core::tags::TagMap;
use rune::tok::{Family, TextStyle, radius, type_};
use rune::{Cx, El, ScrollSpec, TextEdit, col, el, grid, row, text, text_input};

fn mono_style() -> TextStyle {
    TextStyle::new(11.5, 400.0).family(Family::SystemMono)
}

use crate::state::{AppIntent, AppState, PendingMutation};
use crate::theme::{ThemePalette, action_btn, badge, card, danger_btn, pill, secondary_btn};

use super::term_model::{BG_HEX, CellMetrics, FG_HEX, TerminalModel, color_u32};

/// Maximum broadcast command length (32 KiB, matching BLDesk `BroadcastPanel.tsx`).
pub const MAX_BROADCAST_CMD_LEN: usize = 32_768;

/// One target resolved for parallel broadcast preview.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BroadcastTarget {
    pub server_id: i64,
    pub server_name: String,
    pub host: String,
    pub key_path: Option<String>,
    pub key_label: String,
}

/// One skipped server during broadcast preview.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SkippedTarget {
    pub server_id: i64,
    pub server_name: String,
    pub reason: String,
}

/// Resolution output of broadcast target matching.
#[derive(Clone, Debug, Default)]
pub struct BroadcastPlan {
    pub eligible: Vec<BroadcastTarget>,
    pub skipped: Vec<SkippedTarget>,
    pub unmatched: Vec<String>,
}

/// Live result pane for a single broadcast host.
pub struct BroadcastHostPane {
    pub server_id: i64,
    pub server_name: String,
    pub host: String,
    pub model: TerminalModel,
    pub pty: Option<Arc<PtySession>>,
    pub error: Option<String>,
    pub exit_status: Option<String>,
    pub exit_code: Option<u32>,
    pub signal: Option<String>,
    pub finished: bool,
}

/// Active state of the Parallel Broadcast panel.
pub struct BroadcastState {
    pub expression: TextEdit,
    pub command: TextEdit,
    pub checked_ids: BTreeSet<i64>,
    pub busy: bool,
    pub notice: Option<String>,
    pub active_change_id: Option<ChangeId>,
    pub originating_profile: Option<String>,
    pub panes: Vec<BroadcastHostPane>,
}

impl Default for BroadcastState {
    fn default() -> Self {
        Self {
            expression: TextEdit::new(""),
            command: TextEdit::new(""),
            checked_ids: BTreeSet::new(),
            busy: false,
            notice: None,
            active_change_id: None,
            originating_profile: None,
            panes: Vec::new(),
        }
    }
}

fn primary_ipv4(server: &Server) -> Option<String> {
    server
        .networks
        .v4
        .iter()
        .find(|n| n.r#type == bldesk_core::api::schema::NetworkType::Public)
        .or_else(|| server.networks.v4.first())
        .map(|n| n.ip_address.clone())
}

fn glob_matches(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.to_lowercase().chars().collect();
    let t: Vec<char> = text.to_lowercase().chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let mut star: Option<usize> = None;
    let mut star_match = 0usize;
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            star_match = ti;
            pi += 1;
        } else if let Some(s) = star {
            pi = s + 1;
            star_match += 1;
            ti = star_match;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

/// Resolves target expression + checked servers into eligible hosts, missing-key skips, and unmatched tokens.
pub fn resolve_broadcast_plan(
    expression: &str,
    checked_ids: &BTreeSet<i64>,
    servers: &[Server],
    tags: &TagMap,
    keys: &[LocalSshKeyMeta],
    resolve_host_and_key: impl Fn(&Server) -> (Option<String>, Option<String>),
) -> BroadcastPlan {
    let mut matched_ids = BTreeSet::new();
    let mut unmatched = Vec::new();

    for &id in checked_ids {
        if servers.iter().any(|s| s.id == id) {
            matched_ids.insert(id);
        }
    }

    for raw in expression
        .split([',', ';'])
        .flat_map(|s| s.split_whitespace())
    {
        let tok = raw.trim();
        if tok.is_empty() {
            continue;
        }
        let mut hit = false;
        if let Some(tag) = tok.strip_prefix('@') {
            let tag_l = tag.to_lowercase();
            for s in servers {
                let s_tags = tags.get(&s.id);
                if s_tags.is_some_and(|list| list.iter().any(|t| t.eq_ignore_ascii_case(&tag_l))) {
                    matched_ids.insert(s.id);
                    hit = true;
                }
            }
        } else if let Some(id_str) = tok.strip_prefix('#') {
            if let Ok(id) = id_str.parse::<i64>()
                && servers.iter().any(|s| s.id == id)
            {
                matched_ids.insert(id);
                hit = true;
            }
        } else {
            for s in servers {
                if glob_matches(tok, &s.name) {
                    matched_ids.insert(s.id);
                    hit = true;
                }
            }
        }
        if !hit {
            unmatched.push(tok.to_owned());
        }
    }

    let mut eligible = Vec::new();
    let mut skipped = Vec::new();

    for s in servers {
        if !matched_ids.contains(&s.id) {
            continue;
        }
        let (host_opt, key_opt) = resolve_host_and_key(s);
        let Some(host) = host_opt.filter(|h| !h.trim().is_empty()) else {
            skipped.push(SkippedTarget {
                server_id: s.id,
                server_name: s.name.clone(),
                reason: "no SSH address".to_owned(),
            });
            continue;
        };
        if let Some(kp) = &key_opt
            && !kp.trim().is_empty()
            && !keys.is_empty()
            && !keys.iter().any(|k| &k.private_key_path == kp)
        {
            skipped.push(SkippedTarget {
                server_id: s.id,
                server_name: s.name.clone(),
                reason: "key missing".to_owned(),
            });
            continue;
        }
        let key_label = match &key_opt {
            Some(kp) if !kp.trim().is_empty() => keys
                .iter()
                .find(|k| &k.private_key_path == kp)
                .map(|k| k.name.clone())
                .unwrap_or_else(|| kp.clone()),
            _ => "ssh default".to_owned(),
        };
        eligible.push(BroadcastTarget {
            server_id: s.id,
            server_name: s.name.clone(),
            host,
            key_path: key_opt,
            key_label,
        });
    }

    BroadcastPlan {
        eligible,
        skipped,
        unmatched,
    }
}

/// Builds the shared `Destructive` confirmation request for a parallel broadcast command.
/// Notice: records command text only in History, never remote output.
pub fn build_broadcast_confirm_request(
    profile_id: &str,
    expression: &str,
    username: &str,
    command: &str,
    plan: &BroadcastPlan,
) -> ConfirmRequest {
    let target_label = if expression.trim().is_empty() {
        format!("{} servers", plan.eligible.len())
    } else {
        expression.trim().to_owned()
    };
    let mut notes = vec![
        "The command text is saved in local History. Do not include secrets.".to_owned(),
        "Closing SSH connections does not guarantee remote commands stop.".to_owned(),
    ];
    if !plan.skipped.is_empty() || !plan.unmatched.is_empty() {
        let skipped_txt = if plan.skipped.is_empty() {
            "none".to_owned()
        } else {
            plan.skipped
                .iter()
                .map(|s| format!("{} ({})", s.server_name, s.reason))
                .collect::<Vec<_>>()
                .join(", ")
        };
        let unmatched_txt = if plan.unmatched.is_empty() {
            "none".to_owned()
        } else {
            plan.unmatched.join(", ")
        };
        notes.push(format!(
            "Skipped: {skipped_txt}. Unmatched: {unmatched_txt}."
        ));
    }
    let changes = plan
        .eligible
        .iter()
        .map(|t| FieldChange {
            label: t.server_name.clone(),
            from: None,
            to: Some(format!("{username}@{}", t.host)),
        })
        .collect();
    let mut req = ConfirmRequest::new("Broadcast SSH command", target_label.clone())
        .profile(profile_id)
        .target(ChangeTarget::server(0, target_label.clone()))
        .severity(Severity::Destructive)
        .summary(format!(
            "Run this command in parallel on {} servers: {}",
            plan.eligible.len(),
            command
        ))
        .notes(notes)
        .changes(changes);
    req.confirm_label = Some("Run on all targets".to_owned());
    req.help_slug = Some("terminal".to_owned());
    if plan.eligible.len() > 5 {
        req = req.type_to_confirm(target_label);
    }
    req
}

/// Launches approved parallel broadcast sessions via SSH `remote_command` argument.
/// NEVER writes interactive keystrokes to the PTY!
pub fn execute_approved_broadcast(
    s: &mut AppState,
    targets: Vec<BroadcastTarget>,
    username: &str,
    port: u16,
    command: &str,
    change_id: Option<ChangeId>,
) {
    // Close any prior broadcast panes first.
    for pane in s.terminal.broadcast.panes.drain(..) {
        if let Some(pty) = pane.pty {
            pty.close();
        }
    }
    s.terminal.broadcast.busy = true;
    s.terminal.broadcast.active_change_id = change_id;
    s.terminal.broadcast.originating_profile = Some(s.active_profile_id());
    s.terminal.broadcast.notice = None;

    for target in targets {
        let mut ssh_target = SshTarget::new(&target.host)
            .user(if username.trim().is_empty() {
                "root"
            } else {
                username.trim()
            })
            .port(port);
        if let Some(kp) = &target.key_path
            && !kp.trim().is_empty()
        {
            ssh_target = ssh_target.key(kp);
        }
        let model = TerminalModel::new(80, 12);
        match PtySession::open(&ssh_target, Some(command), 80, 12, None, None) {
            Ok(pty) => {
                s.terminal.broadcast.panes.push(BroadcastHostPane {
                    server_id: target.server_id,
                    server_name: target.server_name,
                    host: target.host,
                    model,
                    pty: Some(Arc::new(pty)),
                    error: None,
                    exit_status: Some("running / authentication".to_owned()),
                    exit_code: None,
                    signal: None,
                    finished: false,
                });
            }
            Err(err) => {
                s.terminal.broadcast.panes.push(BroadcastHostPane {
                    server_id: target.server_id,
                    server_name: target.server_name,
                    host: target.host,
                    model,
                    pty: None,
                    error: Some(err),
                    exit_status: Some("launch failed".to_owned()),
                    exit_code: None,
                    signal: None,
                    finished: true,
                });
            }
        }
    }
    settle_broadcast_if_done(s);
}

/// Polls active broadcast PTYs for output and exit status, writing ONLY metadata to History.
pub fn poll_broadcast(s: &mut AppState) -> bool {
    let mut changed = false;
    for pane in &mut s.terminal.broadcast.panes {
        if let Some(pty) = &pane.pty {
            let out = pty.drain_output();
            if !out.is_empty() {
                pane.model.feed(&out);
                changed = true;
            }
            if !pane.finished
                && let SessionStatus::Exited { code, signal } = pty.status()
            {
                pane.finished = true;
                pane.exit_code = Some(code);
                pane.exit_status = Some(match &signal {
                    Some(sig) => format!("exit {code}, signal {sig}"),
                    None => format!("exit {code}"),
                });
                pane.signal = signal;
                changed = true;
            }
        }
    }
    if changed {
        settle_broadcast_if_done(s);
    }
    changed
}

fn settle_broadcast_if_done(s: &mut AppState) {
    let b = &mut s.terminal.broadcast;
    if !b.busy || b.panes.is_empty() {
        return;
    }
    if b.panes.iter().any(|p| !p.finished) {
        return;
    }
    b.busy = false;
    let failed = b
        .panes
        .iter()
        .any(|p| p.error.is_some() || p.exit_code != Some(0) || p.signal.is_some());
    // Metadata ONLY: remote stdout/stderr must NEVER enter History!
    let detail = b
        .panes
        .iter()
        .map(|p| {
            if p.error.is_some() {
                format!("{}: SSH launch failed", p.server_name)
            } else {
                format!(
                    "{}: {}",
                    p.server_name,
                    p.exit_status.as_deref().unwrap_or("exited")
                )
            }
        })
        .collect::<Vec<_>>()
        .join("; ");
    if let (Some(_profile), Some(cid)) = (b.originating_profile.take(), b.active_change_id.take()) {
        s.history.update(
            &cid,
            ChangePatch {
                outcome: Some(if failed {
                    ChangeOutcome::Errored
                } else {
                    ChangeOutcome::Completed
                }),
                action_id: None,
                detail: Some(detail),
                target: None,
            },
        );
    }
}

pub fn view_broadcast_panel(s: &AppState, p: &ThemePalette, _cx: &mut Cx<AppState>) -> El {
    let b = &s.terminal.broadcast;
    let plan = resolve_broadcast_plan(
        &b.expression.text,
        &b.checked_ids,
        &s.fleet.servers,
        &s.tags,
        &s.terminal.local_keys,
        |srv| {
            let host = s.terminal.resolve_host(srv).or_else(|| primary_ipv4(srv));
            let key = s.terminal.key_associations.get(&srv.id).cloned();
            (host, key)
        },
    );

    let can_run = !b.busy && !b.command.text.trim().is_empty() && !plan.eligible.is_empty();

    let mut header = row()
        .w_full()
        .gap(10.0)
        .center_y()
        .justify_between()
        .child(
            text("Broadcast SSH")
                .role("heading")
                .level(2)
                .font(type_::TITLE)
                .color(p.text),
        )
        .child(
            secondary_btn("btn-broadcast-close", "Close broadcast", p).on_press(
                |app: &mut AppState| {
                    app.terminal.broadcast_open = false;
                },
            ),
        );
    header = header.shrink();

    let mut checkbox_row = row().w_full().gap(6.0).flex_wrap();
    for srv in &s.fleet.servers {
        let checked = b.checked_ids.contains(&srv.id);
        let id = srv.id;
        let lbl = if checked {
            format!("☑ {}", srv.name)
        } else {
            format!("☐ {}", srv.name)
        };
        checkbox_row = checkbox_row.child(
            action_btn(
                format!("bcast-chk-{id}"),
                lbl,
                if checked { p.accent } else { p.text_muted },
                if checked {
                    p.accent_soft
                } else {
                    p.surface_alt
                },
                if checked { p.accent } else { p.border },
                !b.busy,
            )
            .on_press(move |app: &mut AppState| {
                if !app.terminal.broadcast.checked_ids.remove(&id) {
                    app.terminal.broadcast.checked_ids.insert(id);
                }
            }),
        );
    }

    let mut target_rows = col().w_full().gap(3.0);
    for t in &plan.eligible {
        target_rows = target_rows.child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(text(&t.server_name).font(type_::LABEL).color(p.text))
                .child(text(&t.host).font(mono_style()).color(p.text_muted))
                .child(pill(format!("key: {}", t.key_label), p)),
        );
    }

    let skipped_text = if plan.skipped.is_empty() {
        "none".to_owned()
    } else {
        plan.skipped
            .iter()
            .map(|x| format!("{} ({})", x.server_name, x.reason))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let unmatched_text = if plan.unmatched.is_empty() {
        "none".to_owned()
    } else {
        plan.unmatched.join(", ")
    };

    let form_card = card(p)
        .child(
            text("Parallel remote commands. User and port come from the connect bar. Each host uses its associated key, then SSH defaults. Command text is saved in History; output is not.")
                .font(type_::LABEL)
                .color(p.text_muted)
                .wrap(),
        )
        .child(
            col()
                .w_full()
                .gap(4.0)
                .child(text("Targets (glob, @tag, #id)").font(type_::LABEL).color(p.text))
                .child(
                    text_input(&b.expression, mono_style())
                        .key("bcast-expression")
                        .label("Broadcast targets")
                        .placeholder("wp-*, @web, #1001", p.text_dim)
                        .single_line()
                        .w_full()
                        .h(32.0)
                        .px(8.0)
                        .radius(radius::SM)
                        .fill(p.surface_alt)
                        .border(1.0, p.border)
                        .color(p.text)
                        .on_edit(|app: &mut AppState| &mut app.terminal.broadcast.expression),
                ),
        )
        .child(checkbox_row)
        .child(
            col()
                .w_full()
                .gap(4.0)
                .padding(8.0)
                .radius(radius::SM)
                .fill(p.surface_alt)
                .border(1.0, p.border_subtle)
                .child(
                    text(format!("Eligible ({})", plan.eligible.len()))
                        .font(type_::LABEL)
                        .color(p.text),
                )
                .child(target_rows)
                .child(
                    text(format!("Skipped ({}): {skipped_text}", plan.skipped.len()))
                        .font(type_::LABEL)
                        .color(if plan.skipped.is_empty() { p.text_muted } else { p.warning })
                        .wrap(),
                )
                .child(
                    text(format!("Unmatched: {unmatched_text}"))
                        .font(type_::LABEL)
                        .color(p.text_muted)
                        .wrap(),
                ),
        )
        .child(
            col()
                .w_full()
                .gap(4.0)
                .child(text("Command (executed via SSH remote-command arg, never keystrokes)").font(type_::LABEL).color(p.text))
                .child(
                    text_input(&b.command, mono_style())
                        .key("bcast-command")
                        .label("Broadcast command")
                        .placeholder("uname -a && uptime", p.text_dim)
                        .w_full()
                        .h(56.0)
                        .px(8.0)
                        .py(6.0)
                        .radius(radius::SM)
                        .fill(p.surface_alt)
                        .border(1.0, p.border)
                        .color(p.text)
                        .on_edit(|app: &mut AppState| &mut app.terminal.broadcast.command),
                ),
        )
        .child(
            row()
                .w_full()
                .gap(10.0)
                .center_y()
                .child(
                    danger_btn(
                        "bcast-run",
                        if b.busy { "Broadcast in progress" } else { "Run broadcast" },
                        p,
                    )
                    .on_press(move |app: &mut AppState| {
                        let cmd = app.terminal.broadcast.command.text.trim().to_owned();
                        if app.terminal.broadcast.busy || cmd.is_empty() || cmd.len() > MAX_BROADCAST_CMD_LEN {
                            return;
                        }
                        let plan = resolve_broadcast_plan(
                            &app.terminal.broadcast.expression.text,
                            &app.terminal.broadcast.checked_ids,
                            &app.fleet.servers,
                            &app.tags,
                            &app.terminal.local_keys,
                            |srv| {
                                let host = app.terminal.resolve_host(srv).or_else(|| primary_ipv4(srv));
                                let key = app.terminal.key_associations.get(&srv.id).cloned();
                                (host, key)
                            },
                        );
                        if plan.eligible.is_empty() {
                            return;
                        }
                        let user = if app.terminal.connect_user.text.trim().is_empty() {
                            "root".to_owned()
                        } else {
                            app.terminal.connect_user.text.trim().to_owned()
                        };
                        let req = build_broadcast_confirm_request(
                            &app.active_profile_id(),
                            &app.terminal.broadcast.expression.text,
                            &user,
                            &cmd,
                            &plan,
                        );
                        // Store the request via shared confirmation dialog (pending intent picked up).
                        app.terminal.pending_intents.push(AppIntent::OpenConfirm(
                            req,
                            PendingMutation::LocalOnly { tag_action: None },
                        ));
                    }),
                )
                .child(if can_run {
                    badge("Destructive confirm required", p.danger, p.danger_soft)
                } else {
                    pill("Select targets & enter a command", p)
                }),
        );

    let mut panes_col = col().w_full().gap(10.0);
    let metrics = CellMetrics::measure(12.0, 1.25);
    let term_bg = color_u32(BG_HEX);
    let term_fg = color_u32(FG_HEX);
    for pane in &b.panes {
        let status = pane.exit_status.as_deref().unwrap_or("running");
        let bad = pane.error.is_some() || (pane.finished && pane.exit_code != Some(0));
        let ok = pane.finished && pane.exit_code == Some(0);
        let status_fg = if bad {
            p.danger
        } else if ok {
            p.success
        } else {
            p.warning
        };
        let status_bg = if bad {
            p.danger_soft
        } else if ok {
            p.success_soft
        } else {
            p.warning_soft
        };
        let mut pane_card = col()
            .w_full()
            .radius(radius::MD)
            .fill(p.surface)
            .border(1.0, p.border)
            .child(
                row()
                    .w_full()
                    .px(10.0)
                    .py(6.0)
                    .justify_between()
                    .center_y()
                    .child(
                        text(format!("{} ({})", pane.server_name, pane.host))
                            .font(type_::LABEL)
                            .color(p.text),
                    )
                    .child(badge(status, status_fg, status_bg)),
            );
        if let Some(err) = &pane.error {
            pane_card = pane_card.child(
                el().padding(8.0)
                    .child(text(err.clone()).font(mono_style()).color(p.danger).wrap()),
            );
        } else {
            let rows = pane.model.build_grid_rows_cached(metrics);
            pane_card = pane_card.child(
                el().w_full()
                    .h(180.0)
                    .px(8.0)
                    .py(6.0)
                    .fill(term_bg)
                    .clip_soft(0.0)
                    .child(
                        grid(pane.model.cols(), metrics.cell_w, metrics.cell_h, rows)
                            .key(format!("bcast-grid-{}", pane.server_id))
                            .label(format!("Broadcast output for {}", pane.server_name))
                            .color(term_fg),
                    ),
            );
        }
        panes_col = panes_col.child(pane_card);
    }

    col()
        .key("broadcast-panel")
        .w_full()
        .h_full()
        .min_h(0.0)
        .scroll(ScrollSpec::default())
        .gap(12.0)
        .padding(12.0)
        .child(header)
        .child(form_card)
        .child(panes_col)
}
