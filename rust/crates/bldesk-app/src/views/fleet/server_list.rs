//! Compute Fleet view (`ServerList.tsx` + `ServerContextMenu.tsx` + `TagFilter.tsx` + `TagEditor.tsx`).

use std::collections::{BTreeSet, HashSet};

use bldesk_core::api::schema::{Server, ServerActionBody, SubmittableActionBody};
use bldesk_core::confirm::{ConfirmRequest, Severity};
use bldesk_core::deeplink::{DeepLink, format_deep_link};
use bldesk_core::fleet::{
    ARCHIVE_HINT, alert_count_label, compare_servers_for_list, describe_action_type,
    describe_status, power_action_summary,
};
use bldesk_core::history::ChangeTarget;
use bldesk_core::tags::{
    color_hex, color_of, live_tag_counts, matches_tag_filter, matches_tag_prefixes, normalise_tag,
    parse_tag_search, tag_name_problem, tags_of,
};
use rune::tok::{radius, type_};
use rune::{Color, Cursor, Cx, El, ScrollSpec, TextEdit, TextStyle, col, el, row, spacer, text};

use super::{
    FleetMsg, choice_chip, current_unix_ms, divider, emit, parse_hex_color, primary_ipv4,
    private_ipv4s, public_ipv4s, server_effective_status, single_line_input, status_colors,
    vpc_name,
};
use crate::icons::{UiIcon, distro_logo_el, ui_icon};
use crate::state::{
    ActiveSection, AppIntent, AppState, LocalTagMutation, PendingMutation, ServerTab,
};
use crate::theme::{
    ThemePalette, badge, card, empty_state, error_banner, font, help_link_btn, page_header,
    primary_btn, primary_icon_btn, secondary_btn, secondary_icon_btn, status_dot, status_pill,
};

/// Table (list) vs Grid card layout toggle.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ServersViewMode {
    Table,
    #[default]
    Grid,
}

/// Open in-window row context menu state (replaces native `Tx::popup_menu` on Linux).
#[derive(Clone, Debug)]
pub struct ContextMenuAnchor {
    pub server_id: i64,
    pub x: f32,
    pub y: f32,
}

/// Inline local-tag editor state (add new tag or rename existing tag on a server).
pub struct TagEditorState {
    pub server_id: i64,
    /// `Some(old_tag)` when renaming; `None` when adding a tag to `server_id`.
    pub original_tag: Option<String>,
    pub input: TextEdit,
    pub error: Option<String>,
}

/// Persistent UI state for the Compute Fleet list.
#[derive(Default)]
pub struct ServerListState {
    pub search: TextEdit,
    pub region_filter: String,
    pub status_filter: String,
    pub tag_filter: Vec<String>,
    pub tag_filter_all: bool,
    pub tag_filter_open: bool,
    pub view_mode: ServersViewMode,
    pub context_menu: Option<ContextMenuAnchor>,
    pub tag_editor: Option<TagEditorState>,
}

impl ServerListState {
    fn region(&self) -> &str {
        if self.region_filter.is_empty() {
            "all"
        } else {
            self.region_filter.as_str()
        }
    }

    fn status(&self) -> &str {
        if self.status_filter.is_empty() {
            "all"
        } else {
            self.status_filter.as_str()
        }
    }
}

/// Computes the sorted, filtered list of servers using BLDesk's two-namespace search
/// (plain text matches name/IPv4/`#id`; `@prefix` matches local tags).
pub fn filtered_servers(s: &AppState, now_ms: i64) -> Vec<&Server> {
    let parsed = parse_tag_search(&s.fleet_ui.list.search.text);
    let query = parsed.plain.to_ascii_lowercase();
    let region_filter = s.fleet_ui.list.region();
    let status_filter = s.fleet_ui.list.status();
    let tag_filter = &s.fleet_ui.list.tag_filter;
    let match_all = s.fleet_ui.list.tag_filter_all;

    let mut out: Vec<&Server> = s
        .fleet
        .servers
        .iter()
        .filter(|srv| {
            let own = tags_of(&s.tags, srv.id);
            let matches_plain = query.is_empty()
                || srv.name.to_ascii_lowercase().contains(&query)
                || srv
                    .networks
                    .v4
                    .iter()
                    .any(|n| n.ip_address.contains(parsed.plain.as_str()))
                || (query.starts_with('#') && query[1..].parse::<i64>().ok() == Some(srv.id));
            let matches_region = region_filter == "all" || srv.region.slug == region_filter;
            let eff = server_effective_status(srv, &s.fleet, now_ms);
            let matches_status = status_filter == "all" || eff == status_filter;
            let matches_tags = matches_tag_filter(own, tag_filter, match_all)
                && matches_tag_prefixes(own, &parsed.tag_prefixes);
            matches_plain && matches_region && matches_status && matches_tags
        })
        .collect();

    out.sort_by(|a, b| {
        let sa = server_effective_status(a, &s.fleet, now_ms);
        let sb = server_effective_status(b, &s.fleet, now_ms);
        compare_servers_for_list(Some(sa), Some(&a.name), Some(sb), Some(&b.name))
    });
    out
}

