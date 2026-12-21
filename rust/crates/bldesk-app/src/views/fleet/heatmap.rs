//! Fleet Heatmap (`FleetHeatmap.tsx`) and Threshold Alert Marker (`ThresholdAlertMarker.tsx`).

use std::collections::BTreeMap;

use bldesk_core::fleet::{
    FleetMetricResult, HeatmapCell, HeatmapCellState, HeatmapMetric, HeatmapRow, HeatmapServer,
    HeatmapSort, MEMORY_GRAPH_KB, SampleSetAverage, SampleSetLike, ThresholdAlert, alert_summary,
    build_heatmap_rows, describe_raised_alert, describe_status, format_rate, raised_alerts,
    sort_heatmap_rows,
};
use rune::tok::{radius, type_};
use rune::{Color, Cursor, Cx, El, ScrollSpec, TextStyle, col, el, row, text};

use super::{FleetMsg, current_unix_ms, divider, emit, server_effective_status, status_colors};
use crate::state::{AppIntent, AppState, ServerTab};
use crate::theme::{
    ThemePalette, badge, card, empty_state, help_link_btn, primary_btn, secondary_btn, status_dot,
};

const COLUMNS: &[(HeatmapMetric, &str, bool)] = &[
    (HeatmapMetric::Cpu, "CPU", true),
    (HeatmapMetric::Ram, "RAM", true),
    (HeatmapMetric::Disk, "Disk", true),
    (HeatmapMetric::NetIn, "Net in", false),
    (HeatmapMetric::NetOut, "Net out", false),
    (HeatmapMetric::IoRead, "IO read", false),
    (HeatmapMetric::IoWrite, "IO write", false),
];

/// Persistent UI state for the Fleet Heatmap view.
pub struct HeatmapState {
    pub sort: HeatmapSort,
    pub ascending: bool,
    /// Server whose threshold alert bell popup is currently expanded.
    pub open_alert_server_id: Option<i64>,
}

impl Default for HeatmapState {
    fn default() -> Self {
        Self {
            sort: HeatmapSort::Name,
            ascending: true,
            open_alert_server_id: None,
        }
    }
}

pub(super) fn handle_msg(s: &mut AppState, msg: FleetMsg, intents: &mut Vec<AppIntent>) {
    match msg {
        FleetMsg::SortHeatmap(next) => {
            if s.fleet_ui.heatmap.sort == next {
                s.fleet_ui.heatmap.ascending = !s.fleet_ui.heatmap.ascending;
            } else {
                s.fleet_ui.heatmap.sort = next;
                s.fleet_ui.heatmap.ascending = true;
            }
        }
        FleetMsg::ToggleAlertPopup(server_id) => {
            if s.fleet_ui.heatmap.open_alert_server_id == Some(server_id) {
                s.fleet_ui.heatmap.open_alert_server_id = None;
            } else {
                s.fleet_ui.heatmap.open_alert_server_id = Some(server_id);
            }
        }
        FleetMsg::CloseAlertPopup => {
            s.fleet_ui.heatmap.open_alert_server_id = None;
        }
        FleetMsg::RefreshHeatmap => {
            intents.push(AppIntent::RefreshFleet);
        }
        _ => {}
    }
}

/// Converts `FleetData` into sorted `HeatmapRow`s via `bldesk_core::fleet::heatmap`.
pub fn sorted_rows(s: &AppState, now_ms: i64) -> Vec<HeatmapRow> {
    let servers: Vec<HeatmapServer> = s
        .fleet
        .servers
        .iter()
        .map(|srv| HeatmapServer {
            id: srv.id,
            name: Some(srv.name.clone()),
            status: server_effective_status(srv, &s.fleet, now_ms).to_owned(),
            region_slug: Some(srv.region.slug.clone()),
            region_name: Some(srv.region.name.clone()),
            vcpus: srv.vcpus.max(0) as u64,
            memory_mb: srv.memory.max(0) as u64,
            disk_gb: srv.disk.max(0) as u64,
        })
        .collect();

    let mut samples: BTreeMap<i64, FleetMetricResult> = BTreeMap::new();
    for (&id, ss) in &s.fleet.latest_sample_sets {
        samples.insert(
            id,
            FleetMetricResult {
                sample: Some(SampleSetLike {
                    period_end: ss.period.end.clone(),
                    average: SampleSetAverage {
                        cpu_usage_percent: ss.average.cpu_usage_percent,
                        memory_usage_bytes: ss.average.memory_usage_bytes,
                        storage_usage_megabytes: ss.average.storage_usage_megabytes,
                        network_incoming_kbps: ss.average.network_incoming_kbps,
                        network_outgoing_kbps: ss.average.network_outgoing_kbps,
                        storage_read_kbps: ss.average.storage_read_kbps,
                        storage_write_kbps: ss.average.storage_write_kbps,
                    },
                }),
                error: None,
            },
        );
    }
    let rows = build_heatmap_rows(&servers, &samples, now_ms);
    sort_heatmap_rows(&rows, s.fleet_ui.heatmap.sort, s.fleet_ui.heatmap.ascending)
}

