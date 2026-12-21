//! Server Detail: Usage & Metrics sub-tab (`ServerUsage.tsx`).
//!
//! Includes a **custom multi-axis Activity Overview chart** built natively on
//! `rune::canvas` / `rune::Shape` (workaround for single-Y-axis `rune_kit::LineChart`!):
//! normalized 0–100% plot with dual left/right scale labels and exact multi-unit hover
//! tooltip showing CPU %, Memory GB, Disk I/O MB/s, and Network KB/s simultaneously!
//! Below it: individual per-unit `rune_kit::LineChart` cards + Avg/Max/Current tables.

use bldesk_core::api::schema::{SampleSet, Server};
use rune::tok::{Family, TextStyle, radius, type_};
use rune::{Color, Cursor, Cx, El, LineCap, Shape, canvas, col, el, row, text};
use rune_kit::LineChart;

fn mono_style() -> TextStyle {
    TextStyle::new(11.5, 400.0).family(Family::SystemMono)
}

fn to_f32(vals: &[f64]) -> Vec<f32> {
    vals.iter().map(|&v| v as f32).collect()
}

use crate::state::{AppIntent, AppState};
use crate::theme::{ThemePalette, card, font};

/// Time window selector matching `ServerUsage.tsx`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum UsageWindow {
    #[default]
    Day,
    Week,
    Month,
    Year,
}

impl UsageWindow {
    pub const ALL: &'static [UsageWindow] = &[Self::Day, Self::Week, Self::Month, Self::Year];

    pub fn index(self) -> usize {
        match self {
            Self::Day => 0,
            Self::Week => 1,
            Self::Month => 2,
            Self::Year => 3,
        }
    }

    pub fn from_index(i: usize) -> Self {
        match i {
            1 => Self::Week,
            2 => Self::Month,
            3 => Self::Year,
            _ => Self::Day,
        }
    }

    pub fn range_key(self) -> &'static str {
        match self {
            Self::Day => "day",
            Self::Week => "week",
            Self::Month => "month",
            Self::Year => "year",
        }
    }

    pub fn granularity(self) -> &'static str {
        match self {
            Self::Day => "5 minute average",
            Self::Week => "30 minute average",
            Self::Month => "4 hour average",
            Self::Year => "24 hour average",
        }
    }
}

#[derive(Clone, Debug)]
struct SeriesStats {
    avg: f64,
    max: f64,
    cur: f64,
}

fn calc_stats(vals: &[f64]) -> SeriesStats {
    if vals.is_empty() {
        return SeriesStats {
            avg: 0.0,
            max: 0.0,
            cur: 0.0,
        };
    }
    let sum: f64 = vals.iter().sum();
    let max = vals.iter().copied().fold(0.0_f64, f64::max);
    let cur = *vals.last().unwrap_or(&0.0);
    SeriesStats {
        avg: sum / vals.len() as f64,
        max,
        cur,
    }
}

fn fmt_pct(v: f64) -> String {
    format!("{v:.1}%")
}

fn fmt_gb(v: f64) -> String {
    format!("{v:.2} GB")
}

fn fmt_rate(v: f64) -> String {
    if v >= 1024.0 {
        format!("{:.2} MBps", v / 1024.0)
    } else {
        format!("{v:.2} KBps")
    }
}

fn fmt_rps(v: f64) -> String {
    format!("{:.0} rps", v.round())
}

/// Extracted per-unit series for both the custom multi-axis overview and individual `LineChart` cards.
struct UsageSeries {
    labels: Vec<String>,
    cpu: Vec<f64>,
    cpu_cores: Vec<Vec<f64>>,
    mem_gb: Vec<f64>,
    #[allow(dead_code)]
    disk_used_gb: Vec<f64>,
    disk_io_kbps: Vec<f64>,
    disk_read_kbps: Vec<f64>,
    disk_write_kbps: Vec<f64>,
    disk_read_iops: Vec<f64>,
    disk_write_iops: Vec<f64>,
    net_io_kbps: Vec<f64>,
    net_in_kbps: Vec<f64>,
    net_out_kbps: Vec<f64>,
    memory_unavailable: bool,
}