pub(super) fn handle_msg(s: &mut AppState, msg: FleetMsg, intents: &mut Vec<AppIntent>) {
    match msg {
        FleetMsg::SetSearch(val) => {
            s.fleet_ui.list.search.replace_text(val);
        }
        FleetMsg::SetRegionFilter(r) => {
            s.fleet_ui.list.region_filter = r;
        }
        FleetMsg::SetStatusFilter(st) => {
            s.fleet_ui.list.status_filter = st;
        }
        FleetMsg::ToggleTagFilterOpen => {
            s.fleet_ui.list.tag_filter_open = !s.fleet_ui.list.tag_filter_open;
        }
        FleetMsg::CloseTagFilter => {
            s.fleet_ui.list.tag_filter_open = false;
        }
        FleetMsg::ToggleTagFilterValue(tag) => {
            let list = &mut s.fleet_ui.list.tag_filter;
            if let Some(idx) = list.iter().position(|t| t == &tag) {
                list.remove(idx);
            } else {
                list.push(tag);
            }
        }
        FleetMsg::ClearTagFilter => {
            s.fleet_ui.list.tag_filter.clear();
        }
        FleetMsg::SetTagFilterAll(all) => {
            s.fleet_ui.list.tag_filter_all = all;
        }
        FleetMsg::SetViewMode(mode) => {
            s.fleet_ui.list.view_mode = mode;
        }
        FleetMsg::OpenContextMenu { server_id, x, y } => {
            s.fleet_ui.list.context_menu = Some(ContextMenuAnchor { server_id, x, y });
        }
        FleetMsg::CloseContextMenu => {
            s.fleet_ui.list.context_menu = None;
        }
        FleetMsg::OpenTagEditor { server_id, tag } => {
            s.fleet_ui.list.context_menu = None;
            let initial = tag.clone().unwrap_or_default();
            s.fleet_ui.list.tag_editor = Some(TagEditorState {
                server_id,
                original_tag: tag,
                input: TextEdit::new(initial),
                error: None,
            });
        }
        FleetMsg::CloseTagEditor => {
            s.fleet_ui.list.tag_editor = None;
        }
        FleetMsg::SubmitAddTag => {
            let Some(ed) = s.fleet_ui.list.tag_editor.as_mut() else {
                return;
            };
            if let Some(problem) = tag_name_problem(&ed.input.text) {
                ed.error = Some(problem);
                return;
            }
            let tag = normalise_tag(&ed.input.text);
            let server_id = ed.server_id;
            let server_name = s
                .fleet
                .server(server_id)
                .map(|srv| srv.name.clone())
                .unwrap_or_else(|| format!("#{server_id}"));
            s.fleet_ui.list.tag_editor = None;
            let req = ConfirmRequest::new(format!("Add tag @{tag}"), server_name.clone())
                .summary("Local to this device and profile — nothing is sent to BinaryLane.")
                .target(ChangeTarget::server(server_id, server_name))
                .profile(s.active_profile_id())
                .log(false)
                .severity(Severity::Normal);
            intents.push(AppIntent::OpenConfirm(
                req,
                PendingMutation::LocalOnly {
                    tag_action: Some(LocalTagMutation::SetTag {
                        server_ids: vec![server_id],
                        tag,
                        present: true,
                    }),
                },
            ));
        }
        FleetMsg::SubmitRenameTag => {
            let Some(ed) = s.fleet_ui.list.tag_editor.as_mut() else {
                return;
            };
            let Some(old_name) = ed.original_tag.clone() else {
                return;
            };
            if let Some(problem) = tag_name_problem(&ed.input.text) {
                ed.error = Some(problem);
                return;
            }
            let new_name = normalise_tag(&ed.input.text);
            let server_id = ed.server_id;
            let server_name = s
                .fleet
                .server(server_id)
                .map(|srv| srv.name.clone())
                .unwrap_or_else(|| format!("#{server_id}"));
            s.fleet_ui.list.tag_editor = None;
            if new_name == old_name {
                return;
            }
            let req = ConfirmRequest::new(
                format!("Rename tag @{old_name} to @{new_name}"),
                server_name,
            )
            .summary("Local-only rename across servers carrying this tag on this device.")
            .profile(s.active_profile_id())
            .log(false)
            .severity(Severity::Normal);
            intents.push(AppIntent::OpenConfirm(
                req,
                PendingMutation::LocalOnly {
                    tag_action: Some(LocalTagMutation::RenameTag { old_name, new_name }),
                },
            ));
        }
        FleetMsg::RequestRemoveTag { server_id, tag } => {
            s.fleet_ui.list.tag_editor = None;
            let server_name = s
                .fleet
                .server(server_id)
                .map(|srv| srv.name.clone())
                .unwrap_or_else(|| format!("#{server_id}"));
            let req = ConfirmRequest::new(format!("Remove tag @{tag}"), server_name.clone())
                .summary("Local to this device and profile — nothing is sent to BinaryLane.")
                .target(ChangeTarget::server(server_id, server_name))
                .profile(s.active_profile_id())
                .log(false)
                .severity(Severity::Normal);
            intents.push(AppIntent::OpenConfirm(
                req,
                PendingMutation::LocalOnly {
                    tag_action: Some(LocalTagMutation::SetTag {
                        server_ids: vec![server_id],
                        tag,
                        present: false,
                    }),
                },
            ));
        }
        FleetMsg::RequestPowerAction {
            server_id,
            action_type,
        } => {
            s.fleet_ui.list.context_menu = None;
            let body = match action_type {
                "power_on" => ServerActionBody::PowerOn,
                "power_off" => ServerActionBody::PowerOff,
                "power_cycle" => ServerActionBody::PowerCycle,
                "reboot" => ServerActionBody::Reboot,
                "shutdown" => ServerActionBody::Shutdown,
                _ => return,
            };
            let target_name = s
                .fleet
                .server(server_id)
                .map(|srv| srv.name.clone())
                .unwrap_or_else(|| format!("#{server_id}"));
            let severity = match action_type {
                "power_off" | "power_cycle" => Severity::Destructive,
                _ => Severity::Normal,
            };
            let label = describe_action_type(action_type);
            let req = ConfirmRequest::new(label.clone(), target_name.clone())
                .target(ChangeTarget::server(server_id, target_name))
                .summary(power_action_summary(action_type))
                .severity(severity)
                .profile(s.active_profile_id())
                .log(true);
            intents.push(AppIntent::OpenConfirm(
                req,
                PendingMutation::ServerAction {
                    server_id,
                    body: SubmittableActionBody::Spec(body),
                    label,
                },
            ));
        }
        FleetMsg::RequestBackup { server_id } => {
            s.fleet_ui.list.context_menu = None;
            let target_name = s
                .fleet
                .server(server_id)
                .map(|srv| srv.name.clone())
                .unwrap_or_else(|| format!("#{server_id}"));
            let req = ConfirmRequest::new("Take Backup", target_name.clone())
                .target(ChangeTarget::server(server_id, target_name))
                .summary("Creates an on-demand temporary backup of this server.")
                .severity(Severity::Normal)
                .profile(s.active_profile_id())
                .log(true);
            intents.push(AppIntent::OpenConfirm(
                req,
                PendingMutation::TakeBackup {
                    server_id,
                    params: bldesk_core::api::schema::TakeBackupParams {
                        label: None,
                        backup_type: Some(bldesk_core::api::schema::BackupSlot::Temporary),
                        replacement_strategy: Some(
                            bldesk_core::api::schema::BackupReplacementStrategy::None,
                        ),
                        backup_id_to_replace: None,
                    },
                },
            ));
        }
        FleetMsg::OpenServer { server_id, tab } => {
            s.fleet_ui.list.context_menu = None;
            intents.push(AppIntent::OpenServer(server_id, tab));
        }
        FleetMsg::OpenSsh(server_id) => {
            s.fleet_ui.list.context_menu = None;
            intents.push(AppIntent::OpenSsh(server_id));
        }
        FleetMsg::OpenConsole(server_id) => {
            s.fleet_ui.list.context_menu = None;
            intents.push(AppIntent::OpenConsole(server_id));
        }
        FleetMsg::CopyIp(ip) => {
            s.fleet_ui.list.context_menu = None;
            intents.push(AppIntent::CopyText {
                label: "IP address".to_owned(),
                text: ip,
            });
        }
        FleetMsg::CopyDeepLink { server_id, console } => {
            s.fleet_ui.list.context_menu = None;
            let link = if console {
                format_deep_link(&DeepLink::Console {
                    server_id: server_id as u64,
                    account: None,
                })
            } else {
                format_deep_link(&DeepLink::Server {
                    server_id: server_id as u64,
                    sub_tab: None,
                    account: None,
                })
            };
            intents.push(AppIntent::CopyText {
                label: if console {
                    "console link"
                } else {
                    "server link"
                }
                .to_owned(),
                text: link,
            });
        }
        FleetMsg::OpenTemplates => {
            intents.push(AppIntent::Navigate(ActiveSection::Templates));
        }
        _ => {}
    }
}

