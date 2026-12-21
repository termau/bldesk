//! Fleet resource heatmap calculation, bucketing, rate scaling, and sorting.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::backups::slots::parse_iso8601_ms;
use crate::fleet::metrics::{MEMORY_GRAPH_KB, MEMORY_NOT_REPORTED_TEXT};
use crate::fleet::power_state::STALE_AFTER_MS;
use crate::fleet::server_status::describe_status;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum HeatmapMetric {
    Cpu,
    Ram,
    Disk,
    NetIn,
    NetOut,
    IoRead,
    IoWrite,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum HeatmapCellState {
    Ok,
    NotReported,
    Stale,
    Off,
    Error,
    NoSample,
    Pending,
    CapacityUnknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeatmapSort {
    Name,
    Region,
    Metric(HeatmapMetric),
}

pub type HeatmapBucket = u8;

pub const HEAT_BUCKET_THRESHOLDS: [f64; 4] = [0.5, 0.7, 0.85, 0.95];

/// Quiet-fleet scale floors in KB/s (~40 Mbit/s network, ~10 MB/s disk).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RateFloorKbps {
    pub net_in: f64,
    pub net_out: f64,
    pub io_read: f64,
    pub io_write: f64,
}

pub const RATE_FLOOR_KBPS: RateFloorKbps = RateFloorKbps {
    net_in: 5.0 * 1024.0,
    net_out: 5.0 * 1024.0,
    io_read: 10.0 * 1024.0,
    io_write: 10.0 * 1024.0,
};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HeatmapServer {
    pub id: i64,
    pub name: Option<String>,
    pub status: String,
    pub region_slug: Option<String>,
    pub region_name: Option<String>,
    pub vcpus: u64,
    pub memory_mb: u64,
    pub disk_gb: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SampleSetAverage {
    pub cpu_usage_percent: f64,
    pub memory_usage_bytes: f64,
    pub storage_usage_megabytes: f64,
    pub network_incoming_kbps: f64,
    pub network_outgoing_kbps: f64,
    pub storage_read_kbps: f64,
    pub storage_write_kbps: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SampleSetLike {
    pub period_end: String,
    pub average: SampleSetAverage,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FleetMetricResult {
    pub sample: Option<SampleSetLike>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct HeatmapCell {
    pub state: HeatmapCellState,
    pub raw: Option<f64>,
    pub ratio: Option<f64>,
    pub bucket: Option<HeatmapBucket>,
    pub period_end: Option<String>,
    pub age_ms: Option<i64>,
    pub tooltip: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct HeatmapCells {
    pub cpu: HeatmapCell,
    pub ram: HeatmapCell,
    pub disk: HeatmapCell,
    pub net_in: HeatmapCell,
    pub net_out: HeatmapCell,
    pub io_read: HeatmapCell,
    pub io_write: HeatmapCell,
}

impl HeatmapCells {
    pub fn get(&self, metric: HeatmapMetric) -> &HeatmapCell {
        match metric {
            HeatmapMetric::Cpu => &self.cpu,
            HeatmapMetric::Ram => &self.ram,
            HeatmapMetric::Disk => &self.disk,
            HeatmapMetric::NetIn => &self.net_in,
            HeatmapMetric::NetOut => &self.net_out,
            HeatmapMetric::IoRead => &self.io_read,
            HeatmapMetric::IoWrite => &self.io_write,
        }
    }

    fn uniform(state: HeatmapCellState, tooltip: &str) -> Self {
        let mk = || make_cell(state, None, None, None, None, tooltip.to_string());
        Self {
            cpu: mk(),
            ram: mk(),
            disk: mk(),
            net_in: mk(),
            net_out: mk(),
            io_read: mk(),
            io_write: mk(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct HeatmapRow {
    pub server: HeatmapServer,
    pub name: String,
    pub region: String,
    pub cells: HeatmapCells,
}

pub fn heat_bucket(ratio: f64) -> HeatmapBucket {
    let value = ratio.clamp(0.0, 1.0);
    if value < HEAT_BUCKET_THRESHOLDS[0] {
        0
    } else if value < HEAT_BUCKET_THRESHOLDS[1] {
        1
    } else if value < HEAT_BUCKET_THRESHOLDS[2] {
        2
    } else if value < HEAT_BUCKET_THRESHOLDS[3] {
        3
    } else {
        4
    }
}

fn make_cell(
    state: HeatmapCellState,
    raw: Option<f64>,
    ratio: Option<f64>,
    period_end: Option<String>,
    age_ms: Option<i64>,
    tooltip: String,
) -> HeatmapCell {
    let clamped = ratio.map(|r| r.clamp(0.0, 1.0));
    let bucket = clamped.map(heat_bucket);
    HeatmapCell {
        state,
        raw,
        ratio: clamped,
        bucket,
        period_end,
        age_ms,
        tooltip,
    }
}

fn age_label(age_ms: i64) -> String {
    let minutes = (age_ms / 60_000).max(0);
    if minutes < 60 {
        format!("{minutes}m old")
    } else {
        format!("{}h {}m old", minutes / 60, minutes % 60)
    }
}

pub fn format_rate(value: f64) -> String {
    if value >= 1024.0 {
        format!("{:.1} MB/s", value / 1024.0)
    } else if value < 10.0 {
        format!("{value:.1} KB/s")
    } else {
        format!("{value:.0} KB/s")
    }
}

/// Build fleet heatmap rows. CPU is summed across vCPUs (`100 * server.vcpus`).
pub fn build_heatmap_rows(
    servers: &[HeatmapServer],
    samples: &BTreeMap<i64, FleetMetricResult>,
    now_ms: i64,
) -> Vec<HeatmapRow> {
    let mut max_net_in = RATE_FLOOR_KBPS.net_in;
    let mut max_net_out = RATE_FLOOR_KBPS.net_out;
    let mut max_io_read = RATE_FLOOR_KBPS.io_read;
    let mut max_io_write = RATE_FLOOR_KBPS.io_write;

    for server in servers.iter().filter(|s| s.status == "active") {
        if let Some(sample) = samples.get(&server.id).and_then(|r| r.sample.as_ref())
            && let Some(end_ms) = parse_iso8601_ms(&sample.period_end)
            && now_ms - end_ms <= STALE_AFTER_MS
        {
            max_net_in = max_net_in.max(sample.average.network_incoming_kbps);
            max_net_out = max_net_out.max(sample.average.network_outgoing_kbps);
            max_io_read = max_io_read.max(sample.average.storage_read_kbps);
            max_io_write = max_io_write.max(sample.average.storage_write_kbps);
        }
    }

    servers
        .iter()
        .map(|server| {
            let name = server
                .name
                .clone()
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| format!("Server {}", server.id));
            let region = server
                .region_slug
                .clone()
                .filter(|s| !s.is_empty())
                .or_else(|| server.region_name.clone().filter(|s| !s.is_empty()))
                .unwrap_or_else(|| "unknown".to_string());

            if server.status != "active" {
                let label = describe_status(Some(&server.status)).label;
                return HeatmapRow {
                    server: server.clone(),
                    name,
                    region,
                    cells: HeatmapCells::uniform(HeatmapCellState::Off, &label),
                };
            }
            let Some(result) = samples.get(&server.id) else {
                return HeatmapRow {
                    server: server.clone(),
                    name,
                    region,
                    cells: HeatmapCells::uniform(HeatmapCellState::Pending, "Loading"),
                };
            };
            if let Some(err) = &result.error {
                return HeatmapRow {
                    server: server.clone(),
                    name,
                    region,
                    cells: HeatmapCells::uniform(HeatmapCellState::Error, err),
                };
            }
            let Some(sample) = result.sample.as_ref() else {
                return HeatmapRow {
                    server: server.clone(),
                    name,
                    region,
                    cells: HeatmapCells::uniform(HeatmapCellState::NoSample, "No samples yet"),
                };
            };

            let end_ms = parse_iso8601_ms(&sample.period_end);
            let age_ms = end_ms.map(|e| (now_ms - e).max(0));
            let state = match age_ms {
                Some(age) if age <= STALE_AFTER_MS => HeatmapCellState::Ok,
                _ => HeatmapCellState::Stale,
            };
            let suffix = match age_ms {
                None => "sample time unknown".to_string(),
                Some(age) => format!("{} ({})", sample.period_end, age_label(age)),
            };
            let avg = &sample.average;
            let ram_total_bytes = server.memory_mb as f64 * 1_048_576.0;
            let disk_total_mb = server.disk_gb as f64 * 1024.0;

            let ratio_cell = |raw: f64, total: f64, tooltip: String| {
                if total > 0.0 {
                    make_cell(
                        state,
                        Some(raw),
                        Some(raw / total),
                        Some(sample.period_end.clone()),
                        age_ms,
                        format!("{tooltip}. Sample ended {suffix}."),
                    )
                } else {
                    make_cell(
                        HeatmapCellState::CapacityUnknown,
                        None,
                        None,
                        Some(sample.period_end.clone()),
                        age_ms,
                        "Capacity unknown".to_string(),
                    )
                }
            };

            let rate_cell = |raw: f64, max: f64, floor: f64| {
                let basis = if (max - floor).abs() < f64::EPSILON {
                    "the quiet-fleet floor"
                } else {
                    "the fleet maximum"
                };
                let pct = ((raw / max) * 100.0).round() as i64;
                make_cell(
                    state,
                    Some(raw),
                    Some(raw / max),
                    Some(sample.period_end.clone()),
                    age_ms,
                    format!(
                        "{} \u{2014} {pct}% of {basis} ({}). Sample ended {suffix}.",
                        format_rate(raw),
                        format_rate(max)
                    ),
                )
            };

            let ram = if avg.memory_usage_bytes == 0.0 {
                make_cell(
                    HeatmapCellState::NotReported,
                    Some(0.0),
                    None,
                    Some(sample.period_end.clone()),
                    age_ms,
                    format!("{MEMORY_NOT_REPORTED_TEXT} {MEMORY_GRAPH_KB}"),
                )
            } else {
                ratio_cell(
                    avg.memory_usage_bytes,
                    ram_total_bytes,
                    format!(
                        "{:.1} of {:.1} GB RAM",
                        avg.memory_usage_bytes / 1_073_741_824.0,
                        ram_total_bytes / 1_073_741_824.0
                    ),
                )
            };

            let cpu_cap = (100 * server.vcpus) as f64;
            let cpu = ratio_cell(
                avg.cpu_usage_percent,
                cpu_cap,
                format!(
                    "{:.1}% of {}% ({} vCPU{}, summed)",
                    avg.cpu_usage_percent,
                    100 * server.vcpus,
                    server.vcpus,
                    if server.vcpus == 1 { "" } else { "s" }
                ),
            );
            let disk = ratio_cell(
                avg.storage_usage_megabytes,
                disk_total_mb,
                format!(
                    "{:.1} of {:.1} GB disk",
                    avg.storage_usage_megabytes / 1024.0,
                    server.disk_gb as f64
                ),
            );

            HeatmapRow {
                server: server.clone(),
                name,
                region,
                cells: HeatmapCells {
                    cpu,
                    ram,
                    disk,
                    net_in: rate_cell(
                        avg.network_incoming_kbps,
                        max_net_in,
                        RATE_FLOOR_KBPS.net_in,
                    ),
                    net_out: rate_cell(
                        avg.network_outgoing_kbps,
                        max_net_out,
                        RATE_FLOOR_KBPS.net_out,
                    ),
                    io_read: rate_cell(avg.storage_read_kbps, max_io_read, RATE_FLOOR_KBPS.io_read),
                    io_write: rate_cell(
                        avg.storage_write_kbps,
                        max_io_write,
                        RATE_FLOOR_KBPS.io_write,
                    ),
                },
            }
        })
        .collect()
}

pub fn sort_heatmap_rows(
    rows: &[HeatmapRow],
    sort: HeatmapSort,
    ascending: bool,
) -> Vec<HeatmapRow> {
    let mut out = rows.to_vec();
    out.sort_by(|a, b| {
        let ord = match sort {
            HeatmapSort::Name => a.name.cmp(&b.name),
            HeatmapSort::Region => a.region.cmp(&b.region).then_with(|| a.name.cmp(&b.name)),
            HeatmapSort::Metric(m) => {
                let is_ratio = matches!(
                    m,
                    HeatmapMetric::Cpu | HeatmapMetric::Ram | HeatmapMetric::Disk
                );
                let av = if is_ratio {
                    a.cells.get(m).ratio
                } else {
                    a.cells.get(m).raw
                };
                let bv = if is_ratio {
                    b.cells.get(m).ratio
                } else {
                    b.cells.get(m).raw
                };
                match (av, bv) {
                    (None, None) => a.name.cmp(&b.name),
                    // Missing metrics always sort last regardless of direction.
                    (None, Some(_)) => return std::cmp::Ordering::Greater,
                    (Some(_), None) => return std::cmp::Ordering::Less,
                    (Some(x), Some(y)) => x.total_cmp(&y).then_with(|| a.name.cmp(&b.name)),
                }
            }
        };
        if ascending { ord } else { ord.reverse() }
    });
    out
}
