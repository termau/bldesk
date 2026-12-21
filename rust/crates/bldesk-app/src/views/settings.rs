//! Settings view for this device (port of BLDesk's `SettingsView.tsx`).
//!
//! Covers Appearance (theme & bounded 80–150% zoom), Tray & Notifications (close-to-tray +
//! master & per-category mute switches), SSH defaults (address mode + key associations),
//! local Tags JSON export/import, and Account Profile management.

use std::collections::HashSet;

use bldesk_core::confirm::{ConfirmRequest, DiffLine, DiffLineKind, Severity};
use bldesk_core::ssh::ConnectMode;
use bldesk_core::tags::{
    TAGS_FILE_MAX_BYTES, build_tags_file, live_tag_counts, plan_tags_import, read_tags_file,
};
use rune::tok::{radius, type_};
use rune::{El, ScrollSpec, TextEdit, col, row, spacer, text};
use rune_kit::{Kit, SegmentedControl, Switch, TextInput};

use crate::state::{AppIntent, AppState, LocalTagMutation, PendingMutation};
use crate::theme::{ThemePalette, badge, card, help_link_btn, primary_btn, secondary_btn};
use crate::zoom::{ZoomAction, step_zoom};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotifyCategory {
    ServerState,
    Actions,
    Balance,
    General,
    Updates,
}

impl NotifyCategory {
    pub const ALL: &'static [NotifyCategory] = &[
        Self::ServerState,
        Self::Actions,
        Self::Balance,
        Self::General,
        Self::Updates,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::ServerState => "Server state changes",
            Self::Actions => "Action results",
            Self::Balance => "Billing",
            Self::General => "Changes you make",
            Self::Updates => "BLDesk updates",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::ServerState => "A server appears, changes state or is no longer listed.",
            Self::Actions => {
                "A server action is requested, finishes, fails, or pauses to ask you a question."
            }
            Self::Balance => "Prepaid credit runs low, or an invoice payment fails.",
            Self::General => {
                "Confirmations after you change something in BLDesk, such as starting a backup, editing firewall rules or adding an SSH key, and the one-time note that BLDesk is still running in the tray."
            }
            Self::Updates => "A new version has finished downloading and is ready to install.",
        }
    }

    pub fn get(self, s: &bldesk_core::failures::TraySettings) -> bool {
        match self {
            Self::ServerState => s.notify_server_state,
            Self::Actions => s.notify_actions,
            Self::Balance => s.notify_balance,
            Self::General => s.notify_general,
            Self::Updates => s.notify_updates,
        }
    }

    pub fn set(self, s: &mut bldesk_core::failures::TraySettings, v: bool) {
        match self {
            Self::ServerState => s.notify_server_state = v,
            Self::Actions => s.notify_actions = v,
            Self::Balance => s.notify_balance = v,
            Self::General => s.notify_general = v,
            Self::Updates => s.notify_updates = v,
        }
    }
}

/// UI state owned by the Settings view.
pub struct SettingsUiState {
    pub ssh_address_mode: ConnectMode,
    pub ssh_key_path: TextEdit,
    pub ssh_default_user: TextEdit,
    pub import_tags_open: bool,
    pub import_tags_json: TextEdit,
    pub tag_status: String,
    pub exported_tags_preview: Option<String>,
}