fn extract_series(samples: &[SampleSet]) -> UsageSeries {
    let mut labels = Vec::with_capacity(samples.len());
    let mut cpu = Vec::with_capacity(samples.len());
    let mut cpu_cores: Vec<Vec<f64>> = Vec::new();
    let mut mem_gb = Vec::with_capacity(samples.len());
    let mut disk_used_gb = Vec::with_capacity(samples.len());
    let mut disk_io_kbps = Vec::with_capacity(samples.len());
    let mut disk_read_kbps = Vec::with_capacity(samples.len());
    let mut disk_write_kbps = Vec::with_capacity(samples.len());
    let mut disk_read_iops = Vec::with_capacity(samples.len());
    let mut disk_write_iops = Vec::with_capacity(samples.len());
    let mut net_io_kbps = Vec::with_capacity(samples.len());
    let mut net_in_kbps = Vec::with_capacity(samples.len());
    let mut net_out_kbps = Vec::with_capacity(samples.len());
    let mut any_mem = false;

    for (i, ss) in samples.iter().enumerate() {
        let lbl = ss
            .period
            .start
            .get(11..16)
            .map(str::to_owned)
            .unwrap_or_else(|| format!("T{i}"));
        labels.push(lbl);
        cpu.push(ss.average.cpu_usage_percent);
        for (ci, &cv) in ss.average.cpu_usage_detailed.iter().enumerate() {
            if cpu_cores.len() <= ci {
                cpu_cores.resize(ci + 1, Vec::new());
            }
            cpu_cores[ci].push(cv);
        }
        let m = ss.average.memory_usage_bytes / (1024.0 * 1024.0 * 1024.0);
        if m > 0.0 {
            any_mem = true;
        }
        mem_gb.push(m);
        disk_used_gb.push(ss.average.storage_usage_megabytes / 1024.0);
        let r = ss.average.storage_read_kbps;
        let w = ss.average.storage_write_kbps;
        disk_read_kbps.push(r);
        disk_write_kbps.push(w);
        disk_io_kbps.push(r + w);
        disk_read_iops.push(ss.average.storage_read_requests_per_second);
        disk_write_iops.push(ss.average.storage_write_requests_per_second);
        let ni = ss.average.network_incoming_kbps;
        let no = ss.average.network_outgoing_kbps;
        net_in_kbps.push(ni);
        net_out_kbps.push(no);
        net_io_kbps.push(ni + no);
    }

    let memory_unavailable = !samples.is_empty() && !any_mem;
    UsageSeries {
        labels,
        cpu,
        cpu_cores,
        mem_gb,
        disk_used_gb,
        disk_io_kbps,
        disk_read_kbps,
        disk_write_kbps,
        disk_read_iops,
        disk_write_iops,
        net_io_kbps,
        net_in_kbps,
        net_out_kbps,
        memory_unavailable,
    }
}

