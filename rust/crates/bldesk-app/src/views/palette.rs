//! Verb-first Command Palette (`Ctrl+K`, port of BLDesk's `CommandPalette.tsx`).
//!
//! Backed by `bldesk_core::commands` (all 16 verbs, aliases, glob/ID/IP/`@group`/`@tag` targets,
//! status partitioning, target-list review panel minting `ReviewedPalettePlan`, and help search).

use bldesk_core::api::schema::{
    BackupReplacementStrategy, BackupSlot, ServerActionBody, SubmittableActionBody,
};
use bldesk_core::commands::{
    ParsedCommand, PowerVerb, TargetPlan, VERB_SPECS, build_target_plan, detect_verb,
    parse_command, verbs_matching,
};
use bldesk_core::confirm::{ConfirmGate, Severity};
use bldesk_core::deeplink::{DeepLink, format_deep_link};
use bldesk_core::help::{INITIAL_HELP_LIMIT, search_help_limited};
use bldesk_core::tags::{TargetServer, normalise_tag};
use rune::tok::{radius, type_};
use rune::{Cursor, El, ScrollSpec, TextEdit, col, el, row, spacer, text};
use rune_kit::{Kit, TextInput};

use crate::icons::{UiIcon, ui_icon};
use crate::state::{ActiveSection, AppIntent, AppState, LocalTagMutation, ServerTab};
use crate::theme::{ThemePalette, badge, primary_btn, secondary_btn};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PaletteStage {
    #[default]
    Input,
    Confirm,
    Done,
}

#[derive(Clone, Debug)]
pub struct PaletteOutcome {
    pub target: String,
    pub ok: bool,
    pub detail: String,
}

/// Active state of the `Ctrl+K` Command Palette.
#[derive(Default)]
pub struct PaletteState {
    pub is_open: bool,
    pub query: TextEdit,
    pub selected_index: usize,
    pub stage: PaletteStage,
    pub outcomes: Vec<PaletteOutcome>,
    pub notice: Option<String>,
    pub recent: Vec<String>,
    pub review_plan: Option<PendingPalettePlan>,
}

#[derive(Clone, Debug)]
pub struct PendingPalettePlan {
    pub verb_label: String,
    pub severity: Severity,
    pub summary: String,
    pub target_ids: Vec<i64>,
    pub target_names: Vec<String>,
    pub body: SubmittableActionBody,
}

impl PaletteState {
    pub fn open(&mut self) {
        self.is_open = true;
        self.query = TextEdit::new("");
        self.selected_index = 0;
        self.stage = PaletteStage::Input;
        self.outcomes.clear();
        self.notice = None;
        self.review_plan = None;
    }

    pub fn close(&mut self) {
        self.is_open = false;
        self.stage = PaletteStage::Input;
        self.review_plan = None;
    }

    pub fn remember(&mut self, cmd: &str) {
        let trimmed = cmd.trim();
        if trimmed.is_empty() {
            return;
        }
        self.recent.retain(|r| r != trimmed);
        self.recent.insert(0, trimmed.to_owned());
        self.recent.truncate(8);
    }
}

fn project_servers(s: &AppState) -> Vec<TargetServer> {
    s.fleet
        .servers
        .iter()
        .map(|srv| {
            let mut ts = TargetServer::new(srv.id, srv.name.clone())
                .with_status(srv.status.as_str().to_owned());
            for v4 in &srv.networks.v4 {
                if v4.r#type == bldesk_core::api::schema::NetworkType::Public {
                    ts.public_ipv4.push(v4.ip_address.clone());
                }
                ts.ipv4_addresses.push(v4.ip_address.clone());
            }
            ts
        })
        .collect()
}

fn power_body(verb: PowerVerb) -> SubmittableActionBody {
    let inner = match verb {
        PowerVerb::Reboot => ServerActionBody::Reboot,
        PowerVerb::Shutdown => ServerActionBody::Shutdown,
        PowerVerb::Poweroff => ServerActionBody::PowerOff,
        PowerVerb::Start => ServerActionBody::PowerOn,
        PowerVerb::Cycle => ServerActionBody::PowerCycle,
    };
    SubmittableActionBody::Spec(inner)
}