impl Default for SettingsUiState {
    fn default() -> Self {
        Self {
            ssh_address_mode: ConnectMode::Public,
            ssh_key_path: TextEdit::new(""),
            ssh_default_user: TextEdit::new("root"),
            import_tags_open: false,
            import_tags_json: TextEdit::new(""),
            tag_status: String::new(),
            exported_tags_preview: None,
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn setting_row(
    key: impl Into<String>,
    label: &str,
    description: &str,
    checked: bool,
    disabled: bool,
    p: &ThemePalette,
    k: &Kit,
    on_toggle: impl Fn(&mut AppState) + 'static,
) -> El {
    let mut text_col = col()
        .grow(1.0)
        .shrink()
        .gap(2.0)
        .child(text(label.to_owned()).font(type_::LABEL).color(p.text));
    if !description.is_empty() {
        text_col = text_col.child(
            text(description.to_owned())
                .font(type_::LABEL)
                .color(p.text_muted)
                .wrap(),
        );
    }
    row()
        .w_full()
        .gap(12.0)
        .center_y()
        .opacity(if disabled { 0.55 } else { 1.0 })
        .child(text_col)
        .child(
            Switch::new(checked)
                .disabled(disabled)
                .on_toggle(on_toggle)
                .build(k)
                .key(key.into())
                .label(label.to_owned()),
        )
}

fn tags_file_name() -> String {
    "bldesk-tags.json".to_owned()
}

pub fn view(
    s: &AppState,
    p: &ThemePalette,
    k: &Kit,
    on_intent: fn(&mut AppState, AppIntent),
) -> El {
    let profile_name = s
        .active_profile
        .as_ref()
        .map(|pr| pr.name.clone())
        .unwrap_or_else(|| "default".to_owned());
    let live_ids: HashSet<i64> = s.fleet.servers.iter().map(|srv| srv.id).collect();
    let in_use = live_tag_counts(&s.tags, &live_ids);
    let tagged_servers = s
        .fleet
        .servers
        .iter()
        .filter(|srv| s.tags.get(&srv.id).is_some_and(|t| !t.is_empty()))
        .count();

    let tag_summary = if s.fleet.servers.is_empty() {
        "This account has no servers listed yet, so there are no tags to export and none to import onto.".to_owned()
    } else if in_use.is_empty() {
        "No server has a tag yet. Import adds the tags in a file.".to_owned()
    } else {
        let tw = if in_use.len() == 1 { "tag" } else { "tags" };
        let sw = if tagged_servers == 1 {
            "server"
        } else {
            "servers"
        };
        format!(
            "{} {tw} on {tagged_servers} {sw} in {profile_name}.",
            in_use.len()
        )
    };

    let notify_on = s.tray_settings.notifications_enabled;
    let enabled_kinds = NotifyCategory::ALL
        .iter()
        .filter(|c| c.get(&s.tray_settings))
        .count();
    let notify_summary = if !notify_on {
        "Muted: Show notifications is off.".to_owned()
    } else if enabled_kinds == NotifyCategory::ALL.len() {
        format!("All {} kinds are on.", NotifyCategory::ALL.len())
    } else {
        format!(
            "{enabled_kinds} of {} kinds are on.",
            NotifyCategory::ALL.len()
        )
    };

    let header = row()
        .w_full()
        .gap(12.0)
        .center_y()
        .child(
            col()
                .grow(1.0)
                .shrink()
                .gap(2.0)
                .child(
                    text("Settings")
                        .role("heading")
                        .level(2)
                        .font(type_::TITLE)
                        .color(p.text),
                )
                .child(
                    text("Preferences for this device. They are not saved to your BinaryLane account.")
                        .font(type_::LABEL)
                        .color(p.text_muted),
                ),
        )
        .child(
            help_link_btn("settings-help-btn", "settings", p).on_press(
                move |st: &mut AppState| {
                    on_intent(st, AppIntent::OpenHelp("settings".to_owned()));
                },
            ),
        );

    // 1. Appearance + Zoom Card
    let zoom_pct = (s.zoom * 100.0).round() as u32;
    let theme_idx = if s.dark { 1 } else { 0 };
    let appearance_card = card(p)
        .key("settings-appearance-card")
        .child(
            text("Appearance")
                .font(type_::LABEL)
                .color(p.text_muted),
        )
        .child(
            row()
                .w_full()
                .gap(12.0)
                .center_y()
                .child(
                    col()
                        .grow(1.0)
                        .shrink()
                        .gap(2.0)
                        .child(text("Theme").font(type_::LABEL).color(p.text))
                        .child(
                            text("Switch between Light and Dark themes for this desktop window.")
                                .font(type_::LABEL)
                                .color(p.text_muted),
                        ),
                )
                .child(
                    SegmentedControl::new(&["Light", "Dark"], Some(theme_idx))
                        .fit()
                        .on_pick(|st: &mut AppState, idx: usize, _| {
                            st.dark = idx == 1;
                        })
                        .build(k)
                        .key("settings-theme-choice"),
                ),
        )
        .child(rune::el().w_full().h(1.0).fill(p.border_subtle))
        .child(
            row()
                .w_full()
                .gap(12.0)
                .center_y()
                .pt(4.0)
                .child(
                    col()
                        .grow(1.0)
                        .shrink()
                        .gap(2.0)
                        .child(text("Zoom (80% – 150%)").font(type_::LABEL).color(p.text))
                        .child(
                            text("Shortcuts: Ctrl+, Ctrl-, Ctrl+0. Both desktop navigation columns stay scrollable at every zoom level.")
                                .font(type_::LABEL)
                                .color(p.text_muted)
                                .wrap(),
                        ),
                )
                .child(
                    row()
                        .gap(6.0)
                        .center_y()
                        .shrink()
                        .child(
                            secondary_btn("settings-zoom-out", "−", p).on_press(
                                move |st: &mut AppState| {
                                    let next = step_zoom(st.zoom, ZoomAction::Out);
                                    on_intent(st, AppIntent::SetZoom(next));
                                },
                            ),
                        )
                        .child(badge(format!("{zoom_pct}%"), p.text, p.surface_alt))
                        .child(
                            secondary_btn("settings-zoom-in", "+", p).on_press(
                                move |st: &mut AppState| {
                                    let next = step_zoom(st.zoom, ZoomAction::In);
                                    on_intent(st, AppIntent::SetZoom(next));
                                },
                            ),
                        )
                        .child(
                            secondary_btn("settings-zoom-reset", "Reset", p).on_press(
                                move |st: &mut AppState| {
                                    let next = step_zoom(st.zoom, ZoomAction::Reset);
                                    on_intent(st, AppIntent::SetZoom(next));
                                },
                            ),
                        ),
                ),
        );

    // 2. Notifications & Tray Card
    let mut notify_card = card(p)
        .key("settings-notifications-card")
        .child(
            row()
                .w_full()
                .center_y()
                .child(
                    text("Notifications & Tray")
                        .font(type_::LABEL)
                        .color(p.text_muted),
                )
                .child(spacer())
                .child(badge(notify_summary, p.text_muted, p.surface_alt)),
        )
        .child(setting_row(
            "settings-close-to-tray",
            "Keep running in tray when window is closed",
            "Closing the window hides BLDesk to the system tray instead of quitting.",
            s.close_to_tray,
            false,
            p,
            k,
            |st: &mut AppState| {
                st.close_to_tray = !st.close_to_tray;
                st.tray_settings.close_to_tray = st.close_to_tray;
            },
        ))
        .child(setting_row(
            "settings-notify-master",
            "Show notifications",
            "Turn this off to mute every notification. Your choices for each kind are kept for when you turn it back on.",
            notify_on,
            false,
            p,
            k,
            |st: &mut AppState| {
                st.tray_settings.notifications_enabled = !st.tray_settings.notifications_enabled;
            },
        ));

    let mut kinds_col = col()
        .w_full()
        .gap(8.0)
        .pt(8.0)
        .child(rune::el().w_full().h(1.0).fill(p.border_subtle))
        .child(
            text("Notify me about")
                .font(type_::LABEL)
                .color(p.text_muted),
        );

    for &cat in NotifyCategory::ALL {
        let key = format!(
            "settings-notify-{}",
            cat.label().to_ascii_lowercase().replace(' ', "-")
        );
        kinds_col = kinds_col.child(setting_row(
            key,
            cat.label(),
            cat.description(),
            cat.get(&s.tray_settings),
            !notify_on,
            p,
            k,
            move |st: &mut AppState| {
                let next = !cat.get(&st.tray_settings);
                cat.set(&mut st.tray_settings, next);
            },
        ));
    }

    notify_card = notify_card.child(kinds_col).child(
        text("Muting only stops notifications sent through your operating system. Action progress, failures and History inside BLDesk are not affected, and your operating system can still hide notifications on its own.")
            .font(type_::LABEL)
            .color(p.text_dim)
            .wrap(),
    );

    // 3. SSH Defaults Card
    let mode_idx = match s.shell.settings.ssh_address_mode {
        ConnectMode::Public => 0,
        ConnectMode::Name => 1,
        ConnectMode::Custom => 2,
    };
    let ssh_card = card(p)
        .key("settings-ssh-card")
        .child(text("SSH Defaults").font(type_::LABEL).color(p.text_muted))
        .child(
            row()
                .w_full()
                .gap(12.0)
                .center_y()
                .child(
                    col()
                        .grow(1.0)
                        .shrink()
                        .gap(2.0)
                        .child(text("Preferred connect address").font(type_::LABEL).color(p.text))
                        .child(
                            text("Used when launching embedded or native SSH from servers and the tray.")
                                .font(type_::LABEL)
                                .color(p.text_muted),
                        ),
                )
                .child(
                    SegmentedControl::new(&["Public IP", "Hostname", "Custom"], Some(mode_idx))
                        .fit()
                        .on_pick(|st: &mut AppState, idx: usize, _| {
                            st.shell.settings.ssh_address_mode = match idx {
                                1 => ConnectMode::Name,
                                2 => ConnectMode::Custom,
                                _ => ConnectMode::Public,
                            };
                        })
                        .build(k)
                        .key("settings-ssh-mode"),
                ),
        )
        .child(
            row()
                .w_full()
                .gap(12.0)
                .child(
                    col()
                        .grow(1.0)
                        .shrink()
                        .gap(4.0)
                        .child(
                            text("Default SSH user")
                                .font(type_::LABEL)
                                .color(p.text_muted),
                        )
                        .child(
                            TextInput::new(&s.shell.settings.ssh_default_user)
                                .placeholder("root")
                                .width(None)
                                .on_edit(|st: &mut AppState| &mut st.shell.settings.ssh_default_user)
                                .build(k)
                                .key("settings-ssh-user"),
                        ),
                )
                .child(
                    col()
                        .grow(1.0)
                        .shrink()
                        .gap(4.0)
                        .child(
                            text("Default SSH private key path (optional)")
                                .font(type_::LABEL)
                                .color(p.text_muted),
                        )
                        .child(
                            TextInput::new(&s.shell.settings.ssh_key_path)
                                .placeholder("~/.ssh/id_ed25519")
                                .width(None)
                                .on_edit(|st: &mut AppState| &mut st.shell.settings.ssh_key_path)
                                .build(k)
                                .key("settings-ssh-key-path"),
                        ),
                ),
        );

    // 4. Tags Export / Import Card
    let mut tags_card = card(p)
        .key("settings-tags-card")
        .child(text("Tags").font(type_::LABEL).color(p.text_muted))
        .child(
            col()
                .gap(2.0)
                .child(
                    text("Export and import tags")
                        .font(type_::LABEL)
                        .color(p.text),
                )
                .child(
                    text(tag_summary)
                        .font(type_::LABEL)
                        .color(p.text_muted)
                        .wrap(),
                ),
        )
        .child(
            row()
                .gap(8.0)
                .flex_wrap()
                .child(
                    secondary_btn("settings-export-tags", "Export tags", p).on_press(
                        move |st: &mut AppState| {
                            let servers: Vec<(i64, &str)> = st
                                .fleet
                                .servers
                                .iter()
                                .map(|srv| (srv.id, srv.name.as_str()))
                                .collect();
                            let file = build_tags_file(&st.tags, &st.tag_colors, &servers, None);
                            match serde_json::to_string_pretty(&file) {
                                Ok(json) => {
                                    let out = format!("{json}\n");
                                    st.shell.settings.exported_tags_preview = Some(out.clone());
                                    st.shell.settings.tag_status =
                                        "Prepared tags JSON export.".to_owned();
                                    on_intent(
                                        st,
                                        AppIntent::ExportFile {
                                            suggested_name: tags_file_name(),
                                            contents: out.into_bytes(),
                                        },
                                    );
                                }
                                Err(e) => {
                                    on_intent(
                                        st,
                                        AppIntent::NotifyFailure {
                                            title: "Could not export tags".to_owned(),
                                            detail: e.to_string(),
                                        },
                                    );
                                }
                            }
                        },
                    ),
                )
                .child(
                    secondary_btn("settings-import-tags-toggle", "Import tags", p).on_press(
                        |st: &mut AppState| {
                            st.shell.settings.import_tags_open =
                                !st.shell.settings.import_tags_open;
                        },
                    ),
                ),
        );

    if s.shell.settings.import_tags_open {
        tags_card = tags_card.child(
            col()
                .w_full()
                .gap(8.0)
                .padding(10.0)
                .radius(radius::SM)
                .fill(p.surface_alt)
                .border(1.0, p.border_subtle)
                .child(
                    text("Paste exported bldesk-tags JSON:")
                        .font(type_::LABEL)
                        .color(p.text_muted),
                )
                .child(
                    TextInput::new(&s.shell.settings.import_tags_json)
                        .placeholder("{\"kind\":\"bldesk/tags@1\",...}")
                        .width(None)
                        .on_edit(|st: &mut AppState| &mut st.shell.settings.import_tags_json)
                        .build(k)
                        .key("settings-import-tags-input"),
                )
                .child(
                    row()
                        .gap(8.0)
                        .child(
                            primary_btn("settings-import-tags-apply", "Review & Import", p)
                                .on_press(move |st: &mut AppState| {
                                    queue_tags_import(st, on_intent);
                                }),
                        )
                        .child(
                            secondary_btn("settings-import-tags-cancel", "Cancel", p).on_press(
                                |st: &mut AppState| {
                                    st.shell.settings.import_tags_open = false;
                                },
                            ),
                        ),
                ),
        );
    }

    if !s.shell.settings.tag_status.is_empty() {
        tags_card = tags_card.child(
            text(s.shell.settings.tag_status.clone())
                .role("status")
                .font(type_::LABEL)
                .color(p.text)
                .wrap(),
        );
    }

    tags_card = tags_card.child(
        text("Tags are kept on this device for the active account profile; BinaryLane does not store them. The file lists each tagged server by id and name, with its tags and their colours. Import adds the file's tags to the servers that have the same id, never removes a tag, and never changes the colour a tag already has. A server in the file that this account does not have is skipped.")
            .font(type_::LABEL)
            .color(p.text_dim)
            .wrap(),
    );

    // 5. Profiles Management Card
    let profiles_card = card(p)
        .key("settings-profiles-card")
        .child(
            text("Account Profiles")
                .font(type_::LABEL)
                .color(p.text_muted),
        )
        .child(
            row()
                .w_full()
                .gap(12.0)
                .center_y()
                .child(
                    col()
                        .grow(1.0)
                        .shrink()
                        .gap(2.0)
                        .child(
                            text(format!("Active profile: {profile_name}"))
                                .font(type_::LABEL)
                                .color(p.text),
                        )
                        .child(
                            text(format!(
                                "{} configured profile{}",
                                s.profiles.len(),
                                if s.profiles.len() == 1 { "" } else { "s" }
                            ))
                            .font(type_::LABEL)
                            .color(p.text_muted),
                        ),
                )
                .child(
                    primary_btn("settings-manage-profiles", "Manage API Token Vault", p).on_press(
                        |st: &mut AppState| {
                            st.shell.auth.open(!st.profiles.is_empty());
                        },
                    ),
                ),
        );

    let scroll = col()
        .key("settings-scroll")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec::default())
        .gap(14.0)
        .child(appearance_card)
        .child(notify_card)
        .child(ssh_card)
        .child(tags_card)
        .child(profiles_card);

    col()
        .key("settings-view")
        .w_full()
        .h_full()
        .min_h(0.0)
        .padding(20.0)
        .gap(14.0)
        .child(header)
        .child(scroll)
}

fn queue_tags_import(s: &mut AppState, on_intent: fn(&mut AppState, AppIntent)) {
    let raw = s.shell.settings.import_tags_json.text.clone();
    if raw.len() > TAGS_FILE_MAX_BYTES {
        on_intent(
            s,
            AppIntent::NotifyFailure {
                title: "Could not import tags".to_owned(),
                detail: format!(
                    "Tags file is too big (the limit is {} MB).",
                    TAGS_FILE_MAX_BYTES / 1024 / 1024
                ),
            },
        );
        return;
    }
    let parsed: serde_json::Value = match serde_json::from_str(&raw) {
        Ok(v) => v,
        Err(_) => {
            on_intent(
                s,
                AppIntent::NotifyFailure {
                    title: "Could not import tags".to_owned(),
                    detail: "Input is not valid JSON.".to_owned(),
                },
            );
            return;
        }
    };
    let read = match read_tags_file(&parsed) {
        Ok(r) => r,
        Err(e) => {
            on_intent(
                s,
                AppIntent::NotifyFailure {
                    title: "Could not import tags".to_owned(),
                    detail: e,
                },
            );
            return;
        }
    };
    if read.servers.is_empty() {
        s.shell.settings.tag_status =
            "That JSON has no tagged servers, so there is nothing to import.".to_owned();
        return;
    }
    let live_ids: HashSet<i64> = s.fleet.servers.iter().map(|srv| srv.id).collect();
    let plan = plan_tags_import(&s.tags, &s.tag_colors, &read, &live_ids);
    if plan.missing == read.servers.len() {
        on_intent(
            s,
            AppIntent::NotifyFailure {
                title: "Could not import tags".to_owned(),
                detail: "None of the servers in that file is on this account. Tags are matched by server id.".to_owned(),
            },
        );
        return;
    }
    if plan.changed.is_empty() && plan.colors_set == 0 {
        s.shell.settings.tag_status =
            "Nothing to import: the servers in the file already have these tags.".to_owned();
        return;
    }

    let added: usize = plan
        .changed
        .iter()
        .map(|c| c.after.len().saturating_sub(c.before.len()))
        .sum();
    let diff: Vec<DiffLine> = plan
        .changed
        .iter()
        .flat_map(|c| {
            let name = s
                .fleet
                .server(c.id)
                .map(|srv| srv.name.clone())
                .unwrap_or_else(|| format!("#{}", c.id));
            let mut lines = Vec::new();
            if !c.before.is_empty() {
                lines.push(DiffLine {
                    kind: DiffLineKind::Context,
                    text: format!("{name}: {}", c.before.join(", ")),
                });
            }
            lines.push(DiffLine {
                kind: DiffLineKind::Add,
                text: format!("{name}: {}", c.after.join(", ")),
            });
            lines
        })
        .collect();
    let mut notes = Vec::new();
    if plan.missing > 0 {
        notes.push(format!(
            "{} server(s) in the file are not on this account and are skipped.",
            plan.missing
        ));
    }
    if plan.colors_set > 0 {
        notes.push(format!(
            "{} tag(s) get their colour from the file.",
            plan.colors_set
        ));
    }
    if plan.colors_kept > 0 {
        notes.push(format!(
            "{} tag(s) keep the colour they already have.",
            plan.colors_kept
        ));
    }

    let mut req = ConfirmRequest::new("Import tags", "tags")
        .summary(format!(
            "Adds {added} tag(s) to {} server(s). No tag is removed.",
            plan.changed.len()
        ))
        .severity(Severity::Normal)
        .diff(diff)
        .notes(notes)
        .log(false);
    req.confirm_label = Some("Import tags".to_owned());
    req.help_slug = Some("settings#tags".to_owned());
    on_intent(
        s,
        AppIntent::OpenConfirm(
            req,
            PendingMutation::LocalOnly {
                tag_action: Some(LocalTagMutation::ImportTagsJson(raw)),
            },
        ),
    );
}