/// Custom multi-axis Activity Overview chart rendered directly on `rune::canvas` / `Shape`!
///
/// Plots CPU (%), Memory (GB), Disk I/O (KBps/MBps), and Network (KBps/MBps) on a shared
/// normalized 0–100% plot frame with dual left/right scale labels and a live hover tooltip
/// showing every unit simultaneously.
fn multi_axis_activity_overview(
    series: &UsageSeries,
    hover_idx: Option<usize>,
    p: &ThemePalette,
) -> El {
    let n = series.labels.len();
    let cpu_color = Color::srgb_u8(0x48, 0xbb, 0x78);
    let mem_color = Color::srgb_u8(0xec, 0xc9, 0x4b);
    let disk_color = Color::srgb_u8(0xf5, 0x65, 0x65);
    let net_color = Color::srgb_u8(0xed, 0x89, 0x36);

    let cpu_max = 100.0_f64;
    let mem_max = series
        .mem_gb
        .iter()
        .copied()
        .fold(0.0_f64, f64::max)
        .max(1.0)
        * 1.15;
    let disk_max = series
        .disk_io_kbps
        .iter()
        .copied()
        .fold(0.0_f64, f64::max)
        .max(1.0)
        * 1.15;
    let net_max = series
        .net_io_kbps
        .iter()
        .copied()
        .fold(0.0_f64, f64::max)
        .max(1.0)
        * 1.15;

    let cpu_vals = series.cpu.clone();
    let mem_vals = series.mem_gb.clone();
    let disk_vals = series.disk_io_kbps.clone();
    let net_vals = series.net_io_kbps.clone();
    let show_mem = !series.memory_unavailable;
    let grid_color = p.border;
    let guide_color = p.text_muted;

    const PLOT_W: f32 = 760.0;
    const PLOT_H: f32 = 180.0;
    let pad_top = 12.0_f32;
    let pad_bot = 12.0_f32;
    let plot_h = (PLOT_H - pad_top - pad_bot).max(20.0);

    let mut sh = Shape::new();
    // Horizontal normalized gridlines at 0%, 25%, 50%, 75%, 100%
    for i in 0..=4 {
        let y = pad_top + plot_h * (i as f32 / 4.0);
        sh = sh.line(
            [0.0, y],
            [PLOT_W, y],
            1.0,
            LineCap::Butt,
            grid_color.alpha(0.55),
        );
    }

    let draw_series = |mut s: Shape, vals: &[f64], max_v: f64, color: Color| -> Shape {
        if vals.is_empty() {
            return s;
        }
        if vals.len() == 1 {
            let norm = (vals[0] / max_v).clamp(0.0, 1.0) as f32;
            let y = pad_top + plot_h * (1.0 - norm);
            return s.line([0.0, y], [PLOT_W, y], 2.0, LineCap::Round, color);
        }
        let step = PLOT_W / (vals.len() - 1) as f32;
        let pts: Vec<[f32; 2]> = vals
            .iter()
            .enumerate()
            .map(|(idx, &val)| {
                let x = idx as f32 * step;
                let norm = (val / max_v).clamp(0.0, 1.0) as f32;
                let y = pad_top + plot_h * (1.0 - norm);
                [x, y]
            })
            .collect();
        s = s.stroke(pts, 2.0, color);
        s
    };

    sh = draw_series(sh, &cpu_vals, cpu_max, cpu_color);
    if show_mem {
        sh = draw_series(sh, &mem_vals, mem_max, mem_color);
    }
    sh = draw_series(sh, &disk_vals, disk_max, disk_color);
    sh = draw_series(sh, &net_vals, net_max, net_color);

    if let Some(hi) = hover_idx
        && !cpu_vals.is_empty()
        && hi < cpu_vals.len()
    {
        let x = if cpu_vals.len() == 1 {
            PLOT_W * 0.5
        } else {
            hi as f32 * (PLOT_W / (cpu_vals.len() - 1) as f32)
        };
        sh = sh.line(
            [x, pad_top],
            [x, pad_top + plot_h],
            1.0,
            LineCap::Butt,
            guide_color,
        );
        let dot = |s: Shape, v: f64, mv: f64, c: Color| {
            let y = pad_top + plot_h * (1.0 - (v / mv).clamp(0.0, 1.0) as f32);
            s.rect([x - 3.0, y - 3.0, 6.0, 6.0], c)
        };
        sh = dot(sh, cpu_vals[hi], cpu_max, cpu_color);
        if show_mem && hi < mem_vals.len() {
            sh = dot(sh, mem_vals[hi], mem_max, mem_color);
        }
        if hi < disk_vals.len() {
            sh = dot(sh, disk_vals[hi], disk_max, disk_color);
        }
        if hi < net_vals.len() {
            sh = dot(sh, net_vals[hi], net_max, net_color);
        }
    }

    let plot_canvas = canvas(sh.view_box(PLOT_W, PLOT_H))
        .key("usage-multi-axis-canvas")
        .label("Activity Overview multi-axis normalized chart")
        .w_full()
        .h(PLOT_H);

    // Interactive sample selector strip (pointer press / focusable for exact readout inspection)
    let hover_cols = n.clamp(1, 24);
    let mut hit_strip = row().w_full().h(PLOT_H).absolute(0.0, 0.0);
    if n > 0 {
        for ci in 0..hover_cols {
            let sample_i = (ci * (n.saturating_sub(1))) / hover_cols.saturating_sub(1).max(1);
            hit_strip =
                hit_strip.child(el().grow(1.0).h_full().on_press(move |app: &mut AppState| {
                    app.detail.usage_hover_overview = Some(sample_i);
                }));
        }
    }

    // Dual left/right scale label columns
    let left_labels = col()
        .w(56.0)
        .h(180.0)
        .justify_between()
        .py(6.0)
        .child(text("100%").font(mono_style()).color(cpu_color))
        .child(text("50%").font(mono_style()).color(cpu_color))
        .child(text("0%").font(mono_style()).color(cpu_color));

    let right_labels = col()
        .w(84.0)
        .h(180.0)
        .justify_between()
        .py(6.0)
        .child(
            col()
                .child(text(fmt_gb(mem_max)).font(mono_style()).color(mem_color))
                .child(text(fmt_rate(net_max)).font(mono_style()).color(net_color)),
        )
        .child(
            col()
                .child(
                    text(fmt_gb(mem_max * 0.5))
                        .font(mono_style())
                        .color(mem_color),
                )
                .child(
                    text(fmt_rate(disk_max * 0.5))
                        .font(mono_style())
                        .color(disk_color),
                ),
        )
        .child(text("0").font(mono_style()).color(p.text_dim));

    // Exact multi-unit hover tooltip readout
    let active_i = hover_idx
        .filter(|&i| i < n)
        .or_else(|| (n > 0).then_some(n - 1));
    let tooltip = if let Some(i) = active_i {
        let ts = &series.labels[i];
        let mem_part = if series.memory_unavailable {
            String::new()
        } else {
            format!("  ·  Mem: {}", fmt_gb(series.mem_gb[i]))
        };
        let disk_mbps = series.disk_io_kbps[i] / 1024.0;
        let prefix = if hover_idx.is_some() {
            "Hover"
        } else {
            "Latest"
        };
        row()
            .key("usage-overview-tooltip")
            .w_full()
            .gap(10.0)
            .px(10.0)
            .py(6.0)
            .radius(radius::SM)
            .fill(p.surface_alt)
            .border(1.0, p.border_subtle)
            .flex_wrap()
            .child(
                text(format!(
                    "{prefix} ({ts})  ·  CPU: {:.1}%{}  ·  Disk I/O: {disk_mbps:.2} MB/s  ·  Net: {}",
                    series.cpu[i],
                    mem_part,
                    fmt_rate(series.net_io_kbps[i])
                ))
                .font(mono_style())
                .color(p.text),
            )
    } else {
        el()
    };

    let legend = row()
        .w_full()
        .gap(16.0)
        .flex_wrap()
        .center()
        .py(4.0)
        .child(legend_item("CPU Usage", cpu_color, p))
        .child(if !series.memory_unavailable {
            legend_item("Memory Usage", mem_color, p)
        } else {
            el()
        })
        .child(legend_item("Network Activity", net_color, p))
        .child(legend_item("Disk Activity", disk_color, p));

    let ov_cpu = calc_stats(&series.cpu);
    let ov_mem = calc_stats(&series.mem_gb);
    let ov_net = calc_stats(&series.net_io_kbps);
    let ov_disk = calc_stats(&series.disk_io_kbps);
    let mut summary_rows = vec![(
        "CPU Usage",
        cpu_color,
        fmt_pct(ov_cpu.avg),
        fmt_pct(ov_cpu.max),
        fmt_pct(ov_cpu.cur),
    )];
    if !series.memory_unavailable {
        summary_rows.push((
            "Memory Usage",
            mem_color,
            fmt_gb(ov_mem.avg),
            fmt_gb(ov_mem.max),
            fmt_gb(ov_mem.cur),
        ));
    }
    summary_rows.push((
        "Network Activity",
        net_color,
        fmt_rate(ov_net.avg),
        fmt_rate(ov_net.max),
        fmt_rate(ov_net.cur),
    ));
    summary_rows.push((
        "Disk Activity",
        disk_color,
        fmt_rate(ov_disk.avg),
        fmt_rate(ov_disk.max),
        fmt_rate(ov_disk.cur),
    ));

    card(p)
        .key("usage-card-overview")
        .gap(12.0)
        .child(
            col()
                .w_full()
                .gap(2.0)
                .child(
                    text("Activity Overview")
                        .font(font::CARD_TITLE)
                        .color(p.text),
                )
                .child(
                    text("5 minute average")
                        .font(font::SMALL)
                        .color(p.text_muted),
                ),
        )
        .child(
            row()
                .w_full()
                .gap(8.0)
                .child(left_labels)
                .child(
                    el().grow(1.0)
                        .h(180.0)
                        .fill(p.surface_alt)
                        .radius(radius::SM)
                        .border(1.0, p.border_subtle)
                        .child(plot_canvas)
                        .child(hit_strip),
                )
                .child(right_labels),
        )
        .child(tooltip)
        .child(legend)
        .child(colored_stat_table(&summary_rows, p))
}