fn bucket_colors(bucket: u8, p: &ThemePalette) -> (Color, Color) {
    if p.dark {
        match bucket {
            0 => (p.text_muted, p.surface_alt),
            1 => (
                Color::srgb_u8(0xe0, 0xf2, 0xfe),
                Color::srgb_u8(0x0c, 0x4a, 0x6e).alpha(0.55),
            ),
            2 => (
                Color::srgb_u8(0xfe, 0xf3, 0xc7),
                Color::srgb_u8(0xb4, 0x53, 0x09).alpha(0.50),
            ),
            3 => (
                Color::srgb_u8(0xff, 0xed, 0xd5),
                Color::srgb_u8(0xc2, 0x41, 0x0c).alpha(0.60),
            ),
            _ => (Color::WHITE, Color::srgb_u8(0xe1, 0x1d, 0x48).alpha(0.75)),
        }
    } else {
        match bucket {
            0 => (p.text_muted, Color::srgb_u8(0xf1, 0xf3, 0xf5)),
            1 => (
                Color::srgb_u8(0x0c, 0x4a, 0x6e),
                Color::srgb_u8(0x0e, 0xa5, 0xe9).alpha(0.18),
            ),
            2 => (
                Color::srgb_u8(0x78, 0x35, 0x0f),
                Color::srgb_u8(0xfb, 0xbf, 0x24).alpha(0.42),
            ),
            3 => (
                Color::srgb_u8(0x7c, 0x2d, 0x12),
                Color::srgb_u8(0xf9, 0x73, 0x16).alpha(0.50),
            ),
            _ => (Color::WHITE, Color::srgb_u8(0xe1, 0x1d, 0x48).alpha(0.85)),
        }
    }
}

