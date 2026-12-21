//! Tab 4: Historical Usage Charts using `rune_kit::LineChart`.
//!
//! Day / Week / Month / Year deterministic fictional telemetry for CPU, RAM, Network Throughput,
//! and Disk I/O with hover guide readouts, legends, and summary stat tables.

use rune::{Align, El, col, el, row, spacer, text};
use rune_kit::{BarChart, Callout, CalloutVariant, Kit, LineChart, SegmentedControl};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimeRange {
    Day,
    Week,
    Month,
    Year,
}

impl TimeRange {
    pub const ALL: [TimeRange; 4] = [
        TimeRange::Day,
        TimeRange::Week,
        TimeRange::Month,
        TimeRange::Year,
    ];

    pub fn index(self) -> usize {
        match self {
            TimeRange::Day => 0,
            TimeRange::Week => 1,
            TimeRange::Month => 2,
            TimeRange::Year => 3,
        }
    }

    pub fn from_index(i: usize) -> Self {
        Self::ALL.get(i).copied().unwrap_or(TimeRange::Day)
    }

    pub fn granularity(self) -> &'static str {
        match self {
            TimeRange::Day => "5 minute samples (24 points shown)",
            TimeRange::Week => "30 minute samples (28 points shown)",
            TimeRange::Month => "4 hour samples (30 points shown)",
            TimeRange::Year => "daily samples (24 points shown)",
        }
    }
}

pub struct UsageChartsState {
    pub range: TimeRange,
    pub hover_cpu: Option<usize>,
    pub hover_ram: Option<usize>,
    pub hover_net: Option<usize>,
    pub hover_disk: Option<usize>,
}

impl Default for UsageChartsState {
    fn default() -> Self {
        Self {
            range: TimeRange::Day,
            hover_cpu: Some(14),
            hover_ram: None,
            hover_net: None,
            hover_disk: None,
        }
    }
}

struct SeriesSet {
    labels: Vec<String>,
    cpu_total: Vec<f32>,
    cpu_core0: Vec<f32>,
    cpu_core1: Vec<f32>,
    ram_gb: Vec<f32>,
    net_in_kbps: Vec<f32>,
    net_out_kbps: Vec<f32>,
    disk_read_kbps: Vec<f32>,
    disk_write_kbps: Vec<f32>,
    iops_read: Vec<f32>,
}

fn generate_series(range: TimeRange) -> SeriesSet {
    let (n, phase_offset) = match range {
        TimeRange::Day => (24usize, 0.0f32),
        TimeRange::Week => (28, 1.3),
        TimeRange::Month => (30, 2.1),
        TimeRange::Year => (24, 3.4),
    };
    let mut labels = Vec::with_capacity(n);
    let mut cpu_total = Vec::with_capacity(n);
    let mut cpu_core0 = Vec::with_capacity(n);
    let mut cpu_core1 = Vec::with_capacity(n);
    let mut ram_gb = Vec::with_capacity(n);
    let mut net_in_kbps = Vec::with_capacity(n);
    let mut net_out_kbps = Vec::with_capacity(n);
    let mut disk_read_kbps = Vec::with_capacity(n);
    let mut disk_write_kbps = Vec::with_capacity(n);
    let mut iops_read = Vec::with_capacity(n);

    let days = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
    let months = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];

    for i in 0..n {
        let t = i as f32 / n as f32;
        let lbl = match range {
            TimeRange::Day => format!("{i:02}:00"),
            TimeRange::Week => format!("{} {:02}h", days[i / 4], (i % 4) * 6),
            TimeRange::Month => format!("D{}", i + 1),
            TimeRange::Year => format!(
                "{} {}",
                months[(i / 2) % 12],
                if i % 2 == 0 { "1" } else { "15" }
            ),
        };
        let wave = ((t * std::f32::consts::TAU + phase_offset).sin() * 0.5 + 0.5).clamp(0.0, 1.0);
        let burst = if (i + 3) % 7 == 0 { 22.0 } else { 0.0 };
        let c0 = (16.0 + wave * 42.0 + burst * 0.8 + ((i * 13) % 7) as f32).clamp(4.0, 96.0);
        let c1 = (11.0 + wave * 34.0 + burst * 0.5 + ((i * 7) % 9) as f32).clamp(3.0, 92.0);
        let tot = (c0 + c1) * 0.5;
        let ram =
            (4.2 + wave * 1.4 + t * 0.6 + if i % 9 == 0 { 0.35 } else { 0.0 }).clamp(2.5, 7.6);
        let nin = 180.0 + wave * 920.0 + burst * 28.0 + ((i * 31) % 95) as f32;
        let nout = 120.0 + wave * 640.0 + burst * 18.0 + ((i * 19) % 70) as f32;
        let dr = 95.0 + wave * 480.0 + if i % 6 == 0 { 620.0 } else { 40.0 };
        let dw = 60.0 + wave * 310.0 + if i % 8 == 0 { 440.0 } else { 25.0 };
        let iops = 18.0 + wave * 74.0 + if i % 6 == 0 { 95.0 } else { 0.0 };

        labels.push(lbl);
        cpu_total.push(tot);
        cpu_core0.push(c0);
        cpu_core1.push(c1);
        ram_gb.push(ram);
        net_in_kbps.push(nin);
        net_out_kbps.push(nout);
        disk_read_kbps.push(dr);
        disk_write_kbps.push(dw);
        iops_read.push(iops);
    }

    SeriesSet {
        labels,
        cpu_total,
        cpu_core0,
        cpu_core1,
        ram_gb,
        net_in_kbps,
        net_out_kbps,
        disk_read_kbps,
        disk_write_kbps,
        iops_read,
    }
}