fn legend_item(label: &str, color: Color, p: &ThemePalette) -> El {
    row()
        .gap(5.0)
        .center_y()
        .child(el().size(9.0, 9.0).radius(2.0).fill(color))
        .child(text(label).font(type_::LABEL).color(p.text_muted))
}

fn colored_stat_table(rows: &[(&str, Color, String, String, String)], p: &ThemePalette) -> El {
    let mut t = col().w_full().gap(0.0);
    t = t.child(
        row()
            .w_full()
            .py(6.0)
            .border_sides([0.0, 0.0, 1.0, 0.0], p.border_subtle)
            .child(
                text("Metric")
                    .grow(1.0)
                    .font(font::SMALL)
                    .color(p.text_muted),
            )
            .child(
                row()
                    .w(104.0)
                    .justify_end()
                    .child(text("Average").font(font::SMALL).color(p.text_muted)),
            )
            .child(
                row()
                    .w(104.0)
                    .justify_end()
                    .child(text("Maximum").font(font::SMALL).color(p.text_muted)),
            )
            .child(
                row()
                    .w(104.0)
                    .justify_end()
                    .child(text("Current").font(font::SMALL).color(p.text_muted)),
            ),
    );
    for (name, dot_color, avg, max, cur) in rows {
        t = t.child(
            row()
                .w_full()
                .py(7.0)
                .center_y()
                .border_sides([0.0, 0.0, 1.0, 0.0], p.border_subtle)
                .child(
                    row()
                        .grow(1.0)
                        .gap(8.0)
                        .center_y()
                        .child(el().size(8.0, 8.0).radius(4.0).fill(*dot_color))
                        .child(text(*name).font(font::LABEL).color(p.text)),
                )
                .child(
                    row()
                        .w(104.0)
                        .justify_end()
                        .child(text(avg.clone()).font(mono_style()).color(p.text_muted)),
                )
                .child(
                    row()
                        .w(104.0)
                        .justify_end()
                        .child(text(max.clone()).font(mono_style()).color(p.text_muted)),
                )
                .child(
                    row().w(104.0).justify_end().child(
                        text(cur.clone())
                            .font(TextStyle::new(11.5, 700.0).family(Family::SystemMono))
                            .color(p.text),
                    ),
                ),
        );
    }
    t
}