/// Main Compute Fleet view (`ServerList.tsx`).
pub fn view(s: &AppState, cx: &mut Cx<AppState>) -> El {
    let p = ThemePalette::for_mode(s.dark);
    let now_ms = current_unix_ms();
    let filtered = filtered_servers(s, now_ms);
    let total_label = if filtered.len() == 1 {
        "1 server".to_owned()
    } else {
        format!("{} servers", filtered.len())
    };

    let mut available_regions: BTreeSet<String> = s
        .fleet
        .regions
        .iter()
        .filter(|r| r.available)
        .map(|r| r.slug.clone())
        .collect();
    for srv in &s.fleet.servers {
        if !srv.region.slug.is_empty() {
            available_regions.insert(srv.region.slug.clone());
        }
    }

    let live_ids: HashSet<i64> = s.fleet.servers.iter().map(|srv| srv.id).collect();
    let tag_options = live_tag_counts(&s.tags, &live_ids);

    let mut page = col()
        .key("fleet-servers-view")
        .w_full()
        .h_full()
        .scroll(ScrollSpec::default())
        .padding(18.0)
        .gap(12.0)
        .fill(p.bg);

    if let Some(err) = &s.fleet.last_error {
        page = page.child(error_banner("Couldn't load server list", Some(err), &p));
    }

    // Header row matching dashboard-dark.png
    let is_table = s.fleet_ui.list.view_mode == ServersViewMode::Table;
    let is_grid = s.fleet_ui.list.view_mode == ServersViewMode::Grid;
    let view_toggle = row()
        .key("fleet-view-toggle")
        .gap(0.0)
        .radius(6.0)
        .fill(p.surface)
        .border(1.0, p.border)
        .shrink()
        .child(
            el().key("fleet-mode-table")
                .role("button")
                .label("List view")
                .help("List view")
                .focusable(true)
                .press_on_return()
                .cursor(Cursor::Pointer)
                .px(8.0)
                .py(6.0)
                .radius(5.0)
                .fill(if is_table {
                    p.brand_blue
                } else {
                    Color::TRANSPARENT
                })
                .hover_fill(if is_table {
                    p.brand_blue_hover
                } else {
                    p.hover
                })
                .on_press(|st: &mut AppState| {
                    emit(st, FleetMsg::SetViewMode(ServersViewMode::Table))
                })
                .child(ui_icon(
                    UiIcon::List,
                    14.0,
                    if is_table { Color::WHITE } else { p.text_muted },
                )),
        )
        .child(
            el().key("fleet-mode-grid")
                .role("button")
                .label("Grid view")
                .help("Grid view")
                .focusable(true)
                .press_on_return()
                .cursor(Cursor::Pointer)
                .px(8.0)
                .py(6.0)
                .radius(5.0)
                .fill(if is_grid {
                    p.brand_blue
                } else {
                    Color::TRANSPARENT
                })
                .hover_fill(if is_grid { p.brand_blue_hover } else { p.hover })
                .on_press(|st: &mut AppState| {
                    emit(st, FleetMsg::SetViewMode(ServersViewMode::Grid))
                })
                .child(ui_icon(
                    UiIcon::Grid,
                    14.0,
                    if is_grid { Color::WHITE } else { p.text_muted },
                )),
        );

    let header_controls = row()
        .gap(8.0)
        .center_y()
        .shrink()
        .child(
            secondary_icon_btn(
                "fleet-open-templates",
                UiIcon::LayoutTemplate,
                "Templates",
                &p,
            )
            .on_press(|st: &mut AppState| emit(st, FleetMsg::OpenTemplates)),
        )
        .child(view_toggle)
        .child(
            primary_icon_btn("fleet-add-server", UiIcon::Plus, "Add Server", &p)
                .on_press(|st: &mut AppState| emit(st, FleetMsg::OpenCreateServer(None))),
        )
        .child(
            help_link_btn("fleet-help-servers", "servers", &p).on_press(|st: &mut AppState| {
                st.fleet_ui
                    .pending_intents
                    .push(AppIntent::OpenHelp("servers".to_owned()));
            }),
        );

    page = page.child(
        page_header(
            UiIcon::Server,
            "Virtual Servers",
            Some(total_label),
            Some(
                "Manage compute instances, view live network routes and launch instant terminals.",
            ),
            Some(header_controls),
            &p,
        )
        .key("fleet-header"),
    );

    // Filter toolbar
    let mut region_row = row().gap(4.0).center_y().child(
        choice_chip(
            "fleet-region-all",
            "All Regions",
            s.fleet_ui.list.region() == "all",
            false,
            &p,
        )
        .on_press(|st: &mut AppState| emit(st, FleetMsg::SetRegionFilter("all".to_owned()))),
    );
    for slug in &available_regions {
        let active = s.fleet_ui.list.region() == slug;
        let slug_cl = slug.clone();
        region_row = region_row.child(
            choice_chip(
                format!("fleet-region-{slug}"),
                slug.to_ascii_uppercase(),
                active,
                false,
                &p,
            )
            .on_press(move |st: &mut AppState| {
                emit(st, FleetMsg::SetRegionFilter(slug_cl.clone()))
            }),
        );
    }

    let status_row = row()
        .gap(4.0)
        .center_y()
        .child(status_chip(
            "all",
            "All Status",
            s.fleet_ui.list.status(),
            None,
            &p,
        ))
        .child(status_chip(
            "active",
            "Running",
            s.fleet_ui.list.status(),
            None,
            &p,
        ))
        .child(status_chip(
            "off",
            "Stopped",
            s.fleet_ui.list.status(),
            None,
            &p,
        ))
        .child(status_chip(
            "archive",
            "Archive",
            s.fleet_ui.list.status(),
            Some(ARCHIVE_HINT),
            &p,
        ));

    let tag_btn_label = match s.fleet_ui.list.tag_filter.len() {
        0 => "All Tags".to_owned(),
        1 => format!("@{}", s.fleet_ui.list.tag_filter[0]),
        n => format!("{n} tags"),
    };

    page = page.child(
        card(&p)
            .key("fleet-filter-bar")
            .gap(8.0)
            .child(
                row()
                    .w_full()
                    .gap(10.0)
                    .center_y()
                    .child(el().grow(1.0).min_w(200.0).child(single_line_input(
                        "fleet-search-input",
                        &s.fleet_ui.list.search,
                        "Filter by name or IP, or @tag...",
                        &p,
                        false,
                        |st: &mut AppState| &mut st.fleet_ui.list.search,
                    )))
                    .child(
                        secondary_btn("fleet-tag-filter-btn", tag_btn_label, &p)
                            .on_press(|st: &mut AppState| emit(st, FleetMsg::ToggleTagFilterOpen)),
                    ),
            )
            .child(
                row()
                    .w_full()
                    .gap(10.0)
                    .scroll_x()
                    .center_y()
                    .child(region_row)
                    .child(spacer())
                    .child(status_row),
            ),
    );

    // Inline Tag Filter popover
    if s.fleet_ui.list.tag_filter_open {
        page = page.child(view_tag_filter_panel(s, &tag_options, &p));
    }

    // Inline Tag Editor popover
    if let Some(ed) = &s.fleet_ui.list.tag_editor {
        page = page.child(view_tag_editor_panel(s, ed, &p));
    }

    // Loading / Empty / List / Grid
    let win_w = cx.window_size().0;
    let compact_width = win_w < 1140.0;
    let grid_cols = if win_w >= 1000.0 {
        3
    } else if win_w >= 680.0 {
        2
    } else {
        1
    };
    if s.fleet.loading && s.fleet.servers.is_empty() {
        page = page.child(empty_state(
            "Loading server fleet...",
            "Fetching compute instances from BinaryLane.",
            &p,
        ));
    } else if filtered.is_empty() {
        let has_filters = !s.fleet_ui.list.search.text.trim().is_empty()
            || s.fleet_ui.list.region() != "all"
            || s.fleet_ui.list.status() != "all"
            || !s.fleet_ui.list.tag_filter.is_empty();
        page = page.child(
            empty_state(
                "No servers found",
                if has_filters {
                    "Try adjusting your search criteria or filter options."
                } else {
                    "You do not have any virtual servers configured yet in this account."
                },
                &p,
            )
            .child(
                primary_btn("fleet-empty-deploy", "Deploy New Server", &p)
                    .on_press(|st: &mut AppState| emit(st, FleetMsg::OpenCreateServer(None))),
            ),
        );
    } else {
        match s.fleet_ui.list.view_mode {
            ServersViewMode::Table => {
                page = page.child(view_table(s, &filtered, now_ms, compact_width, &p));
            }
            ServersViewMode::Grid => {
                page = page.child(view_grid(s, &filtered, now_ms, grid_cols, &p));
            }
        }
    }

    // In-window Row Context Menu (right-click or `⋯` trigger)
    if let Some(menu) = &s.fleet_ui.list.context_menu
        && let Some(srv) = s.fleet.server(menu.server_id)
    {
        page = page.child(view_context_menu(srv, s, now_ms, &p));
    }

    page
}