fn resolve_plan(s: &AppState, expression: &str) -> TargetPlan {
    let projected = project_servers(s);
    build_target_plan(expression, &projected, &s.tags, &[])
}

pub struct PaletteRow {
    pub key: String,
    pub title: String,
    pub subtitle: Option<String>,
    pub category: &'static str,
    pub action: PaletteRowAction,
}

#[allow(clippy::large_enum_variant)]
pub enum PaletteRowAction {
    Fill(String),
    Navigate(ActiveSection),
    OpenServer(i64, ServerTab),
    OpenHelp(String, Option<String>),
    AskHelp(String),
    CopyLink(String),
    OpenSsh(i64),
    OpenConsole(i64),
    ApplyLocalTag(LocalTagMutation, String),
    ReviewPlan(PendingPalettePlan),
    CreateFromTemplate(String, String),
    Noop,
}

pub fn build_rows(s: &AppState) -> (Option<String>, Vec<PaletteRow>) {
    let q = s.shell.palette.query.text.trim();
    let parsed = parse_command(q);
    let mut rows = Vec::new();

    let Some(cmd) = parsed else {
        // Empty or plain search mode
        if q.is_empty() {
            for r in &s.shell.palette.recent {
                rows.push(PaletteRow {
                    key: format!("pal-recent-{r}"),
                    title: r.clone(),
                    subtitle: None,
                    category: "Recent",
                    action: PaletteRowAction::Fill(format!("{r} ")),
                });
            }
            for spec in VERB_SPECS.iter().take(6) {
                let first = spec.usage.split_whitespace().next().unwrap_or("");
                rows.push(PaletteRow {
                    key: format!("pal-verb-{first}"),
                    title: spec.usage.to_owned(),
                    subtitle: Some(spec.summary.to_owned()),
                    category: "Command",
                    action: PaletteRowAction::Fill(format!("{first} ")),
                });
            }
        } else if !q.contains(' ') {
            for spec in verbs_matching(q) {
                let first = spec.usage.split_whitespace().next().unwrap_or("");
                rows.push(PaletteRow {
                    key: format!("pal-verb-{first}"),
                    title: spec.usage.to_owned(),
                    subtitle: Some(spec.summary.to_owned()),
                    category: "Command",
                    action: PaletteRowAction::Fill(format!("{first} ")),
                });
            }
        }

        let needle = q.to_ascii_lowercase();
        for &sec in ActiveSection::ALL {
            let title = format!("Go to {}", sec.label());
            if needle.is_empty()
                || title.to_ascii_lowercase().contains(&needle)
                || sec.slug().contains(&needle)
            {
                rows.push(PaletteRow {
                    key: format!("pal-nav-{}", sec.slug()),
                    title,
                    subtitle: None,
                    category: "Navigation",
                    action: PaletteRowAction::Navigate(sec),
                });
            }
        }

        for srv in &s.fleet.servers {
            let ip = srv
                .networks
                .v4
                .first()
                .map(|n| n.ip_address.as_str())
                .unwrap_or("No IP");
            let sub = format!("{ip} · {} · {} vCPU", srv.region.slug, srv.vcpus);
            if needle.is_empty()
                || srv.name.to_ascii_lowercase().contains(&needle)
                || sub.to_ascii_lowercase().contains(&needle)
            {
                rows.push(PaletteRow {
                    key: format!("pal-srv-{}", srv.id),
                    title: srv.name.clone(),
                    subtitle: Some(sub),
                    category: "Servers",
                    action: PaletteRowAction::OpenServer(srv.id, ServerTab::Overview),
                });
            }
        }

        // Help search hits (capped at INITIAL_HELP_LIMIT)
        if !needle.is_empty() {
            for hit in search_help_limited(q, INITIAL_HELP_LIMIT) {
                rows.push(PaletteRow {
                    key: format!("pal-help-{}", hit.page.slug),
                    title: hit.page.title.clone(),
                    subtitle: Some(hit.page.summary.clone()),
                    category: "Help",
                    action: PaletteRowAction::OpenHelp(hit.page.slug.clone(), hit.heading.clone()),
                });
            }
        }

        let header = if q.is_empty() {
            Some("Type a verb: restart, shutdown, start, backup, ssh, open, console, link, dns, tag, go — or ? for help".to_owned())
        } else {
            None
        };
        return (header, rows);
    };

    match cmd {
        ParsedCommand::Help { query } => {
            if let Some(hq) = query {
                let hits = search_help_limited(&hq, INITIAL_HELP_LIMIT);
                for hit in hits {
                    rows.push(PaletteRow {
                        key: format!("pal-help-{}", hit.page.slug),
                        title: hit.page.title.clone(),
                        subtitle: Some(hit.page.summary.clone()),
                        category: "Help",
                        action: PaletteRowAction::OpenHelp(
                            hit.page.slug.clone(),
                            hit.heading.clone(),
                        ),
                    });
                }
                (Some("Help for BLDesk".to_owned()), rows)
            } else {
                for spec in VERB_SPECS
                    .iter()
                    .filter(|s| s.verb != bldesk_core::commands::Verb::Help)
                {
                    let first = spec.usage.split_whitespace().next().unwrap_or("");
                    rows.push(PaletteRow {
                        key: format!("pal-hverb-{first}"),
                        title: spec.usage.to_owned(),
                        subtitle: Some(spec.summary.to_owned()),
                        category: if spec.mutates { "Action" } else { "Navigate" },
                        action: PaletteRowAction::Fill(format!("{first} ")),
                    });
                }
                (
                    Some("Commands. Targets accept names, globs (wp-*), #id, IPv4 prefixes, and comma lists.".to_owned()),
                    rows,
                )
            }
        }
        ParsedCommand::Ask { query } => {
            rows.push(PaletteRow {
                key: "pal-ask-bl".to_owned(),
                title: query.clone(),
                subtitle: Some("Send visible query text to Ask BinaryLane".to_owned()),
                category: "Help",
                action: PaletteRowAction::AskHelp(query),
            });
            (
                Some(
                    "Ask about published BinaryLane articles. Leave out account details."
                        .to_owned(),
                ),
                rows,
            )
        }
        ParsedCommand::Incomplete { usage, problem, .. } => {
            let msg = problem.unwrap_or_else(|| format!("Usage: {usage}"));
            for srv in &s.fleet.servers {
                rows.push(PaletteRow {
                    key: format!("pal-pick-{}", srv.id),
                    title: srv.name.clone(),
                    subtitle: Some(srv.region.slug.clone()),
                    category: "Target",
                    action: PaletteRowAction::Fill(format!("{} {} ", q, srv.name)),
                });
            }
            (Some(msg), rows)
        }
        ParsedCommand::Go { tab } => {
            if let Some(sec) = ActiveSection::from_slug(&tab) {
                rows.push(PaletteRow {
                    key: format!("pal-go-{tab}"),
                    title: format!("Open the {tab} tab"),
                    subtitle: None,
                    category: "Navigate",
                    action: PaletteRowAction::Navigate(sec),
                });
            }
            (Some(format!("Go to {tab}")), rows)
        }
        ParsedCommand::Create { hostname, template } => {
            rows.push(PaletteRow {
                key: "pal-create-tpl".to_owned(),
                title: format!("New server {hostname} from “{template}”"),
                subtitle: Some("Open the Templates view prefilled".to_owned()),
                category: "Create",
                action: PaletteRowAction::CreateFromTemplate(template, hostname),
            });
            (Some("Create server from template".to_owned()), rows)
        }
        ParsedCommand::Power { verb, targets } => {
            let plan = resolve_plan(s, &targets);
            let severity = match verb {
                PowerVerb::Poweroff | PowerVerb::Cycle => Severity::Destructive,
                _ => Severity::Normal,
            };
            let label = verb.label().to_owned();
            if !plan.eligible.is_empty() {
                let ids: Vec<i64> = plan.eligible.iter().map(|m| m.server.id).collect();
                let names: Vec<String> = plan
                    .eligible
                    .iter()
                    .map(|m| m.server.name.clone())
                    .collect();
                let batch = PendingPalettePlan {
                    verb_label: label.clone(),
                    severity,
                    summary: format!("Palette: {q}"),
                    target_ids: ids,
                    target_names: names.clone(),
                    body: power_body(verb),
                };
                rows.push(PaletteRow {
                    key: "pal-review-power".to_owned(),
                    title: format!("Review {label} on {} server(s)", names.len()),
                    subtitle: Some(names.join(", ")),
                    category: "Review",
                    action: PaletteRowAction::ReviewPlan(batch),
                });
            }
            for sk in &plan.skipped {
                rows.push(PaletteRow {
                    key: format!("pal-skip-{}", sk.matched.server.id),
                    title: sk.matched.server.name.clone(),
                    subtitle: Some(format!("skipped — {}", sk.reason)),
                    category: "Skip",
                    action: PaletteRowAction::Noop,
                });
            }
            let header = if plan.eligible.is_empty() && plan.skipped.is_empty() {
                format!("No server matches \"{targets}\".")
            } else {
                format!(
                    "{label} — {} eligible, {} skipped",
                    plan.eligible.len(),
                    plan.skipped.len()
                )
            };
            (Some(header), rows)
        }
        ParsedCommand::Backup { targets, label } => {
            let plan = resolve_plan(s, &targets);
            let lbl = match &label {
                Some(l) => format!("Backup \"{l}\""),
                None => "Take temporary backup".to_owned(),
            };
            if !plan.eligible.is_empty() {
                let ids: Vec<i64> = plan.eligible.iter().map(|m| m.server.id).collect();
                let names: Vec<String> = plan
                    .eligible
                    .iter()
                    .map(|m| m.server.name.clone())
                    .collect();
                let body = SubmittableActionBody::Spec(ServerActionBody::TakeBackup {
                    backup_id_to_replace: None,
                    backup_type: Some(BackupSlot::Temporary),
                    label,
                    replacement_strategy: BackupReplacementStrategy::Oldest,
                });
                let batch = PendingPalettePlan {
                    verb_label: lbl.clone(),
                    severity: Severity::Normal,
                    summary: format!("Palette: {q}"),
                    target_ids: ids,
                    target_names: names.clone(),
                    body,
                };
                rows.push(PaletteRow {
                    key: "pal-review-backup".to_owned(),
                    title: format!("Review {lbl} on {} server(s)", names.len()),
                    subtitle: Some(names.join(", ")),
                    category: "Review",
                    action: PaletteRowAction::ReviewPlan(batch),
                });
            }
            (
                Some(format!("{lbl} — {} target(s)", plan.eligible.len())),
                rows,
            )
        }
        ParsedCommand::Tag { op, tag, targets } => {
            let plan = resolve_plan(s, &targets);
            let clean = normalise_tag(&tag);
            if clean.is_empty() || plan.eligible.is_empty() {
                return (Some(format!("No matching servers for tag @{tag}.")), rows);
            }
            let ids: Vec<i64> = plan.eligible.iter().map(|m| m.server.id).collect();
            let present = matches!(op, bldesk_core::commands::TagOp::Add);
            let msg = format!(
                "{} @{clean} on {} server(s)",
                if present { "Tagged" } else { "Untagged" },
                ids.len()
            );
            rows.push(PaletteRow {
                key: "pal-tag-apply".to_owned(),
                title: msg.clone(),
                subtitle: Some("Local only — no API call".to_owned()),
                category: "Tags",
                action: PaletteRowAction::ApplyLocalTag(
                    LocalTagMutation::SetTag {
                        server_ids: ids,
                        tag: clean,
                        present,
                    },
                    msg,
                ),
            });
            (
                Some(format!("{} server(s) matched", plan.eligible.len())),
                rows,
            )
        }
        ParsedCommand::Ssh { target, .. } => {
            let plan = resolve_plan(s, &target);
            for m in &plan.eligible {
                rows.push(PaletteRow {
                    key: format!("pal-ssh-{}", m.server.id),
                    title: format!("SSH as root to {}", m.server.name),
                    subtitle: m.server.public_ipv4.first().cloned(),
                    category: "SSH",
                    action: PaletteRowAction::OpenSsh(m.server.id),
                });
            }
            (
                Some(format!("SSH — {} match(es)", plan.eligible.len())),
                rows,
            )
        }
        ParsedCommand::Console { target } => {
            let plan = resolve_plan(s, &target);
            for m in &plan.eligible {
                rows.push(PaletteRow {
                    key: format!("pal-con-{}", m.server.id),
                    title: format!("Open rescue console for {}", m.server.name),
                    subtitle: None,
                    category: "Console",
                    action: PaletteRowAction::OpenConsole(m.server.id),
                });
            }
            (
                Some(format!(
                    "Rescue console — {} match(es)",
                    plan.eligible.len()
                )),
                rows,
            )
        }
        ParsedCommand::Open {
            target,
            sub_tab,
            console,
        } => {
            let plan = resolve_plan(s, &target);
            let tab = sub_tab
                .as_deref()
                .and_then(ServerTab::from_slug)
                .unwrap_or(ServerTab::Overview);
            for m in &plan.eligible {
                rows.push(PaletteRow {
                    key: format!("pal-open-{}", m.server.id),
                    title: if console {
                        format!("Open rescue console for {}", m.server.name)
                    } else {
                        format!("Open {} ({})", m.server.name, tab.label())
                    },
                    subtitle: m.server.public_ipv4.first().cloned(),
                    category: "Open",
                    action: if console {
                        PaletteRowAction::OpenConsole(m.server.id)
                    } else {
                        PaletteRowAction::OpenServer(m.server.id, tab)
                    },
                });
            }
            (Some(format!("{} match(es)", plan.eligible.len())), rows)
        }
        ParsedCommand::Link { target, sub_tab } => {
            let plan = resolve_plan(s, &target);
            for m in &plan.eligible {
                let url = format_deep_link(&DeepLink::Server {
                    server_id: m.server.id as u64,
                    sub_tab: sub_tab.clone(),
                    account: None,
                });
                rows.push(PaletteRow {
                    key: format!("pal-link-{}", m.server.id),
                    title: format!("Copy link for {}", m.server.name),
                    subtitle: Some(url.clone()),
                    category: "Link",
                    action: PaletteRowAction::CopyLink(url),
                });
            }
            (
                Some(format!("Deep link — {} match(es)", plan.eligible.len())),
                rows,
            )
        }
        ParsedCommand::DnsAdd {
            record_type,
            fqdn,
            value,
            priority,
        } => {
            let summary = match priority {
                Some(pr) => format!("{record_type} {fqdn} → {pr} {value}"),
                None => format!("{record_type} {fqdn} → {value}"),
            };
            rows.push(PaletteRow {
                key: "pal-dns-nav".to_owned(),
                title: summary,
                subtitle: Some("Open DNS & Domains to confirm this record".to_owned()),
                category: "DNS",
                action: PaletteRowAction::Navigate(ActiveSection::Dns),
            });
            (Some("DNS record preview".to_owned()), rows)
        }
    }
}

