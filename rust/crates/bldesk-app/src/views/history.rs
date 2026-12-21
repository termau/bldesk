//! Local per-profile History view (port of BLDesk's `HistoryView.tsx`).
//!
//! Shows every mutation confirmed in BLDesk on the active profile (`Submitted`, `Completed`,
//! `Errored`, `Failed`, `LostTrack`), filterable by status and search text. Broadcast SSH
//! commands record command text only — never remote output.

use std::collections::BTreeSet;

use bldesk_core::confirm::{ChangeOutcome, ChangeSource, ConfirmRequest, HistoryEntry, Severity};
use bldesk_core::history::ChangeSeverity;
use rune::tok::{radius, type_};
use rune::{Cursor, El, ScrollSpec, TextEdit, col, el, row, spacer, text};
use rune_kit::{Kit, SegmentedControl, TextInput};

use crate::state::{AppIntent, AppState, PendingMutation};
use crate::theme::{ThemePalette, badge, card, empty_state, help_link_btn, secondary_btn};

/// Outcome filter chip selection.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OutcomeFilter {
    #[default]
    All,
    Submitted,
    Completed,
    Errored,
    Failed,
    LostTrack,
}

impl OutcomeFilter {
    const ALL: &'static [OutcomeFilter] = &[
        Self::All,
        Self::Submitted,
        Self::Completed,
        Self::Errored,
        Self::Failed,
        Self::LostTrack,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Submitted => "Submitted",
            Self::Completed => "Completed",
            Self::Errored => "Errored",
            Self::Failed => "Failed",
            Self::LostTrack => "Lost track",
        }
    }

    fn matches(self, outcome: ChangeOutcome) -> bool {
        match self {
            Self::All => true,
            Self::Submitted => outcome == ChangeOutcome::Submitted,
            Self::Completed => outcome == ChangeOutcome::Completed,
            Self::Errored => outcome == ChangeOutcome::Errored,
            Self::Failed => outcome == ChangeOutcome::Failed,
            Self::LostTrack => outcome == ChangeOutcome::LostTrack,
        }
    }
}

/// UI state owned by the History view.
#[derive(Default)]
pub struct HistoryUiState {
    pub filter: TextEdit,
    pub outcome_filter: OutcomeFilter,
    pub expanded: BTreeSet<String>,
}

fn outcome_badge<'a>(
    outcome: ChangeOutcome,
    p: &ThemePalette,
) -> (&'a str, rune::Color, rune::Color) {
    match outcome {
        ChangeOutcome::Submitted => ("Submitted", p.accent, p.accent_soft),
        ChangeOutcome::Completed => ("Completed", p.success, p.success_soft),
        ChangeOutcome::Errored => ("Errored", p.danger, p.danger_soft),
        ChangeOutcome::Failed => ("Failed", p.danger, p.danger_soft),
        ChangeOutcome::LostTrack => ("Lost track", p.warning, p.warning_soft),
    }
}

fn format_when(iso: &str) -> String {
    // Compact `YYYY-MM-DD HH:MM` from RFC 3339 without external chrono dependency.
    if iso.len() >= 16 {
        format!("{} {}", &iso[..10], &iso[11..16])
    } else {
        iso.to_owned()
    }
}

fn entry_matches(e: &HistoryEntry, query: &str, outcome: OutcomeFilter) -> bool {
    if !outcome.matches(e.outcome) {
        return false;
    }
    let q = query.trim().to_ascii_lowercase();
    if q.is_empty() {
        return true;
    }
    let target_id = e
        .target
        .id
        .as_ref()
        .map(|id| match id {
            bldesk_core::history::TargetId::Number(n) => n.to_string(),
            bldesk_core::history::TargetId::Text(t) => t.clone(),
        })
        .unwrap_or_default();
    let outcome_str = match e.outcome {
        ChangeOutcome::Submitted => "submitted",
        ChangeOutcome::Completed => "completed",
        ChangeOutcome::Errored => "errored",
        ChangeOutcome::Failed => "failed",
        ChangeOutcome::LostTrack => "lost track",
    };
    [
        e.label.as_str(),
        e.target.name.as_str(),
        target_id.as_str(),
        e.summary.as_deref().unwrap_or(""),
        e.detail.as_deref().unwrap_or(""),
        outcome_str,
    ]
    .iter()
    .any(|field| field.to_ascii_lowercase().contains(&q))
}