fn core_alerts_for(s: &AppState, server_id: i64) -> Option<Vec<ThresholdAlert>> {
    s.fleet.server_threshold_alerts.get(&server_id).map(|list| {
        list.iter()
            .map(|a| ThresholdAlert {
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
            .collect()
    })
}

/// Fleet Heatmap view (`FleetHeatmap.tsx`).
pub fn view(s: &AppState, _cx: &mut Cx<AppState>) -> El {
    let p = ThemePalette::for_mode(s.dark);
    let now_ms = current_unix_ms();
    let rows = sorted_rows(s, now_ms);

    let mut page = col()
        .key("fleet-heatmap-view")
        .w_full()
        .h_full()
        .scroll(ScrollSpec::default())
        .padding(18.0)
        .gap(12.0)
        .fill(p.bg);

    // Header
    let updated_label = match s.fleet.last_refresh_unix {
        Some(ts) => format!("Updated at unix {ts}"),
        None => "Updated not yet".to_owned(),
    };
    page = page.child(
        row()
            .key("heatmap-header")
            .w_full()
            .gap(12.0)
            .center_y()
            .justify_between()
            .child(
                col()
                    .gap(2.0)
                    .shrink()
                    .child(
                        text("Fleet Heatmap")
                            .role("heading")
                            .level(1)
                            .font(type_::TITLE)
                            .color(p.text),
                    )
                    .child(
                        text("Live utilisation: CPU, RAM and disk against each server's own capacity; network and IO rates against the busiest server in the fleet right now.")
                            .font(type_::LABEL)
                            .color(p.text_muted)
                            .wrap(),
                    ),
            )
            .child(
                row()
                    .gap(8.0)
                    .center_y()
                    .child(text(updated_label).font(type_::LABEL).color(p.text_muted))
                    .child(
                        secondary_btn("heatmap-refresh", "Refresh", &p)
                            .on_press(|st: &mut AppState| emit(st, FleetMsg::RefreshHeatmap)),
                    )
                    .child(help_link_btn("heatmap-help", "heatmap", &p).on_press(
                        |st: &mut AppState| {
                            st.fleet_ui
                                .pending_intents
                                .push(AppIntent::OpenHelp("heatmap".to_owned()));
                        },
                    )),
            ),
    );

    if rows.is_empty() {
        return page.child(empty_state(
            "No servers to display.",
            "Add a server or refresh your fleet to view live utilisation.",
            &p,
        ));
    }

    // Table
    let mut table = col()
        .key("heatmap-table")
        .w_full()
        .radius(radius::MD)
        .fill(p.surface)
        .border(1.0, p.border);

    let mut header = row()
        .key("heatmap-table-head")
        .w_full()
        .px(10.0)
        .py(8.0)
        .gap(6.0)
        .fill(p.surface_alt)
        .child(sort_header(
            "hm-sort-name",
            "Server",
            HeatmapSort::Name,
            168.0,
            s,
            &p,
        ))
        .child(sort_header(
            "hm-sort-region",
            "Region",
            HeatmapSort::Region,
            56.0,
            s,
            &p,
        ));
    for (metric, label, _) in COLUMNS {
        header = header.child(sort_header(
            format!("hm-sort-{label}"),
            label,
            HeatmapSort::Metric(*metric),
            0.0,
            s,
            &p,
        ));
    }
    table = table.child(header).child(divider(p.border));

    for hm_row in &rows {
        let id = hm_row.server.id;
        let status = describe_status(Some(&hm_row.server.status));
        let (dot_fg, _) = status_colors(status.tone, &p);
        let has_alert = s.fleet.has_threshold_alert(id);
        let raised = core_alerts_for(s, id).map(|a| raised_alerts(&a));
        let bell_summary = alert_summary(raised.as_deref());

        let server_btn = row()
            .min_w(0.0)
            .shrink()
            .gap(6.0)
            .center_y()
            .cursor(Cursor::Pointer)
            .on_press(move |st: &mut AppState| {
                emit(
                    st,
                    FleetMsg::OpenServer {
                        server_id: id,
                        tab: ServerTab::Usage,
                    },
                )
            })
            .child(status_dot(dot_fg, 8.0))
            .child(
                text(hm_row.name.clone())
                    .font(type_::LABEL)
                    .color(p.text)
                    .shrink()
                    .truncate()
                    .help(hm_row.name.clone()),
            )
            .child(
                text(status.label.clone())
                    .font(TextStyle::new(10.0, 400.0))
                    .color(p.text_dim),
            );

        let mut server_cell = row()
            .w(168.0)
            .shrink()
            .gap(6.0)
            .center_y()
            .child(server_btn);
        if has_alert {
            server_cell = server_cell.child(
                el().key(format!("hm-alert-bell-{id}"))
                    .role("button")
                    .label(format!("{}: {bell_summary}", hm_row.name))
                    .help(bell_summary)
                    .focusable(true)
                    .press_on_return()
                    .cursor(Cursor::Pointer)
                    .size(22.0, 22.0)
                    .radius(11.0)
                    .fill(p.danger_soft)
                    .border(1.0, p.danger.alpha(0.45))
                    .hover_fill(p.danger.alpha(0.25))
                    .center()
                    .on_press(move |st: &mut AppState| emit(st, FleetMsg::ToggleAlertPopup(id)))
                    .child(text("!").font(TextStyle::new(12.0, 700.0)).color(p.danger)),
            );
        }

        let first_state = hm_row.cells.cpu.state;
        let all_same_span = matches!(
            first_state,
            HeatmapCellState::Off
                | HeatmapCellState::Error
                | HeatmapCellState::NoSample
                | HeatmapCellState::Pending
                | HeatmapCellState::CapacityUnknown
        ) && COLUMNS
            .iter()
            .all(|(m, _, _)| hm_row.cells.get(*m).state == first_state);

        let mut r = row()
            .key(format!("hm-row-{id}"))
            .w_full()
            .px(10.0)
            .py(8.0)
            .gap(6.0)
            .center_y()
            .hover_fill(p.hover)
            .cursor(Cursor::Pointer)
            .on_press(move |st: &mut AppState| {
                emit(
                    st,
                    FleetMsg::OpenServer {
                        server_id: id,
                        tab: ServerTab::Usage,
                    },
                )
            })
            .child(server_cell)
            .child(
                text(hm_row.region.clone())
                    .w(56.0)
                    .font(type_::LABEL)
                    .color(p.text_muted),
            );

        if all_same_span {
            let span_msg = match first_state {
                HeatmapCellState::Off => format!(
                    "{} — no metrics while the server is not running",
                    hm_row.cells.cpu.tooltip
                ),
                HeatmapCellState::Error => {
                    format!("Metrics request failed: {}", hm_row.cells.cpu.tooltip)
                }
                HeatmapCellState::NoSample => {
                    "No samples yet — BinaryLane publishes the first one a few minutes after boot"
                        .to_owned()
                }
                HeatmapCellState::Pending => "Loading…".to_owned(),
                HeatmapCellState::CapacityUnknown => "Capacity unknown for this server".to_owned(),
                _ => String::new(),
            };
            r = r.child(el().grow(1.0).px(8.0).py(6.0).child(
                text(span_msg).font(type_::LABEL).color(
                    if first_state == HeatmapCellState::Error {
                        p.danger
                    } else {
                        p.text_dim
                    },
                ),
            ));
        } else {
            for (metric, _, is_ratio) in COLUMNS {
                r = r.child(metric_cell(hm_row.cells.get(*metric), *is_ratio, &p));
            }
        }
        table = table.child(r).child(divider(p.border_subtle));
    }
    page = page.child(table);

    // Inline Threshold Alert Popup (`ThresholdAlertMarker`)
    if let Some(alert_id) = s.fleet_ui.heatmap.open_alert_server_id
        && let Some(srv) = s.fleet.server(alert_id)
    {
        page = page.child(view_alert_popup(srv.id, &srv.name, s, &p));
    }

    // Legend (two compact rows so copy never clips at the right edge)
    let mut swatches = row().gap(6.0).center_y().child(
        text("Under 50%")
            .font(TextStyle::new(11.0, 400.0))
            .color(p.text_muted),
    );
    for bucket in 0..=4u8 {
        let (_, bg) = bucket_colors(bucket, &p);
        swatches = swatches.child(
            el().size(28.0, 14.0)
                .radius(3.0)
                .fill(bg)
                .border(1.0, p.border_subtle),
        );
    }
    swatches = swatches.child(
        text("95%+")
            .font(TextStyle::new(11.0, 400.0))
            .color(p.text_muted),
    );

    let legend = col()
        .key("heatmap-legend")
        .w_full()
        .gap(4.0)
        .child(swatches)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(
                    text("Rate colours are relative to the fleet's current maximum, once it is above about 40 Mbit/s of network or 10 MB/s of disk; below that a quiet fleet stays neutral.")
                        .font(TextStyle::new(11.0, 400.0))
                        .color(p.text_muted)
                        .grow(1.0)
                        .shrink()
                        .wrap(),
                )
                .child(
                    el().key("heatmap-mem-kb")
                        .role("button")
                        .label("Memory reporting help")
                        .focusable(true)
                        .cursor(Cursor::Pointer)
                        .shrink()
                        .on_press(|st: &mut AppState| {
                            st.fleet_ui
                                .pending_intents
                                .push(AppIntent::OpenExternalUrl(MEMORY_GRAPH_KB.to_owned()));
                        })
                        .child(
                            text("Memory reporting help")
                                .font(TextStyle::new(11.0, 500.0))
                                .color(p.accent),
                        ),
                ),
        );
    page = page.child(legend);

    page
}

fn sort_header(
    key: impl Into<String>,
    label: &str,
    sort_key: HeatmapSort,
    width: f32,
    s: &AppState,
    p: &ThemePalette,
) -> El {
    let active = s.fleet_ui.heatmap.sort == sort_key;
    let arrow = if active {
        if s.fleet_ui.heatmap.ascending {
            " ↑"
        } else {
            " ↓"
        }
    } else {
        ""
    };
    let mut node = el()
        .key(key.into())
        .role("button")
        .label(format!("Sort by {label}"))
        .focusable(true)
        .press_on_return()
        .cursor(Cursor::Pointer)
        .on_press(move |st: &mut AppState| emit(st, FleetMsg::SortHeatmap(sort_key)))
        .child(
            text(format!("{}{arrow}", label.to_ascii_uppercase()))
                .font(TextStyle::new(10.0, 600.0))
                .color(if active { p.accent } else { p.text_muted }),
        );
    if width > 0.0 {
        node = node.w(width).shrink();
    } else {
        node = node.grow(1.0).shrink().center();
    }
    node
}

fn metric_cell(cell: &HeatmapCell, is_ratio: bool, p: &ThemePalette) -> El {
    match cell.state {
        HeatmapCellState::Off
        | HeatmapCellState::Error
        | HeatmapCellState::NotReported
        | HeatmapCellState::NoSample
        | HeatmapCellState::Pending
        | HeatmapCellState::CapacityUnknown => {
            let txt = match cell.state {
                HeatmapCellState::Off => "Off",
                HeatmapCellState::Error => "Error",
                HeatmapCellState::NotReported => "Not reported",
                HeatmapCellState::NoSample => "No samples",
                HeatmapCellState::Pending => "…",
                HeatmapCellState::CapacityUnknown => "Unknown",
                _ => "—",
            };
            el().grow(1.0)
                .shrink()
                .py(6.0)
                .center()
                .help(cell.tooltip.clone())
                .child(text(txt).font(TextStyle::new(11.0, 400.0)).color(
                    if cell.state == HeatmapCellState::Error {
                        p.danger
                    } else {
                        p.text_dim
                    },
                ))
        }
        HeatmapCellState::Ok | HeatmapCellState::Stale => {
            let bucket = cell.bucket.unwrap_or(0);
            let (fg, bg) = bucket_colors(bucket, p);
            let value = if is_ratio {
                format!("{}%", (cell.ratio.unwrap_or(0.0) * 100.0).round() as i64)
            } else {
                format_rate(cell.raw.unwrap_or(0.0))
            };
            let stale = cell.state == HeatmapCellState::Stale;
            let mut inner = col()
                .grow(1.0)
                .shrink()
                .py(6.0)
                .px(4.0)
                .radius(radius::SM)
                .fill(bg)
                .center()
                .help(cell.tooltip.clone())
                .child(text(value).font(type_::LABEL).color(fg));
            if stale {
                inner = inner
                    .opacity(0.6)
                    .child(text("stale").font(TextStyle::new(9.5, 400.0)).color(fg));
            }
            inner
        }
    }
}

fn view_alert_popup(server_id: i64, server_name: &str, s: &AppState, p: &ThemePalette) -> El {
    let alerts_opt = core_alerts_for(s, server_id);
    let raised = alerts_opt.as_ref().map(|a| raised_alerts(a));

    let mut popup = card(p)
        .key(format!("hm-alert-popup-{server_id}"))
        .w(360.0)
        .gap(8.0)
        .border(1.0, p.danger.alpha(0.55))
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .child(
                    col()
                        .gap(1.0)
                        .child(
                            text("Threshold alert")
                                .font(TextStyle::new(13.5, 700.0))
                                .color(p.danger),
                        )
                        .child(
                            text(server_name.to_owned())
                                .font(type_::LABEL)
                                .color(p.text_muted),
                        ),
                )
                .child(
                    secondary_btn("hm-alert-close", "Close", p)
                        .on_press(|st: &mut AppState| emit(st, FleetMsg::CloseAlertPopup)),
                ),
        );

    match raised {
        None => {
            popup = popup.child(
                text("BinaryLane reports a threshold alert on this server. Loading its alert details…")
                    .font(type_::BODY)
                    .color(p.text_muted)
                    .wrap(),
            );
        }
        Some(list) if list.is_empty() => {
            popup = popup.child(
                text("BinaryLane reports a threshold alert on this server, but none of its enabled alerts is at its threshold in the latest reading. Its alert settings show each rule.")
                    .font(type_::BODY)
                    .color(p.text)
                    .wrap(),
            );
        }
        Some(list) => {
            for alert in list {
                let mut item = col()
                    .w_full()
                    .px(8.0)
                    .py(6.0)
                    .radius(radius::SM)
                    .fill(p.danger_soft)
                    .child(
                        text(describe_raised_alert(&alert))
                            .font(type_::LABEL)
                            .color(p.danger),
                    );
                if let Some(lr) = alert.last_raised {
                    item = item.child(
                        text(format!("Last raised {lr}"))
                            .font(TextStyle::new(10.5, 400.0))
                            .color(p.text_muted),
                    );
                }
                popup = popup.child(item);
            }
        }
    }

    popup
        .child(
            text("BinaryLane lists the server; BLDesk compares the latest reading with each enabled threshold to show which alert.")
                .font(TextStyle::new(10.5, 400.0))
                .color(p.text_muted)
                .wrap(),
        )
        .child(
            row()
                .w_full()
                .justify_between()
                .child(badge("Alert", p.danger, p.danger_soft))
                .child(
                    primary_btn("hm-alert-open-settings", "Open alert settings", p).on_press(
                        move |st: &mut AppState| {
                            emit(st, FleetMsg::CloseAlertPopup);
                            emit(
                                st,
                                FleetMsg::OpenServer {
                                    server_id,
                                    tab: ServerTab::Settings,
                                },
                            );
                        },
                    ),
                ),
        )
}