fn status_chip(
    key: &'static str,
    label: &'static str,
    current: &str,
    hint: Option<&'static str>,
    p: &ThemePalette,
) -> El {
    let mut c = choice_chip(
        format!("fleet-status-{key}"),
        label,
        current == key,
        false,
        p,
    )
    .on_press(move |st: &mut AppState| emit(st, FleetMsg::SetStatusFilter(key.to_owned())));
    if let Some(h) = hint {
        c = c.help(h);
    }
    c
}

fn view_tag_filter_panel(
    s: &AppState,
    options: &[bldesk_core::tags::TagCount],
    p: &ThemePalette,
) -> El {
    let match_all = s.fleet_ui.list.tag_filter_all;
    let mut box_el = card(p)
        .key("fleet-tag-filter-panel")
        .gap(8.0)
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .child(text("Filter by tag").font(type_::LABEL).color(p.text))
                .child(
                    row()
                        .gap(6.0)
                        .child(
                            choice_chip("tag-mode-any", "Any", !match_all, false, p).on_press(
                                |st: &mut AppState| emit(st, FleetMsg::SetTagFilterAll(false)),
                            ),
                        )
                        .child(
                            choice_chip("tag-mode-all", "All", match_all, false, p).on_press(
                                |st: &mut AppState| emit(st, FleetMsg::SetTagFilterAll(true)),
                            ),
                        )
                        .child(
                            secondary_btn("tag-filter-clear", "Clear", p)
                                .on_press(|st: &mut AppState| emit(st, FleetMsg::ClearTagFilter)),
                        )
                        .child(
                            secondary_btn("tag-filter-close", "Close", p)
                                .on_press(|st: &mut AppState| emit(st, FleetMsg::CloseTagFilter)),
                        ),
                ),
        )
        .child(
            text(if match_all {
                "Servers with every ticked tag."
            } else {
                "Servers with at least one ticked tag."
            })
            .font(TextStyle::new(11.0, 400.0))
            .color(p.text_muted),
        );

    if options.is_empty() {
        box_el = box_el.child(
            text("No server has a tag yet.")
                .font(type_::BODY)
                .color(p.text_muted),
        );
    } else {
        let mut r = row().gap(6.0).scroll_x().w_full();
        for opt in options {
            let selected = s.fleet_ui.list.tag_filter.contains(&opt.tag);
            let tag_cl = opt.tag.clone();
            r = r.child(
                choice_chip(
                    format!("tag-opt-{}", opt.tag),
                    format!("@{} ({})", opt.tag, opt.count),
                    selected,
                    false,
                    p,
                )
                .on_press(move |st: &mut AppState| {
                    emit(st, FleetMsg::ToggleTagFilterValue(tag_cl.clone()))
                }),
            );
        }
        box_el = box_el.child(r);
    }
    box_el
}