pub fn execute_row_action(
    s: &mut AppState,
    action: PaletteRowAction,
    on_intent: fn(&mut AppState, AppIntent),
) {
    let query_snapshot = s.shell.palette.query.text.clone();
    match action {
        PaletteRowAction::Fill(fill) => {
            s.shell.palette.query = TextEdit::new(fill);
            s.shell.palette.selected_index = 0;
        }
        PaletteRowAction::Navigate(sec) => {
            s.shell.palette.remember(&query_snapshot);
            s.shell.palette.close();
            on_intent(s, AppIntent::Navigate(sec));
        }
        PaletteRowAction::OpenServer(id, tab) => {
            s.shell.palette.remember(&query_snapshot);
            s.shell.palette.close();
            on_intent(s, AppIntent::OpenServer(id, tab));
        }
        PaletteRowAction::OpenHelp(slug, heading) => {
            s.shell.palette.remember(&query_snapshot);
            s.shell.palette.close();
            on_intent(s, AppIntent::OpenHelpAnchor(slug, heading));
        }
        PaletteRowAction::AskHelp(q) => {
            s.shell.palette.remember(&query_snapshot);
            s.shell.palette.close();
            on_intent(s, AppIntent::AskHelp(q));
        }
        PaletteRowAction::CopyLink(url) => {
            s.shell.palette.remember(&query_snapshot);
            s.shell.palette.notice = Some(format!("Copied {url}"));
            on_intent(
                s,
                AppIntent::CopyText {
                    label: "Deep link".to_owned(),
                    text: url,
                },
            );
        }
        PaletteRowAction::OpenSsh(id) => {
            s.shell.palette.remember(&query_snapshot);
            s.shell.palette.close();
            on_intent(s, AppIntent::OpenSsh(id));
        }
        PaletteRowAction::OpenConsole(id) => {
            s.shell.palette.remember(&query_snapshot);
            s.shell.palette.close();
            on_intent(s, AppIntent::OpenConsole(id));
        }
        PaletteRowAction::ApplyLocalTag(mut_, msg) => {
            s.shell.palette.remember(&query_snapshot);
            s.shell.palette.notice = Some(msg);
            on_intent(s, AppIntent::ApplyLocalTag(mut_));
        }
        PaletteRowAction::ReviewPlan(plan) => {
            s.shell.palette.review_plan = Some(plan);
            s.shell.palette.stage = PaletteStage::Confirm;
        }
        PaletteRowAction::CreateFromTemplate(_tpl, _host) => {
            s.shell.palette.remember(&query_snapshot);
            s.shell.palette.close();
            on_intent(s, AppIntent::Navigate(ActiveSection::Templates));
        }
        PaletteRowAction::Noop => {}
    }
}