fn stats(values: &[f32]) -> (f32, f32, f32) {
    if values.is_empty() {
        return (0.0, 0.0, 0.0);
    }
    let sum: f32 = values.iter().copied().sum();
    let max = values.iter().copied().fold(0.0f32, f32::max);
    let cur = *values.last().unwrap_or(&0.0);
    (sum / values.len() as f32, max, cur)
}

fn fmt_rate(v: f32) -> String {
    if v >= 1024.0 {
        format!("{:.1} MBps", v / 1024.0)
    } else {
        format!("{v:.0} KBps")
    }
}

fn stat_table(k: &Kit, rows: &[(&str, String, String, String)]) -> El {
    let c = &k.c;
    let mut t = col().w_full().pt(6.0).gap(3.0);
    t = t.child(
        row()
            .w_full()
            .pb(3.0)
            .border_sides([0.0, 0.0, 1.0, 0.0], c.border_muted)
            .child(
                text("Metric")
                    .font(k.ty.small_medium)
                    .color(c.text_muted)
                    .grow(1.4),
            )
            .child(
                text("Avg")
                    .font(k.ty.small_medium)
                    .color(c.text_muted)
                    .grow(1.0)
                    .align(Align::End),
            )
            .child(
                text("Max")
                    .font(k.ty.small_medium)
                    .color(c.text_muted)
                    .grow(1.0)
                    .align(Align::End),
            )
            .child(
                text("Current")
                    .font(k.ty.small_medium)
                    .color(c.text_muted)
                    .grow(1.0)
                    .align(Align::End),
            ),
    );
    for (name, avg, max, cur) in rows {
        t = t.child(
            row()
                .w_full()
                .child(
                    text((*name).to_owned())
                        .font(k.ty.small)
                        .color(c.text_base)
                        .grow(1.4),
                )
                .child(
                    text(avg.clone())
                        .font(k.ty.mono)
                        .color(c.text_muted)
                        .grow(1.0)
                        .align(Align::End),
                )
                .child(
                    text(max.clone())
                        .font(k.ty.mono)
                        .color(c.text_muted)
                        .grow(1.0)
                        .align(Align::End),
                )
                .child(
                    text(cur.clone())
                        .font(k.ty.mono)
                        .color(c.text_strong)
                        .grow(1.0)
                        .align(Align::End),
                ),
        );
    }
    t
}