fn view_tag_editor_panel(s: &AppState, ed: &TagEditorState, p: &ThemePalette) -> El {
    let server_name = s
        .fleet
        .server(ed.server_id)
        .map(|srv| srv.name.as_str())
        .unwrap_or("server");
    let title = match &ed.original_tag {
        Some(old) => format!("Edit tag @{old} on {server_name}"),
        None => format!("Add local tag on {server_name}"),
    };
    let is_rename = ed.original_tag.is_some();
    let rm_srv = ed.server_id;
    let rm_tag = ed.original_tag.clone();

    let mut panel = card(p)
        .key("fleet-tag-editor-panel")
        .gap(8.0)
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .child(text(title).font(type_::LABEL).color(p.text))
                .child(badge("Local only", p.info, p.info_soft)),
        )
        .child(
            text("Local to this device and profile — nothing is sent to BinaryLane. Changes are confirmed with log: false.")
                .font(TextStyle::new(11.0, 400.0))
                .color(p.text_muted),
        )
        .child(single_line_input(
            "fleet-tag-editor-input",
            &ed.input,
            "e.g. prod, web, db-primary",
            p,
            false,
            |st: &mut AppState| {
                &mut st
                    .fleet_ui
                    .list
                    .tag_editor
                    .as_mut()
                    .expect("tag editor present")
                    .input
            },
        ));

    if let Some(err) = &ed.error {
        panel = panel.child(text(err.clone()).font(type_::LABEL).color(p.danger));
    }

    let mut actions = row().gap(8.0).justify_between().w_full();
    if let Some(tag_to_rm) = rm_tag {
        actions = actions.child(
            secondary_btn("tag-editor-remove", "Remove from this server", p).on_press(
                move |st: &mut AppState| {
                    emit(
                        st,
                        FleetMsg::RequestRemoveTag {
                            server_id: rm_srv,
                            tag: tag_to_rm.clone(),
                        },
                    )
                },
            ),
        );
    } else {
        actions = actions.child(spacer());
    }
    actions = actions.child(
        row()
            .gap(6.0)
            .child(
                secondary_btn("tag-editor-cancel", "Cancel", p)
                    .on_press(|st: &mut AppState| emit(st, FleetMsg::CloseTagEditor)),
            )
            .child(
                primary_btn(
                    "tag-editor-save",
                    if is_rename { "Rename tag" } else { "Add tag" },
                    p,
                )
                .on_press(move |st: &mut AppState| {
                    if is_rename {
                        emit(st, FleetMsg::SubmitRenameTag)
                    } else {
                        emit(st, FleetMsg::SubmitAddTag)
                    }
                }),
            ),
    );
    panel.child(actions)
}

fn render_tag_pills(server_id: i64, s: &AppState, p: &ThemePalette) -> El {
    let own = tags_of(&s.tags, server_id);
    let mut r = row().gap(4.0).center_y();
    let max_visible = 3usize;
    for tag in own.iter().take(max_visible) {
        let dot_color = color_of(&s.tag_colors, tag)
            .and_then(color_hex)
            .and_then(|h| parse_hex_color(&h))
            .unwrap_or(p.accent);
        let tag_cl = tag.clone();
        r = r.child(
            el().key(format!("srv-{server_id}-tag-{tag}"))
                .role("button")
                .label(format!("Edit tag @{tag}"))
                .focusable(true)
                .press_on_return()
                .cursor(Cursor::Pointer)
                .px(6.0)
                .py(1.5)
                .radius(999.0)
                .fill(dot_color.alpha(0.15))
                .border(1.0, dot_color.alpha(0.4))
                .hover_fill(dot_color.alpha(0.25))
                .on_press(move |st: &mut AppState| {
                    emit(
                        st,
                        FleetMsg::OpenTagEditor {
                            server_id,
                            tag: Some(tag_cl.clone()),
                        },
                    )
                })
                .child(
                    row()
                        .gap(4.0)
                        .center_y()
                        .child(status_dot(dot_color, 6.0))
                        .child(
                            text(format!("@{tag}"))
                                .font(TextStyle::new(10.5, 500.0))
                                .color(p.text),
                        ),
                ),
        );
    }
    if own.len() > max_visible {
        let hidden = own[max_visible..].join(", ");
        r = r.child(
            badge(
                format!("+{}", own.len() - max_visible),
                p.text_muted,
                p.surface_alt,
            )
            .help(hidden),
        );
    }
    r = r.child(
        el().key(format!("srv-{server_id}-tag-add"))
            .role("button")
            .label("Add local tag")
            .help("Add a local tag")
            .focusable(true)
            .press_on_return()
            .cursor(Cursor::Pointer)
            .px(5.0)
            .py(1.0)
            .radius(999.0)
            .fill(p.surface_alt)
            .border(1.0, p.border_subtle)
            .hover_fill(p.hover)
            .on_press(move |st: &mut AppState| {
                emit(
                    st,
                    FleetMsg::OpenTagEditor {
                        server_id,
                        tag: None,
                    },
                )
            })
            .child(
                text("+ tag")
                    .font(TextStyle::new(10.0, 500.0))
                    .color(p.text_muted),
            ),
    );
    r
}

fn alert_pill(server_id: i64, s: &AppState, p: &ThemePalette) -> Option<El> {
    if !s.fleet.has_threshold_alert(server_id) {
        return None;
    }
    let label = s
        .fleet
        .server_threshold_alerts
        .get(&server_id)
        .map(|list| {
            let core_list: Vec<bldesk_core::fleet::ThresholdAlert> = list
                .iter()
                .map(|a| bldesk_core::fleet::ThresholdAlert {
                    alert_type: a.alert_type.as_str().to_owned(),
                    name: a.name.clone(),
                    unit: a.unit.clone(),
                    description: a.description.clone(),
                    enabled: a.enabled,
                    value: a.value as f64,
                    current_value: a.current_value.map(|v| v as f64),
                    last_raised: a.last_raised.clone(),
                    last_cleared: a.last_cleared.clone(),
                })
                .collect();
            let raised = bldesk_core::fleet::raised_alerts(&core_list);
            alert_count_label(Some(&raised))
        })
        .unwrap_or_else(|| alert_count_label(None));
    Some(
        el().key(format!("srv-{server_id}-alert-pill"))
            .role("button")
            .label(label.clone())
            .focusable(true)
            .press_on_return()
            .cursor(Cursor::Pointer)
            .on_press(move |st: &mut AppState| {
                emit(
                    st,
                    FleetMsg::OpenServer {
                        server_id,
                        tab: ServerTab::Settings,
                    },
                )
            })
            .child(badge(label, p.danger, p.danger_soft)),
    )
}