fn stat_table(rows: &[(&str, String, String, String)], p: &ThemePalette) -> El {
    let mut t = col().w_full().gap(0.0);
    t = t.child(
        row()
            .w_full()
            .py(5.0)
            .border_sides([0.0, 0.0, 1.0, 0.0], p.border_subtle)
            .child(
                text("Metric")
                    .grow(1.0)
                    .font(font::SMALL)
                    .color(p.text_muted),
            )
            .child(
                row()
                    .w(96.0)
                    .justify_end()
                    .child(text("Average").font(font::SMALL).color(p.text_muted)),
            )
            .child(
                row()
                    .w(96.0)
                    .justify_end()
                    .child(text("Maximum").font(font::SMALL).color(p.text_muted)),
            )
            .child(
                row()
                    .w(96.0)
                    .justify_end()
                    .child(text("Current").font(font::SMALL).color(p.text_muted)),
            ),
    );
    for (name, avg, max, cur) in rows {
        t = t.child(
            row()
                .w_full()
                .py(5.0)
                .border_sides([0.0, 0.0, 1.0, 0.0], p.border_subtle)
                .child(text(*name).grow(1.0).font(type_::LABEL).color(p.text))
                .child(
                    row()
                        .w(96.0)
                        .justify_end()
                        .child(text(avg.clone()).font(mono_style()).color(p.text_muted)),
                )
                .child(
                    row()
                        .w(96.0)
                        .justify_end()
                        .child(text(max.clone()).font(mono_style()).color(p.text_muted)),
                )
                .child(
                    row().w(96.0).justify_end().child(
                        text(cur.clone())
                            .font(TextStyle::new(11.5, 700.0).family(Family::SystemMono))
                            .color(p.text),
                    ),
                ),
        );
    }
    t
}