fn chart_card(k: &Kit, key: &str, title: &str, subtitle: &str, chart: El, stats_el: El) -> El {
    let c = &k.c;
    col()
        .key(key)
        .w_full()
        .padding(14.0)
        .gap(8.0)
        .radius(k.radius.lg)
        .fill(c.layer_01)
        .border(1.0, c.border_base)
        .child(
            row()
                .w_full()
                .center_y()
                .child(
                    text(title.to_owned())
                        .font(k.ty.body_medium)
                        .color(c.text_strong),
                )
                .child(spacer())
                .child(
                    text(subtitle.to_owned())
                        .font(k.ty.small)
                        .color(c.text_faint),
                ),
        )
        .child(chart)
        .child(stats_el)
}

pub fn view<S: 'static>(
    s: &S,
    get: fn(&S) -> &UsageChartsState,
    get_mut: fn(&mut S) -> &mut UsageChartsState,
    k: &Kit,
) -> El {
    let st = get(s);
    let c = &k.c;
    let data = generate_series(st.range);

    let toolbar = row()
        .key("charts-toolbar")
        .w_full()
        .gap(10.0)
        .center_y()
        .flex_wrap()
        .child(
            col()
                .grow(1.0)
                .min_w(180.0)
                .gap(2.0)
                .child(
                    text("Historical Usage — web-syd-01 (4 vCPU, 8 GB RAM, 80 GB NVMe)")
                        .font(k.ty.body_medium)
                        .color(c.text_strong)
                        .truncate(),
                )
                .child(
                    text(st.range.granularity())
                        .font(k.ty.small)
                        .color(c.text_muted),
                ),
        )
        .child(
            SegmentedControl::new(&["Day", "Week", "Month", "Year"], Some(st.range.index()))
                .fit()
                .on_pick(move |app: &mut S, idx, _| {
                    let st = get_mut(app);
                    st.range = TimeRange::from_index(idx);
                    st.hover_cpu = None;
                    st.hover_ram = None;
                    st.hover_net = None;
                    st.hover_disk = None;
                })
                .build(k)
                .key("charts-range"),
        );

    let cpu_chart = LineChart::new("usage-cpu")
        .label("CPU utilisation")
        .labels(data.labels.clone())
        .series("Total", data.cpu_total.clone())
        .series("Core 0", data.cpu_core0.clone())
        .series("Core 1", data.cpu_core1.clone())
        .range(0.0, 100.0)
        .height(140.0)
        .format(|v| format!("{v:.1}%"))
        .hovered(st.hover_cpu)
        .on_hover(move |app: &mut S, i| get_mut(app).hover_cpu = i)
        .build(k);
    let (ca, cm, cc) = stats(&data.cpu_total);
    let (c0a, c0m, c0c) = stats(&data.cpu_core0);
    let (c1a, c1m, c1c) = stats(&data.cpu_core1);
    let cpu_card = chart_card(
        k,
        "card-cpu",
        "CPU Breakdown (%)",
        "0–100% fixed frame · hover for readout",
        cpu_chart,
        stat_table(
            k,
            &[
                (
                    "Total CPU",
                    format!("{ca:.1}%"),
                    format!("{cm:.1}%"),
                    format!("{cc:.1}%"),
                ),
                (
                    "Core 0",
                    format!("{c0a:.1}%"),
                    format!("{c0m:.1}%"),
                    format!("{c0c:.1}%"),
                ),
                (
                    "Core 1",
                    format!("{c1a:.1}%"),
                    format!("{c1m:.1}%"),
                    format!("{c1c:.1}%"),
                ),
            ],
        ),
    );

    let ram_chart = LineChart::new("usage-ram")
        .label("Memory usage in gigabytes")
        .labels(data.labels.clone())
        .series_colored("Memory Used", data.ram_gb.clone(), c.warning.icon)
        .range(0.0, 8.0)
        .height(130.0)
        .format(|v| format!("{v:.2} GB"))
        .hovered(st.hover_ram)
        .on_hover(move |app: &mut S, i| get_mut(app).hover_ram = i)
        .build(k);
    let (ra, rm, rc) = stats(&data.ram_gb);
    let ram_card = chart_card(
        k,
        "card-ram",
        "Memory Usage (GB)",
        "Single Y-axis (separate from CPU %)",
        ram_chart,
        stat_table(
            k,
            &[(
                "Memory",
                format!("{ra:.2} GB"),
                format!("{rm:.2} GB"),
                format!("{rc:.2} GB"),
            )],
        ),
    );

    let net_chart = LineChart::new("usage-net")
        .label("Network throughput")
        .labels(data.labels.clone())
        .series("Network In", data.net_in_kbps.clone())
        .series("Network Out", data.net_out_kbps.clone())
        .height(140.0)
        .format(fmt_rate)
        .hovered(st.hover_net)
        .on_hover(move |app: &mut S, i| get_mut(app).hover_net = i)
        .build(k);
    let (nia, nim, nic) = stats(&data.net_in_kbps);
    let (noa, nom, noc) = stats(&data.net_out_kbps);
    let net_card = chart_card(
        k,
        "card-net",
        "Network Throughput",
        "Shared rate scale (KBps / MBps)",
        net_chart,
        stat_table(
            k,
            &[
                ("Network In", fmt_rate(nia), fmt_rate(nim), fmt_rate(nic)),
                ("Network Out", fmt_rate(noa), fmt_rate(nom), fmt_rate(noc)),
            ],
        ),
    );

    let disk_chart = LineChart::new("usage-disk")
        .label("Storage read and write throughput")
        .labels(data.labels.clone())
        .series("Disk Read", data.disk_read_kbps.clone())
        .series("Disk Write", data.disk_write_kbps.clone())
        .height(140.0)
        .format(fmt_rate)
        .hovered(st.hover_disk)
        .on_hover(move |app: &mut S, i| get_mut(app).hover_disk = i)
        .build(k);
    let (dra, drm, drc) = stats(&data.disk_read_kbps);
    let (dwa, dwm, dwc) = stats(&data.disk_write_kbps);
    let disk_card = chart_card(
        k,
        "card-disk",
        "Disk I/O Throughput",
        "Read & write rates",
        disk_chart,
        stat_table(
            k,
            &[
                ("Disk Read", fmt_rate(dra), fmt_rate(drm), fmt_rate(drc)),
                ("Disk Write", fmt_rate(dwa), fmt_rate(dwm), fmt_rate(dwc)),
            ],
        ),
    );

    let iops_bars: Vec<(String, f32)> = data
        .labels
        .iter()
        .take(12)
        .cloned()
        .zip(data.iops_read.iter().take(12).copied())
        .collect();
    let iops_chart = BarChart::new("usage-iops")
        .label("Disk read IOPS")
        .bars(iops_bars)
        .height(120.0)
        .format(|v| format!("{v:.0} rps"))
        .build(k);
    let iops_card = chart_card(
        k,
        "card-iops",
        "Disk IOPS (BarChart sample)",
        "First 12 buckets (requests/s)",
        iops_chart,
        text("Demonstrates rune_kit::BarChart alongside LineChart.")
            .font(k.ty.small)
            .color(c.text_faint),
    );

    let note = Callout::new().variant(CalloutVariant::Info)
        .description("Rune gap vs Electron: rune_kit::LineChart supports a single Y-axis per chart and equal-width x bands (no dual left/right axes or per-series multi-unit overlay like ServerUsage's Activity Overview). Each unit renders in its own chart card here.")
        .build(k)
        .key("charts-gap-note");

    let scroll_body = col()
        .key("charts-scroll")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(rune::ScrollSpec::default())
        .gap(12.0)
        .pr(6.0)
        .child(note)
        .child(cpu_card)
        .child(ram_card)
        .child(net_card)
        .child(disk_card)
        .child(iops_card);

    el().key("charts-root").w_full().h_full().min_h(0.0).child(
        col()
            .w_full()
            .h_full()
            .min_h(0.0)
            .gap(10.0)
            .child(toolbar)
            .child(scroll_body),
    )
}