fn view_table(
    s: &AppState,
    servers: &[&Server],
    now_ms: i64,
    compact: bool,
    p: &ThemePalette,
) -> El {
    let mut table = col()
        .key("fleet-table-card")
        .w_full()
        .radius(radius::MD)
        .fill(p.surface)
        .border(1.0, p.border);

    let mut header = row()
        .key("fleet-table-header")
        .w_full()
        .px(14.0)
        .py(9.0)
        .gap(8.0)
        .fill(p.surface_alt)
        .child(
            col()
                .grow(1.4)
                .shrink()
                .min_w(140.0)
                .child(text("SERVER").font(font::TINY).color(p.text_dim)),
        );
    if compact {
        header = header
            .child(
                col()
                    .w(150.0)
                    .shrink()
                    .child(text("IP / VPC").font(font::TINY).color(p.text_dim)),
            )
            .child(
                col()
                    .w(118.0)
                    .shrink()
                    .child(text("CONFIG").font(font::TINY).color(p.text_dim)),
            )
            .child(
                row()
                    .w(112.0)
                    .shrink()
                    .justify_end()
                    .child(text("ACTIONS").font(font::TINY).color(p.text_dim)),
            );
    } else {
        header = header
            .child(
                col()
                    .w(144.0)
                    .shrink()
                    .child(text("PUBLIC IP").font(font::TINY).color(p.text_dim)),
            )
            .child(
                col()
                    .w(118.0)
                    .shrink()
                    .child(text("PRIVATE / VPC").font(font::TINY).color(p.text_dim)),
            )
            .child(
                col()
                    .w(130.0)
                    .shrink()
                    .child(text("CONFIGURATION").font(font::TINY).color(p.text_dim)),
            )
            .child(
                row()
                    .w(166.0)
                    .shrink()
                    .justify_end()
                    .child(text("ACTIONS").font(font::TINY).color(p.text_dim)),
            );
    }
    table = table.child(header).child(divider(p.border));

    for srv in servers {
        let id = srv.id;
        let eff = server_effective_status(srv, &s.fleet, now_ms);
        let status = describe_status(Some(eff));
        let (tone_fg, tone_bg) = status_colors(status.tone, p);
        let pub_ips = public_ipv4s(srv);
        let priv_ips = private_ipv4s(srv);
        let ram_gb = srv.memory as f64 / 1024.0;
        let distro = srv.image.full_name.as_deref().unwrap_or(&srv.image.name);

        let mut name_meta = row()
            .w_full()
            .min_w(0.0)
            .gap(8.0)
            .center_y()
            .child(distro_logo_el(srv.image.distribution.as_deref(), 20.0))
            .child(
                text(srv.name.clone())
                    .font(TextStyle::new(13.0, 600.0))
                    .color(p.link)
                    .shrink()
                    .truncate()
                    .help(srv.name.clone()),
            );
        name_meta = name_meta.child(status_pill(
            status.label.clone(),
            tone_fg,
            tone_bg,
            tone_fg.alpha(0.35),
        ));
        let alert_below = if compact {
            alert_pill(id, s, p)
        } else {
            if let Some(pill) = alert_pill(id, s, p) {
                name_meta = name_meta.child(pill);
            }
            None
        };

        let mut server_col = col()
            .grow(1.4)
            .shrink()
            .min_w(0.0)
            .gap(3.0)
            .child(name_meta);
        if let Some(pill) = alert_below {
            server_col = server_col.child(row().child(pill));
        }
        server_col = server_col
            .child(
                text(format!("#{id} · {distro}"))
                    .font(TextStyle::new(11.0, 400.0))
                    .color(p.text_muted)
                    .truncate(),
            )
            .child(render_tag_pills(id, s, p));
        if srv.cancelled_at.is_some() {
            server_col = server_col.child(badge("Cancelled", p.warning, p.warning_soft));
        }

        let cfg_col = col()
            .w(if compact { 118.0 } else { 124.0 })
            .shrink()
            .gap(2.0)
            .child(
                text(format!("{} vCPU · {ram_gb:.0} GB RAM", srv.vcpus))
                    .font(type_::LABEL)
                    .color(p.text),
            )
            .child(
                text(format!(
                    "{} GB · {}",
                    srv.disk,
                    srv.region.slug.to_ascii_uppercase()
                ))
                .font(TextStyle::new(11.0, 400.0))
                .color(p.text_muted),
            );

        let mut acts = row()
            .w(if compact { 112.0 } else { 166.0 })
            .shrink()
            .gap(4.0)
            .center_y()
            .justify_end()
            .child(
                primary_icon_btn(format!("srv-{id}-ssh"), UiIcon::Terminal, "SSH", p)
                    .on_press(move |st: &mut AppState| emit(st, FleetMsg::OpenSsh(id))),
            );
        if !compact {
            if eff == "active" {
                acts = acts
                    .child(
                        el().key(format!("srv-{id}-reboot"))
                            .role("button")
                            .help("Reboot")
                            .label(format!("Reboot {}", srv.name))
                            .focusable(true)
                            .press_on_return()
                            .cursor(Cursor::Pointer)
                            .size(28.0, 28.0)
                            .radius(6.0)
                            .fill(p.surface)
                            .border(1.0, p.border)
                            .hover_fill(p.hover)
                            .center()
                            .on_press(move |st: &mut AppState| {
                                emit(
                                    st,
                                    FleetMsg::RequestPowerAction {
                                        server_id: id,
                                        action_type: "reboot",
                                    },
                                )
                            })
                            .child(ui_icon(UiIcon::RotateCw, 13.0, p.text_muted)),
                    )
                    .child(
                        el().key(format!("srv-{id}-shutdown"))
                            .role("button")
                            .help("Shutdown")
                            .label(format!("Shutdown {}", srv.name))
                            .focusable(true)
                            .press_on_return()
                            .cursor(Cursor::Pointer)
                            .size(28.0, 28.0)
                            .radius(6.0)
                            .fill(p.surface)
                            .border(1.0, p.border)
                            .hover_fill(p.danger_soft)
                            .center()
                            .on_press(move |st: &mut AppState| {
                                emit(
                                    st,
                                    FleetMsg::RequestPowerAction {
                                        server_id: id,
                                        action_type: "shutdown",
                                    },
                                )
                            })
                            .child(ui_icon(UiIcon::Power, 13.0, p.text_muted)),
                    );
            } else if eff == "off" {
                acts = acts.child(
                    secondary_btn(format!("srv-{id}-power-on"), "On", p).on_press(
                        move |st: &mut AppState| {
                            emit(
                                st,
                                FleetMsg::RequestPowerAction {
                                    server_id: id,
                                    action_type: "power_on",
                                },
                            )
                        },
                    ),
                );
            }
        }
        acts = acts.child(
            secondary_btn(format!("srv-{id}-menu-btn"), "⋯", p).on_press(
                move |st: &mut AppState| {
                    emit(
                        st,
                        FleetMsg::OpenContextMenu {
                            server_id: id,
                            x: 0.0,
                            y: 0.0,
                        },
                    )
                },
            ),
        );

        let mut row_el = row()
            .key(format!("fleet-row-{id}"))
            .w_full()
            .px(12.0)
            .py(10.0)
            .gap(8.0)
            .center_y()
            .cursor(Cursor::Pointer)
            .hover_fill(p.hover)
            .on_press(move |st: &mut AppState| {
                emit(
                    st,
                    FleetMsg::OpenServer {
                        server_id: id,
                        tab: ServerTab::Overview,
                    },
                )
            })
            .on_secondary_press(move |st: &mut AppState, ptr, _tx| {
                emit(
                    st,
                    FleetMsg::OpenContextMenu {
                        server_id: id,
                        x: ptr.x,
                        y: ptr.y,
                    },
                )
            })
            .child(server_col);

        if compact {
            let mut addr_col = col().w(150.0).shrink().gap(2.0);
            if pub_ips.is_empty() {
                addr_col = addr_col.child(text("None").font(type_::LABEL).color(p.text_dim));
            } else {
                for ip in &pub_ips {
                    addr_col = addr_col.child(
                        text((*ip).to_owned())
                            .font(TextStyle::new(11.0, 400.0).mono())
                            .color(p.text),
                    );
                }
            }
            for ip in &priv_ips {
                addr_col = addr_col.child(
                    text((*ip).to_owned())
                        .font(TextStyle::new(10.5, 400.0).mono())
                        .color(p.text_muted),
                );
            }
            if let Some(vid) = srv.vpc_id {
                let vlabel = vpc_name(&s.fleet, vid)
                    .map(ToOwned::to_owned)
                    .unwrap_or_else(|| format!("VPC #{vid}"));
                addr_col = addr_col.child(row().child(badge(vlabel, p.info, p.info_soft)));
            }
            row_el = row_el.child(addr_col);
        } else {
            let pub_col = if pub_ips.is_empty() {
                col()
                    .w(136.0)
                    .shrink()
                    .child(text("None").font(type_::LABEL).color(p.text_dim))
            } else {
                let mut c = col().w(136.0).shrink().gap(2.0);
                for ip in pub_ips {
                    let ip_cl = ip.to_owned();
                    c = c.child(
                        row()
                            .gap(4.0)
                            .center_y()
                            .child(
                                text(ip.to_owned())
                                    .font(TextStyle::new(11.0, 400.0).mono())
                                    .color(p.text),
                            )
                            .child(
                                el().key(format!("srv-{id}-copy-{ip}"))
                                    .role("button")
                                    .label(format!("Copy {ip}"))
                                    .focusable(true)
                                    .cursor(Cursor::Pointer)
                                    .px(3.0)
                                    .py(1.0)
                                    .radius(radius::SM)
                                    .fill(p.surface_alt)
                                    .on_press(move |st: &mut AppState| {
                                        emit(st, FleetMsg::CopyIp(ip_cl.clone()))
                                    })
                                    .child(
                                        text("Copy")
                                            .font(TextStyle::new(9.0, 500.0))
                                            .color(p.text_muted),
                                    ),
                            ),
                    );
                }
                c
            };

            let mut priv_col = col().w(118.0).shrink().gap(2.0);
            if priv_ips.is_empty() {
                priv_col = priv_col.child(text("None").font(type_::LABEL).color(p.text_dim));
            } else {
                for ip in priv_ips {
                    priv_col = priv_col.child(
                        text(ip.to_owned())
                            .font(TextStyle::new(11.0, 400.0).mono())
                            .color(p.text_muted),
                    );
                }
            }
            if let Some(vid) = srv.vpc_id {
                let vlabel = vpc_name(&s.fleet, vid)
                    .map(ToOwned::to_owned)
                    .unwrap_or_else(|| format!("VPC #{vid}"));
                priv_col = priv_col.child(row().child(badge(vlabel, p.info, p.info_soft)));
            }
            row_el = row_el.child(pub_col).child(priv_col);
        }

        row_el = row_el.child(cfg_col).child(acts);

        if let Some(hint) = status.hint {
            row_el = row_el.help(hint);
        }
        table = table.child(row_el).child(divider(p.border_subtle));
    }

    table
}