/// Approves the currently reviewed palette plan through `ConfirmGate::approve_palette_plan`,
/// minting an unforgeable `ReviewedPalettePlan` token and dispatching the batch off-thread.
pub fn confirm_review_plan(s: &mut AppState) {
    let Some(plan) = s.shell.palette.review_plan.clone() else {
        return;
    };
    let profile_id = s.active_profile_id();
    let approved = ConfirmGate::approve_palette_plan(
        &plan.verb_label,
        &plan.target_names,
        &plan.summary,
        plan.severity,
        None,
        &profile_id,
        &mut s.history,
    );
    let (token, change_id) = match approved {
        Ok(pair) => pair,
        Err(e) => {
            s.shell.palette.outcomes = vec![PaletteOutcome {
                target: plan.verb_label,
                ok: false,
                detail: e.to_string(),
            }];
            s.shell.palette.stage = PaletteStage::Done;
            return;
        }
    };

    s.shell
        .palette
        .remember(&s.shell.palette.query.text.clone());

    if let Some(api_token) = s.active_token.clone() {
        s.shell.runner_dispatch_palette(
            s.api_base_url.clone(),
            api_token,
            plan.target_ids.clone(),
            plan.body,
            plan.verb_label.clone(),
            Some(change_id),
            token,
        );
        s.shell.palette.outcomes = plan
            .target_names
            .iter()
            .map(|name| PaletteOutcome {
                target: name.clone(),
                ok: true,
                detail: "Submitted".to_owned(),
            })
            .collect();
    } else {
        s.shell.palette.outcomes = plan
            .target_names
            .iter()
            .map(|name| PaletteOutcome {
                target: name.clone(),
                ok: true,
                detail: "Recorded in History (demo/offline mode)".to_owned(),
            })
            .collect();
    }
    s.shell.palette.stage = PaletteStage::Done;
}