pub fn view(
    s: &AppState,
    p: &ThemePalette,
    k: &Kit,
    on_intent: fn(&mut AppState, AppIntent),
) -> El {
    let profile_id = s.active_profile_id();
    let profile_name = s
        .active_profile
        .as_ref()
        .map(|pr| pr.name.clone())
        .unwrap_or_else(|| "this account".to_owned());
    let all_entries = s.history.list(&profile_id, 1000);
    let total_count = all_entries.len();
    let filtered: Vec<&HistoryEntry> = all_entries
        .iter()
        .filter(|e| {
            entry_matches(
                e,
                &s.shell.history.filter.text,
                s.shell.history.outcome_filter,
            )
        })
        .collect();

    let count_word = if total_count == 1 {
        "change"
    } else {
        "changes"
    };

    // Header
    let header = row()
        .w_full()
        .gap(12.0)
        .center_y()
        .flex_wrap()
        .child(
            col()
                .grow(1.0)
                .shrink()
                .gap(2.0)
                .child(
                    row()
                        .gap(8.0)
                        .center_y()
                        .child(
                            text("History")
                                .role("heading")
                                .level(2)
                                .font(type_::TITLE)
                                .color(p.text),
                        )
                        .child(badge(
                            format!("{total_count} {count_word}"),
                            p.text_muted,
                            p.surface_alt,
                        )),
                )
                .child(
                    text(format!(
                        "Every change confirmed in BLDesk on {profile_name}, with what was confirmed and how it ended. Stored locally on this machine."
                    ))
                    .font(type_::LABEL)
                    .color(p.text_muted)
                    .wrap(),
                ),
        )
        .child(
            row()
                .gap(8.0)
                .center_y()
                .shrink()
                .child({
                    let pid = profile_id.clone();
                    let pname = profile_name.clone();
                    let btn = secondary_btn("history-clear-btn", "Clear", p);
                    if total_count > 0 {
                        btn.on_press(move |st: &mut AppState| {
                            let mut req = ConfirmRequest::new("Clear history", pname.clone())
                                .summary(format!(
                                    "Delete the local record of {total_count} {count_word} on this account. This only affects BLDesk's own log — nothing on BinaryLane changes."
                                ))
                                .severity(Severity::Destructive)
                                .log(false);
                            req.confirm_label = Some("Clear history".to_owned());
                            st.shell.pending_clear_history_profile_id = Some(pid.clone());
                            on_intent(
                                st,
                                AppIntent::OpenConfirm(req, PendingMutation::LocalOnly { tag_action: None }),
                            );
                        })
                    } else {
                        btn.opacity(0.45)
                    }
                })
                .child(help_link_btn("history-help-btn", "history", p).on_press(
                    move |st: &mut AppState| {
                        on_intent(st, AppIntent::OpenHelp("history".to_owned()));
                    },
                )),
        );

    // Filter bar
    let active_idx = OutcomeFilter::ALL
        .iter()
        .position(|&o| o == s.shell.history.outcome_filter)
        .unwrap_or(0);
    let filter_labels: Vec<&'static str> = OutcomeFilter::ALL.iter().map(|o| o.label()).collect();

    let filters = col()
        .w_full()
        .gap(8.0)
        .child(
            TextInput::new(&s.shell.history.filter)
                .placeholder("Filter by server, action, outcome…")
                .width(None)
                .on_edit(|st: &mut AppState| &mut st.shell.history.filter)
                .build(k)
                .key("history-search-input"),
        )
        .child(
            SegmentedControl::new(&filter_labels, Some(active_idx))
                .fit()
                .on_pick(|st: &mut AppState, idx: usize, _| {
                    if let Some(&f) = OutcomeFilter::ALL.get(idx) {
                        st.shell.history.outcome_filter = f;
                    }
                })
                .build(k)
                .key("history-outcome-filter"),
        );

    // Entries list
    let mut list = col()
        .key("history-scroll")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec::default())
        .gap(8.0);

    if filtered.is_empty() {
        let msg = if total_count == 0 {
            "No changes recorded yet. Anything you confirm from here on will appear here."
        } else {
            "Nothing matches that filter."
        };
        list = list.child(empty_state("No history entries", msg, p));
    } else {
        for entry in filtered {
            let id_str = entry.id.as_str().to_owned();
            let is_open = s.shell.history.expanded.contains(&id_str);
            let expandable = entry.diff.as_ref().is_some_and(|d| !d.is_empty())
                || entry.changes.as_ref().is_some_and(|c| !c.is_empty())
                || entry.detail.is_some()
                || entry.summary.is_some();

            let (o_label, o_fg, o_bg) = outcome_badge(entry.outcome, p);
            let target_display = match &entry.target.id {
                Some(bldesk_core::history::TargetId::Number(n)) => {
                    format!("{} #{n}", entry.target.name)
                }
                Some(bldesk_core::history::TargetId::Text(t)) => {
                    format!("{} #{t}", entry.target.name)
                }
                None => entry.target.name.clone(),
            };

            let mut head_row = row()
                .w_full()
                .gap(10.0)
                .center_y()
                .child(
                    text(if expandable {
                        if is_open { "▾" } else { "▸" }
                    } else {
                        " "
                    })
                    .font(type_::LABEL)
                    .color(p.text_muted),
                )
                .child(
                    text(format_when(&entry.at))
                        .font(type_::MONO_CAPTION)
                        .color(p.text_muted),
                )
                .child(text(entry.label.clone()).font(type_::LABEL).color(p.text))
                .child(
                    text(target_display)
                        .font(type_::MONO_CAPTION)
                        .color(p.text_muted)
                        .shrink(),
                )
                .child(spacer());

            if entry.severity != ChangeSeverity::Normal {
                let (sev_fg, sev_bg) = p.severity_colors(entry.severity);
                let sev_txt = match entry.severity {
                    ChangeSeverity::Irreversible => "IRREVERSIBLE",
                    ChangeSeverity::Destructive => "DESTRUCTIVE",
                    ChangeSeverity::Normal => "",
                };
                head_row = head_row.child(badge(sev_txt, sev_fg, sev_bg));
            }
            if entry.source == ChangeSource::Palette {
                head_row = head_row.child(badge("Palette", p.info, p.info_soft));
            }
            head_row = head_row.child(badge(o_label, o_fg, o_bg));

            let mut row_card = card(p)
                .key(format!("history-entry-{id_str}"))
                .padding(10.0)
                .gap(6.0);
            if expandable {
                let toggle_id = id_str.clone();
                row_card = row_card.child(
                    el().key(format!("history-toggle-{id_str}"))
                        .role("button")
                        .label(format!("{} {}", entry.label, entry.target.name))
                        .focusable(true)
                        .press_on_return()
                        .cursor(Cursor::Pointer)
                        .w_full()
                        .on_press(move |st: &mut AppState| {
                            if !st.shell.history.expanded.remove(&toggle_id) {
                                st.shell.history.expanded.insert(toggle_id.clone());
                            }
                        })
                        .child(head_row),
                );
            } else {
                row_card = row_card.child(head_row);
            }

            if is_open {
                let mut detail_col = col()
                    .w_full()
                    .gap(6.0)
                    .pt(6.0)
                    .pl(18.0)
                    .child(el().w_full().h(1.0).fill(p.border_subtle));

                if let Some(summary) = &entry.summary {
                    detail_col = detail_col.child(
                        text(summary.clone())
                            .font(type_::BODY)
                            .color(p.text_muted)
                            .wrap(),
                    );
                }

                if let Some(changes) = &entry.changes
                    && !changes.is_empty()
                {
                    let mut tbl = col()
                        .w_full()
                        .gap(4.0)
                        .padding(8.0)
                        .radius(radius::SM)
                        .fill(p.surface_alt)
                        .border(1.0, p.border_subtle);
                    for ch in changes {
                        let mut line = row().w_full().gap(8.0).child(
                            text(ch.label.clone())
                                .font(type_::LABEL)
                                .color(p.text_muted),
                        );
                        if let Some(from) = &ch.from {
                            line = line.child(
                                text(from.clone()).font(type_::MONO_CAPTION).color(p.danger),
                            );
                        }
                        if ch.from.is_some() && ch.to.is_some() {
                            line = line.child(text("→").font(type_::LABEL).color(p.text_dim));
                        }
                        if let Some(to) = &ch.to {
                            line = line
                                .child(text(to.clone()).font(type_::MONO_CAPTION).color(p.success));
                        }
                        tbl = tbl.child(line);
                    }
                    detail_col = detail_col.child(tbl);
                }

                if let Some(diff) = &entry.diff
                    && !diff.is_empty()
                {
                    let mut pre = col()
                        .w_full()
                        .padding(8.0)
                        .gap(2.0)
                        .radius(radius::SM)
                        .fill(p.bg)
                        .border(1.0, p.border);
                    for d in diff {
                        let (prefix, fg, bg) = match d.kind {
                            bldesk_core::history::DiffLineKind::Add => {
                                ("+ ", p.success, p.success_soft)
                            }
                            bldesk_core::history::DiffLineKind::Remove => {
                                ("− ", p.danger, p.danger_soft)
                            }
                            bldesk_core::history::DiffLineKind::Context => {
                                ("  ", p.text_muted, rune::Color::TRANSPARENT)
                            }
                        };
                        pre = pre.child(
                            el().w_full().px(4.0).fill(bg).child(
                                text(format!("{prefix}{}", d.text))
                                    .font(type_::MONO_CAPTION)
                                    .color(fg)
                                    .wrap(),
                            ),
                        );
                    }
                    detail_col = detail_col.child(pre);
                }

                if entry.action_id.is_some() || entry.detail.is_some() {
                    let mut foot = Vec::new();
                    if let Some(aid) = entry.action_id {
                        foot.push(format!("action #{aid}"));
                    }
                    if let Some(det) = &entry.detail {
                        foot.push(det.clone());
                    }
                    if let Some(settled) = &entry.settled_at {
                        foot.push(format!("({})", format_when(settled)));
                    }
                    detail_col = detail_col.child(
                        text(foot.join(" · "))
                            .font(type_::LABEL)
                            .color(p.text_dim)
                            .wrap(),
                    );
                }

                row_card = row_card.child(detail_col);
            }

            list = list.child(row_card);
        }
    }

    col()
        .key("history-view")
        .w_full()
        .h_full()
        .min_h(0.0)
        .padding(20.0)
        .gap(14.0)
        .child(header)
        .child(filters)
        .child(list)
}