fn view_grid(s: &AppState, servers: &[&Server], now_ms: i64, cols: usize, p: &ThemePalette) -> El {
    let mut grid_col = col().key("fleet-grid").w_full().gap(14.0);
    for (row_idx, chunk) in servers.chunks(cols.max(1)).enumerate() {
        let mut r = row()
            .key(format!("fleet-grid-row-{row_idx}"))
            .w_full()
            .gap(14.0);
        for srv in chunk {
            let id = srv.id;
            let eff = server_effective_status(srv, &s.fleet, now_ms);
            let status = describe_status(Some(eff));
            let (tone_fg, tone_bg) = status_colors(status.tone, p);
            let pub_ip_opt = primary_ipv4(srv);
            let pub_ip = pub_ip_opt.unwrap_or("None");
            let priv_ips = private_ipv4s(srv);
            let ram_gb = srv.memory as f64 / 1024.0;
            let own_tags = tags_of(&s.tags, id);

            let mut c = col()
                .key(format!("fleet-card-{id}"))
                .grow(1.0)
                .min_w(0.0)
                .padding(16.0)
                .gap(10.0)
                .radius(radius::MD)
                .fill(p.surface)
                .border(1.0, p.border)
                .hover_fill(if p.dark {
                    Color::srgb_u8(48, 54, 60)
                } else {
                    Color::srgb_u8(252, 253, 254)
                })
                .cursor(Cursor::Pointer)
                .on_press(move |st: &mut AppState| {
                    emit(
                        st,
                        FleetMsg::OpenServer {
                            server_id: id,
                            tab: ServerTab::Overview,
                        },
                    )
                })
                .on_secondary_press(move |st: &mut AppState, ptr, _tx| {
                    emit(
                        st,
                        FleetMsg::OpenContextMenu {
                            server_id: id,
                            x: ptr.x,
                            y: ptr.y,
                        },
                    )
                })
                .child(
                    row()
                        .w_full()
                        .min_w(0.0)
                        .gap(10.0)
                        .center_y()
                        .child(distro_logo_el(srv.image.distribution.as_deref(), 26.0))
                        .child(
                            col()
                                .grow(1.0)
                                .shrink()
                                .min_w(0.0)
                                .gap(2.0)
                                .child(
                                    text(srv.name.clone())
                                        .font(TextStyle::new(14.0, 600.0))
                                        .color(p.link)
                                        .w_full()
                                        .min_w(0.0)
                                        .truncate()
                                        .help(srv.name.clone()),
                                )
                                .child(
                                    text(format!("#{id}"))
                                        .font(TextStyle::new(11.0, 400.0).mono())
                                        .color(p.text_dim),
                                ),
                        )
                        .child(status_pill(
                            status.label.clone(),
                            tone_fg,
                            tone_bg,
                            tone_fg.alpha(0.35),
                        )),
                );

            if !own_tags.is_empty() {
                c = c.child(render_tag_pills(id, s, p));
            }
            if let Some(pill) = alert_pill(id, s, p) {
                c = c.child(pill);
            }

            let mut ip_row = row().w_full().center_y().justify_between().gap(6.0).child(
                text(pub_ip.to_owned())
                    .font(TextStyle::new(12.0, 400.0).mono())
                    .color(p.text)
                    .min_w(0.0)
                    .shrink()
                    .truncate(),
            );
            if let Some(ip_str) = pub_ip_opt {
                let ip_cl = ip_str.to_owned();
                ip_row = ip_row.child(
                    el().key(format!("fleet-card-{id}-copy-ip"))
                        .role("button")
                        .label(format!("Copy {ip_str}"))
                        .help(format!("Copy {ip_str}"))
                        .focusable(true)
                        .press_on_return()
                        .cursor(Cursor::Pointer)
                        .size(24.0, 24.0)
                        .radius(5.0)
                        .hover_fill(p.hover)
                        .center()
                        .on_press(move |st: &mut AppState| {
                            emit(st, FleetMsg::CopyIp(ip_cl.clone()))
                        })
                        .child(ui_icon(UiIcon::Copy, 13.0, p.text_muted)),
                );
            }

            let mut ip_block = col().w_full().gap(2.0).child(ip_row);
            if !priv_ips.is_empty() {
                ip_block = ip_block.child(
                    text(priv_ips.join(", "))
                        .font(TextStyle::new(10.5, 400.0).mono())
                        .color(p.text_dim)
                        .truncate(),
                );
            }

            c = c
                .child(divider(p.border_subtle))
                .child(
                    row()
                        .w_full()
                        .gap(8.0)
                        .py(6.0)
                        .child(spec_cell("CPU", format!("{} vCPU", srv.vcpus), p))
                        .child(spec_cell("RAM", format!("{ram_gb:.0} GB"), p))
                        .child(spec_cell("DISK", format!("{} GB", srv.disk), p)),
                )
                .child(divider(p.border_subtle))
                .child(ip_block)
                .child(spacer())
                .child(divider(p.border_subtle))
                .child(
                    row()
                        .w_full()
                        .center_y()
                        .justify_between()
                        .child(
                            text(srv.region.name.clone())
                                .font(font::SMALL)
                                .color(p.text_muted),
                        )
                        .child(
                            primary_icon_btn(
                                format!("fleet-card-{id}-ssh"),
                                UiIcon::Terminal,
                                "SSH",
                                p,
                            )
                            .on_press(move |st: &mut AppState| emit(st, FleetMsg::OpenSsh(id))),
                        ),
                );
            r = r.child(c);
        }
        for _ in chunk.len()..cols {
            r = r.child(el().grow(1.0).min_w(0.0));
        }
        grid_col = grid_col.child(r);
    }
    grid_col
}