/// Renders the Command Palette modal overlay.
pub fn view_overlay(
    s: &AppState,
    p: &ThemePalette,
    k: &Kit,
    on_intent: fn(&mut AppState, AppIntent),
) -> El {
    let pal = &s.shell.palette;
    let is_verb = detect_verb(&pal.query.text).is_some();
    let (header_text, rows) = build_rows(s);

    let search_bar = row()
        .w_full()
        .px(14.0)
        .py(11.0)
        .gap(10.0)
        .center_y()
        .fill(p.surface)
        .child(ui_icon(
            if is_verb {
                UiIcon::Terminal
            } else {
                UiIcon::Search
            },
            16.0,
            if is_verb { p.warning } else { p.link },
        ))
        .child(
            TextInput::new(&pal.query)
                .placeholder("Search, or type a command: restart wp-*, ssh jumpbox, backup db …")
                .width(None)
                .on_edit(|st: &mut AppState| {
                    st.shell.palette.selected_index = 0;
                    &mut st.shell.palette.query
                })
                .build(k)
                .key("palette-input")
                .grow(1.0),
        )
        .child(
            el().px(6.0)
                .py(2.0)
                .radius(4.0)
                .fill(p.surface_alt)
                .border(1.0, p.border)
                .child(text("ESC").font(type_::MONO_CAPTION).color(p.text_muted)),
        );

    let mut panel = col()
        .key("palette-panel")
        .role("dialog")
        .label("Command palette")
        .w(600.0)
        .max_w(640.0)
        .max_h(520.0)
        .radius(10.0)
        .clip_rounded(10.0)
        .fill(p.surface)
        .border(1.0, p.border)
        .child(search_bar)
        .child(el().w_full().h(1.0).fill(p.border));

    if let Some(notice) = &pal.notice {
        panel = panel.child(
            el().w_full()
                .px(14.0)
                .py(6.0)
                .fill(p.success_soft)
                .child(text(notice.clone()).font(type_::LABEL).color(p.success)),
        );
    }

    match pal.stage {
        PaletteStage::Confirm => {
            if let Some(plan) = &pal.review_plan {
                let mut target_list = col()
                    .w_full()
                    .max_h(220.0)
                    .scroll(ScrollSpec::default())
                    .gap(4.0);
                for name in &plan.target_names {
                    target_list = target_list.child(
                        text(format!("› {name}"))
                            .font(type_::MONO_CAPTION)
                            .color(p.text),
                    );
                }
                panel = panel.child(
                    col()
                        .key("palette-confirm-stage")
                        .w_full()
                        .padding(16.0)
                        .gap(12.0)
                        .child(
                            text(format!(
                                "Confirm: {} on {} target{}",
                                plan.verb_label,
                                plan.target_names.len(),
                                if plan.target_names.len() == 1 {
                                    ""
                                } else {
                                    "s"
                                }
                            ))
                            .font(type_::TITLE)
                            .color(p.text),
                        )
                        .child(target_list)
                        .child(
                            row()
                                .gap(8.0)
                                .child(primary_btn("palette-run-btn", "Run", p).on_press(
                                    |st: &mut AppState| {
                                        confirm_review_plan(st);
                                    },
                                ))
                                .child(
                                    secondary_btn("palette-back-btn", "Esc · Back", p).on_press(
                                        |st: &mut AppState| {
                                            st.shell.palette.stage = PaletteStage::Input;
                                        },
                                    ),
                                ),
                        ),
                );
            }
        }
        PaletteStage::Done => {
            let ok_count = pal.outcomes.iter().filter(|o| o.ok).count();
            let mut out_list = col()
                .w_full()
                .max_h(220.0)
                .scroll(ScrollSpec::default())
                .gap(4.0);
            for o in &pal.outcomes {
                out_list = out_list.child(
                    text(format!(
                        "{} {} — {}",
                        if o.ok { "✓" } else { "✕" },
                        o.target,
                        o.detail
                    ))
                    .font(type_::MONO_CAPTION)
                    .color(if o.ok { p.success } else { p.danger }),
                );
            }
            panel = panel.child(
                col()
                    .key("palette-done-stage")
                    .w_full()
                    .padding(16.0)
                    .gap(12.0)
                    .child(
                        text(format!("{ok_count} of {} submitted", pal.outcomes.len()))
                            .font(type_::TITLE)
                            .color(p.text),
                    )
                    .child(out_list)
                    .child(primary_btn("palette-done-btn", "Done", p).on_press(
                        |st: &mut AppState| {
                            st.shell.palette.close();
                        },
                    )),
            );
        }
        PaletteStage::Input => {
            if let Some(ht) = header_text {
                panel = panel.child(
                    el().w_full()
                        .px(14.0)
                        .py(6.0)
                        .fill(p.accent_soft)
                        .child(text(ht).font(type_::LABEL).color(p.accent).wrap()),
                );
            }
            let mut list = col()
                .key("palette-results")
                .w_full()
                .min_h(0.0)
                .max_h(340.0)
                .scroll(ScrollSpec::default())
                .padding(8.0)
                .gap(4.0);
            if rows.is_empty() {
                list = list.child(
                    el().w_full().padding(24.0).center().child(
                        text("No matching commands or cloud resources found.")
                            .font(type_::BODY)
                            .color(p.text_muted),
                    ),
                );
            } else {
                for (idx, r) in rows.into_iter().enumerate() {
                    let selected = idx == pal.selected_index;
                    let action = r.action;
                    let mut left = col().grow(1.0).shrink().gap(2.0).child(
                        text(r.title).font(type_::LABEL).color(if selected {
                            p.link
                        } else {
                            p.text
                        }),
                    );
                    if let Some(sub) = r.subtitle {
                        left = left.child(
                            text(sub)
                                .font(crate::theme::font::SMALL)
                                .color(p.text_muted),
                        );
                    }
                    let row_el = row()
                        .key(r.key)
                        .role("option")
                        .w_full()
                        .px(10.0)
                        .py(8.0)
                        .gap(10.0)
                        .center_y()
                        .radius(radius::SM)
                        .fill(if selected { p.accent_soft } else { p.surface })
                        .border(
                            1.0,
                            if selected {
                                p.info_border
                            } else {
                                rune::Color::TRANSPARENT
                            },
                        )
                        .hover_fill(if selected { p.accent_soft } else { p.hover })
                        .focusable(true)
                        .press_on_return()
                        .cursor(Cursor::Pointer)
                        .on_press(move |st: &mut AppState| {
                            let (_, current_rows) = build_rows(st);
                            if let Some(hit) = current_rows.into_iter().nth(idx) {
                                execute_row_action(st, hit.action, on_intent);
                            }
                        })
                        .child(left)
                        .child(badge(
                            r.category,
                            if selected { p.link } else { p.text_muted },
                            if selected { p.surface } else { p.surface_alt },
                        ));
                    let _ = action;
                    list = list.child(row_el);
                }
            }
            panel = panel.child(list);
        }
    }

    let footer = row()
        .w_full()
        .px(14.0)
        .py(8.0)
        .gap(14.0)
        .fill(p.surface_alt)
        .child(
            text("↑↓ Navigate · Enter Select · Esc Close")
                .font(type_::MONO_CAPTION)
                .color(p.text_muted),
        )
        .child(spacer())
        .child(
            text(if is_verb {
                "BLDesk Command Engine"
            } else {
                "Type ? for commands"
            })
            .font(crate::theme::font::SMALL)
            .color(p.link),
        );
    panel = panel
        .child(el().w_full().h(1.0).fill(p.border_subtle))
        .child(footer);

    // Backdrop + centered top-aligned palette
    col()
        .key("palette-backdrop")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .pt(68.0)
        .fill(rune::Color::BLACK.alpha(0.55))
        .items_center()
        .on_press(|st: &mut AppState| {
            st.shell.palette.close();
        })
        .child(panel)
}