/// Renders the complete Usage sub-tab.
pub fn view_usage(s: &AppState, server: &Server, p: &ThemePalette, _cx: &mut Cx<AppState>) -> El {
    let kit = p.to_kit();
    let srv_id = server.id;
    let window = s.detail.usage_window;

    let samples: Vec<SampleSet> = s
        .fleet
        .sample_sets
        .get(&srv_id)
        .cloned()
        .filter(|v| !v.is_empty())
        .or_else(|| {
            s.fleet
                .latest_sample_sets
                .get(&srv_id)
                .cloned()
                .map(|x| vec![x])
        })
        .unwrap_or_default();

    let series = extract_series(&samples);

    // Header with Day/Week/Month/Year segmented pills matching usage-showcase-dark.png
    let mut range_pills = row().key("usage-window-selector").gap(4.0).center_y();
    for &w in UsageWindow::ALL {
        let active = w == window;
        let label = match w {
            UsageWindow::Day => "Day",
            UsageWindow::Week => "Week",
            UsageWindow::Month => "Month",
            UsageWindow::Year => "Year",
        };
        range_pills = range_pills.child(
            el().key(format!("usage-win-{}", w.range_key()))
                .role("button")
                .label(label)
                .focusable(true)
                .press_on_return()
                .cursor(Cursor::Pointer)
                .px(12.0)
                .py(6.0)
                .radius(6.0)
                .fill(if active { p.brand_blue } else { p.surface })
                .border(1.0, if active { p.brand_blue } else { p.border })
                .hover_fill(if active { p.brand_blue_hover } else { p.hover })
                .on_press(move |app: &mut AppState| {
                    app.detail.usage_window = w;
                    app.detail.usage_hover_overview = None;
                    app.detail.usage_hover_cpu = None;
                    app.detail.usage_hover_ram = None;
                    app.detail.usage_hover_net = None;
                    app.detail.usage_hover_disk = None;
                    app.detail.push_intent(AppIntent::LoadSampleSets {
                        server_id: srv_id,
                        range_key: w.range_key().to_owned(),
                    });
                })
                .child(
                    text(label)
                        .font(TextStyle::new(12.0, if active { 600.0 } else { 500.0 }))
                        .color(if active { Color::WHITE } else { p.text_muted }),
                ),
        );
    }

    let header = row()
        .w_full()
        .gap(12.0)
        .center_y()
        .justify_between()
        .flex_wrap()
        .child(range_pills)
        .child(
            text(window.granularity())
                .font(font::SMALL)
                .color(p.text_muted),
        );

    // Pooled / Server Data Transfer progress bar
    let transfer_card = if let Some(du) = s.fleet.data_usage.get(&srv_id) {
        let used = du.current_transfer_usage_gigabytes.max(0.0);
        let limit = (du.transfer_gigabytes.max(1)) as f64;
        let pct = (used / limit).clamp(0.0, 1.0);
        let bar_color = if pct >= 0.9 {
            p.danger
        } else if pct >= 0.75 {
            p.warning
        } else {
            p.accent
        };
        card(p)
            .child(
                row()
                    .w_full()
                    .justify_between()
                    .center_y()
                    .child(text("Data Transfer Usage").font(type_::LABEL).color(p.text))
                    .child(
                        text(format!(
                            "{used:.1} GB / {} GB ({:.0}%)",
                            du.transfer_gigabytes,
                            pct * 100.0
                        ))
                        .font(mono_style())
                        .color(p.text_muted),
                    ),
            )
            .child(
                el().w_full()
                    .h(10.0)
                    .radius(5.0)
                    .fill(p.surface_alt)
                    .border(1.0, p.border_subtle)
                    .child(el().w_frac(pct as f32).h_full().radius(4.0).fill(bar_color)),
            )
            .child(
                text(format!("Billing period ends {}", du.transfer_period_end))
                    .font(type_::LABEL)
                    .color(p.text_dim),
            )
    } else {
        let included_gb = server.size.transfer * 1000.0;
        card(p).child(
            row()
                .w_full()
                .justify_between()
                .center_y()
                .child(
                    text("Data Transfer Allocation")
                        .font(type_::LABEL)
                        .color(p.text),
                )
                .child(
                    text(format!("Included: {included_gb:.0} GB / month"))
                        .font(mono_style())
                        .color(p.text_muted),
                ),
        )
    };

    if samples.is_empty() {
        return col()
            .key("detail-usage")
            .w_full()
            .gap(12.0)
            .child(header)
            .child(transfer_card)
            .child(
                card(p).child(
                    text(format!(
                        "No historical telemetry samples recorded for {} in this window yet. BinaryLane's telemetry daemon records 5-minute performance metrics on active instances.",
                        server.name
                    ))
                    .font(type_::BODY)
                    .color(p.text_muted)
                    .wrap(),
                ),
            );
    }

    // 1. Custom Multi-Axis Activity Overview Card
    let overview_chart = multi_axis_activity_overview(&series, s.detail.usage_hover_overview, p);

    // 2. CPU Breakdown LineChart
    let mut cpu_chart = LineChart::new("usage-cpu")
        .label("CPU utilisation")
        .labels(series.labels.clone())
        .series("Total", to_f32(&series.cpu))
        .range(0.0, 100.0)
        .height(140.0)
        .format(|v| fmt_pct(f64::from(v)))
        .hovered(s.detail.usage_hover_cpu)
        .on_hover(|app: &mut AppState, i| app.detail.usage_hover_cpu = i);
    for (ci, core_vals) in series.cpu_cores.iter().enumerate().take(4) {
        cpu_chart = cpu_chart.series(format!("CPU {}", ci + 1), to_f32(core_vals));
    }
    let cs = calc_stats(&series.cpu);
    let cpu_card = card(p)
        .child(text("CPU Breakdown (%)").font(type_::LABEL).color(p.text))
        .child(cpu_chart.build(&kit))
        .child(stat_table(
            &[(
                "CPU Usage",
                fmt_pct(cs.avg),
                fmt_pct(cs.max),
                fmt_pct(cs.cur),
            )],
            p,
        ));

    // 3. Memory Usage LineChart (GB)
    let ram_card = if series.memory_unavailable {
        card(p).child(
            text("Memory reporting is unavailable (no Memory Graph agent reading).")
                .font(type_::LABEL)
                .color(p.text_muted)
                .wrap(),
        )
    } else {
        let rs = calc_stats(&series.mem_gb);
        let mem_max = ((f64::from(server.memory) / 1024.0)
            .max(rs.max * 1.15)
            .max(1.0)) as f32;
        let ram_chart = LineChart::new("usage-ram")
            .label("Memory usage in gigabytes")
            .labels(series.labels.clone())
            .series_colored(
                "Memory Used",
                to_f32(&series.mem_gb),
                Color::srgb_u8(0xec, 0xc9, 0x4b),
            )
            .range(0.0, mem_max)
            .height(130.0)
            .format(|v| fmt_gb(f64::from(v)))
            .hovered(s.detail.usage_hover_ram)
            .on_hover(|app: &mut AppState, i| app.detail.usage_hover_ram = i)
            .build(&kit);
        card(p)
            .child(text("Memory Usage (GB)").font(type_::LABEL).color(p.text))
            .child(ram_chart)
            .child(stat_table(
                &[("Memory", fmt_gb(rs.avg), fmt_gb(rs.max), fmt_gb(rs.cur))],
                p,
            ))
    };

    // 4. Disk Throughput & IOPS LineCharts
    let drs = calc_stats(&series.disk_read_kbps);
    let dws = calc_stats(&series.disk_write_kbps);
    let rios = calc_stats(&series.disk_read_iops);
    let wios = calc_stats(&series.disk_write_iops);
    let disk_chart = LineChart::new("usage-disk-rate")
        .label("Disk throughput")
        .labels(series.labels.clone())
        .series("Disk Read Rate", to_f32(&series.disk_read_kbps))
        .series("Disk Write Rate", to_f32(&series.disk_write_kbps))
        .height(130.0)
        .format(|v| fmt_rate(f64::from(v)))
        .hovered(s.detail.usage_hover_disk)
        .on_hover(|app: &mut AppState, i| app.detail.usage_hover_disk = i)
        .build(&kit);
    let iops_chart = LineChart::new("usage-disk-iops")
        .label("Disk IOPS")
        .labels(series.labels.clone())
        .series("Read IOPS", to_f32(&series.disk_read_iops))
        .series("Write IOPS", to_f32(&series.disk_write_iops))
        .height(110.0)
        .format(|v| fmt_rps(f64::from(v)))
        .build(&kit);
    let disk_card = card(p)
        .child(
            text("Disk Throughput & IOPS")
                .font(type_::LABEL)
                .color(p.text),
        )
        .child(disk_chart)
        .child(iops_chart)
        .child(stat_table(
            &[
                (
                    "Disk Read Rate",
                    fmt_rate(drs.avg),
                    fmt_rate(drs.max),
                    fmt_rate(drs.cur),
                ),
                (
                    "Disk Write Rate",
                    fmt_rate(dws.avg),
                    fmt_rate(dws.max),
                    fmt_rate(dws.cur),
                ),
                (
                    "Read IOPS",
                    fmt_rps(rios.avg),
                    fmt_rps(rios.max),
                    fmt_rps(rios.cur),
                ),
                (
                    "Write IOPS",
                    fmt_rps(wios.avg),
                    fmt_rps(wios.max),
                    fmt_rps(wios.cur),
                ),
            ],
            p,
        ));

    // 5. Network In/Out LineChart
    let nis = calc_stats(&series.net_in_kbps);
    let nos = calc_stats(&series.net_out_kbps);
    let net_chart = LineChart::new("usage-net")
        .label("Network throughput")
        .labels(series.labels.clone())
        .series("Network In", to_f32(&series.net_in_kbps))
        .series("Network Out", to_f32(&series.net_out_kbps))
        .height(130.0)
        .format(|v| fmt_rate(f64::from(v)))
        .hovered(s.detail.usage_hover_net)
        .on_hover(|app: &mut AppState, i| app.detail.usage_hover_net = i)
        .build(&kit);
    let net_card = card(p)
        .child(text("Network Throughput").font(type_::LABEL).color(p.text))
        .child(net_chart)
        .child(stat_table(
            &[
                (
                    "Network In",
                    fmt_rate(nis.avg),
                    fmt_rate(nis.max),
                    fmt_rate(nis.cur),
                ),
                (
                    "Network Out",
                    fmt_rate(nos.avg),
                    fmt_rate(nos.max),
                    fmt_rate(nos.cur),
                ),
            ],
            p,
        ));

    col()
        .key("detail-usage")
        .w_full()
        .gap(12.0)
        .child(header)
        .child(transfer_card)
        .child(overview_chart)
        .child(cpu_card)
        .child(ram_card)
        .child(disk_card)
        .child(net_card)
}