fn spec_cell(label: &'static str, value: String, p: &ThemePalette) -> El {
    col()
        .grow(1.0)
        .center()
        .gap(2.0)
        .child(text(label).font(font::TINY).color(p.text_dim))
        .child(text(value).font(TextStyle::new(12.5, 600.0)).color(p.text))
}

fn view_context_menu(srv: &Server, s: &AppState, now_ms: i64, p: &ThemePalette) -> El {
    let id = srv.id;
    let ip = primary_ipv4(srv).map(ToOwned::to_owned);
    let eff = server_effective_status(srv, &s.fleet, now_ms);
    let is_running = eff == "active";

    let mut menu = card(p)
        .key(format!("fleet-ctx-menu-{id}"))
        .w(260.0)
        .gap(4.0)
        .padding(8.0)
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .pb(4.0)
                .child(
                    text(format!("{} #{id}", srv.name))
                        .font(type_::LABEL)
                        .color(p.text),
                )
                .child(
                    secondary_btn("ctx-close", "Close", p)
                        .on_press(|st: &mut AppState| emit(st, FleetMsg::CloseContextMenu)),
                ),
        )
        .child(divider(p.border_subtle))
        .child(
            menu_item("ctx-open", "Open", p).on_press(move |st: &mut AppState| {
                emit(
                    st,
                    FleetMsg::OpenServer {
                        server_id: id,
                        tab: ServerTab::Overview,
                    },
                )
            }),
        )
        .child(
            menu_item("ctx-ssh", "SSH as root", p)
                .on_press(move |st: &mut AppState| emit(st, FleetMsg::OpenSsh(id))),
        )
        .child(
            menu_item("ctx-console", "Open console", p)
                .on_press(move |st: &mut AppState| emit(st, FleetMsg::OpenConsole(id))),
        );

    if let Some(ip_str) = ip {
        let label = format!("Copy IP ({ip_str})");
        menu = menu.child(
            menu_item("ctx-copy-ip", label, p)
                .on_press(move |st: &mut AppState| emit(st, FleetMsg::CopyIp(ip_str.clone()))),
        );
    }

    menu = menu
        .child(
            menu_item("ctx-copy-link", "Copy bldesk-rune:// link", p).on_press(
                move |st: &mut AppState| {
                    emit(
                        st,
                        FleetMsg::CopyDeepLink {
                            server_id: id,
                            console: false,
                        },
                    )
                },
            ),
        )
        .child(
            menu_item("ctx-copy-console-link", "Copy console link", p).on_press(
                move |st: &mut AppState| {
                    emit(
                        st,
                        FleetMsg::CopyDeepLink {
                            server_id: id,
                            console: true,
                        },
                    )
                },
            ),
        )
        .child(
            menu_item("ctx-backup", "Backup…", p).on_press(move |st: &mut AppState| {
                emit(st, FleetMsg::RequestBackup { server_id: id })
            }),
        )
        .child(
            menu_item("ctx-tags", "Edit local tags…", p).on_press(move |st: &mut AppState| {
                emit(
                    st,
                    FleetMsg::OpenTagEditor {
                        server_id: id,
                        tag: None,
                    },
                )
            }),
        );

    if is_running {
        menu = menu
            .child(
                menu_item("ctx-reboot", "Reboot…", p).on_press(move |st: &mut AppState| {
                    emit(
                        st,
                        FleetMsg::RequestPowerAction {
                            server_id: id,
                            action_type: "reboot",
                        },
                    )
                }),
            )
            .child(
                menu_item("ctx-shutdown", "Shutdown…", p).on_press(move |st: &mut AppState| {
                    emit(
                        st,
                        FleetMsg::RequestPowerAction {
                            server_id: id,
                            action_type: "shutdown",
                        },
                    )
                }),
            )
            .child(menu_item("ctx-power-off", "Power off…", p).on_press(
                move |st: &mut AppState| {
                    emit(
                        st,
                        FleetMsg::RequestPowerAction {
                            server_id: id,
                            action_type: "power_off",
                        },
                    )
                },
            ))
            .child(menu_item("ctx-power-cycle", "Power cycle…", p).on_press(
                move |st: &mut AppState| {
                    emit(
                        st,
                        FleetMsg::RequestPowerAction {
                            server_id: id,
                            action_type: "power_cycle",
                        },
                    )
                },
            ));
    } else {
        menu = menu.child(menu_item("ctx-power-on", "Power on…", p).on_press(
            move |st: &mut AppState| {
                emit(
                    st,
                    FleetMsg::RequestPowerAction {
                        server_id: id,
                        action_type: "power_on",
                    },
                )
            },
        ));
    }

    row().w_full().justify_end().child(menu)
}

fn menu_item(key: &'static str, label: impl Into<String>, p: &ThemePalette) -> El {
    let label_str = label.into();
    el().key(key)
        .role("menuitem")
        .label(label_str.clone())
        .focusable(true)
        .press_on_return()
        .cursor(Cursor::Pointer)
        .w_full()
        .px(8.0)
        .py(5.0)
        .radius(radius::SM)
        .hover_fill(p.hover)
        .press_fill(p.press)
        .child(text(label_str).font(type_::LABEL).color(p.text))
}
