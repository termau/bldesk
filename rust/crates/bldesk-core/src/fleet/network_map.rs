//! Deterministic, schematic topology layout for the Network Map.
//! Traffic reads left to right: internet rail -> load balancers -> servers grouped by region and VPC.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::firewall::matrix::AuditLevel;
pub use crate::firewall::matrix::{exposes, exposure_label};
use crate::fleet::power_state::PowerState;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MapServer {
    pub id: i64,
    pub name: String,
    pub status: String,
    pub power: PowerState,
    pub region: String,
    pub region_slug: String,
    pub vpc_id: Option<i64>,
    pub public_ip: Option<String>,
    pub private_ip: Option<String>,
    pub exposure: String,
    pub exposure_level: Option<AuditLevel>,
    pub flags: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MapLb {
    pub id: i64,
    pub name: String,
    pub ip: String,
    pub status: String,
    pub protocols: Vec<String>,
    pub server_ids: Vec<i64>,
    pub region: String,
    pub vpc_id: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MapVpc {
    pub id: i64,
    pub name: String,
    pub cidr: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NodeKind {
    Server,
    Lb,
    Internet,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LayoutNode {
    pub id: String,
    pub kind: NodeKind,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub server: Option<MapServer>,
    pub lb: Option<MapLb>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LayoutColumn {
    pub region: String,
    pub x: f64,
    pub w: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroupKind {
    Vpc,
    NoVpc,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LayoutGroup {
    pub id: String,
    pub kind: GroupKind,
    pub label: String,
    pub sub: Option<String>,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub vpc_id: Option<i64>,
    pub columns: Vec<LayoutColumn>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EdgeKind {
    Lb,
    Public,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LayoutEdge {
    pub id: String,
    pub from: String,
    pub to: String,
    pub kind: EdgeKind,
    pub label: Option<String>,
    pub level: Option<AuditLevel>,
    pub on_demand: bool,
    pub path: String,
    pub lx: f64,
    pub ly: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Layout {
    pub nodes: Vec<LayoutNode>,
    pub groups: Vec<LayoutGroup>,
    pub edges: Vec<LayoutEdge>,
    pub width: f64,
    pub height: f64,
    pub node_by_id: BTreeMap<String, usize>,
}

// Geometry constants matching BLDesk's networkMap.ts.
pub const NODE_W: f64 = 196.0;
pub const NODE_H: f64 = 46.0;
const NODE_GAP: f64 = 10.0;
const ROWS_PER_COLUMN: usize = 6;
const VPC_PAD: f64 = 16.0;
const VPC_HEADER: f64 = 28.0;
const COLUMN_HEADER: f64 = 22.0;
const VPC_GAP: f64 = 24.0;
const ROW_GAP: f64 = 32.0;
const MAX_ROW_W: f64 = 1500.0;
const RAIL_X: f64 = 32.0;
const RAIL_W: f64 = 44.0;
const LB_X: f64 = 132.0;
pub const LB_W: f64 = 176.0;
pub const LB_H: f64 = 54.0;
const VPC_X_WITH_LB: f64 = 372.0;
const MARGIN: f64 = 32.0;

pub const INTERNET_ID: &str = "internet";

pub fn server_node_id(id: i64) -> String {
    format!("s{id}")
}

pub fn lb_node_id(id: i64) -> String {
    format!("lb{id}")
}

fn bezier(x1: f64, y1: f64, x2: f64, y2: f64) -> String {
    let dx = ((x2 - x1) * 0.5).max(40.0);
    format!(
        "M {x1} {y1} C {} {y1}, {} {y2}, {x2} {y2}",
        x1 + dx,
        x2 - dx
    )
}

pub fn layout_topology(servers: &[MapServer], vpcs: &[MapVpc], lbs: &[MapLb]) -> Layout {
    let vpc_x = if !lbs.is_empty() { VPC_X_WITH_LB } else { LB_X };
    let mut nodes: Vec<LayoutNode> = Vec::new();
    let mut groups: Vec<LayoutGroup> = Vec::new();
    let mut edges: Vec<LayoutEdge> = Vec::new();
    let mut node_by_id: BTreeMap<String, usize> = BTreeMap::new();
    let vpc_by_id: BTreeMap<i64, &MapVpc> = vpcs.iter().map(|v| (v.id, v)).collect();

    let mut by_vpc: BTreeMap<Option<i64>, Vec<&MapServer>> = BTreeMap::new();
    for v in vpcs {
        by_vpc.entry(Some(v.id)).or_default();
    }
    let mut sorted_servers: Vec<&MapServer> = servers.iter().collect();
    sorted_servers.sort_by(|a, b| a.name.cmp(&b.name));
    for s in sorted_servers {
        by_vpc.entry(s.vpc_id).or_default().push(s);
    }

    let mut sorted_lbs: Vec<&MapLb> = lbs.iter().collect();
    sorted_lbs.sort_by(|a, b| a.name.cmp(&b.name));
    let mut fronted_rank: BTreeMap<Option<i64>, usize> = BTreeMap::new();
    for (i, lb) in sorted_lbs.iter().enumerate() {
        if let Some(vid) = lb.vpc_id {
            fronted_rank.entry(Some(vid)).or_insert(i);
        }
        for &sid in &lb.server_ids {
            if let Some(s) = servers.iter().find(|x| x.id == sid) {
                fronted_rank.entry(s.vpc_id).or_insert(i);
            }
        }
    }

    let mut vpc_keys: Vec<Option<i64>> = by_vpc.keys().copied().collect();
    vpc_keys.sort_by(|a, b| match (a, b) {
        (None, None) => std::cmp::Ordering::Equal,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (Some(_), None) => std::cmp::Ordering::Less,
        (Some(ak), Some(bk)) => {
            let ra = fronted_rank.get(&Some(*ak)).copied().unwrap_or(usize::MAX);
            let rb = fronted_rank.get(&Some(*bk)).copied().unwrap_or(usize::MAX);
            ra.cmp(&rb).then_with(|| {
                let an = vpc_by_id.get(ak).map(|v| v.name.as_str()).unwrap_or("");
                let bn = vpc_by_id.get(bk).map(|v| v.name.as_str()).unwrap_or("");
                an.cmp(bn)
            })
        }
    });

    let mut x = vpc_x;
    let mut y = MARGIN;
    let mut row_bottom = y;
    let mut max_right = vpc_x;

    for key in vpc_keys {
        let members = by_vpc.get(&key).map(Vec::as_slice).unwrap_or(&[]);
        let mut by_region: BTreeMap<&str, Vec<&MapServer>> = BTreeMap::new();
        for &s in members {
            by_region.entry(s.region.as_str()).or_default().push(s);
        }
        let regions: Vec<&str> = by_region.keys().copied().collect();

        let mut columns: Vec<LayoutColumn> = Vec::new();
        let mut cx = VPC_PAD;
        let mut max_rows = 0usize;
        for &region in &regions {
            let n = by_region[region].len();
            let cols = n.div_ceil(ROWS_PER_COLUMN);
            let w = cols as f64 * NODE_W + cols.saturating_sub(1) as f64 * NODE_GAP;
            columns.push(LayoutColumn {
                region: region.to_string(),
                x: cx,
                w,
            });
            cx += w + VPC_GAP;
            max_rows = max_rows.max(n.min(ROWS_PER_COLUMN));
        }
        let empty = members.is_empty();
        let box_w = if empty {
            NODE_W + VPC_PAD * 2.0
        } else {
            cx - VPC_GAP + VPC_PAD
        };
        let box_h = if empty {
            VPC_HEADER + VPC_PAD + 18.0 + VPC_PAD
        } else {
            VPC_HEADER
                + COLUMN_HEADER
                + VPC_PAD
                + max_rows as f64 * NODE_H
                + max_rows.saturating_sub(1) as f64 * NODE_GAP
                + VPC_PAD
        };

        if x > vpc_x && x + box_w > vpc_x + MAX_ROW_W {
            x = vpc_x;
            y = row_bottom + ROW_GAP;
        }

        let (id, kind, label, sub) = match key {
            None => (
                "novpc".to_string(),
                GroupKind::NoVpc,
                "No VPC".to_string(),
                Some("public network only".to_string()),
            ),
            Some(vid) => {
                let vpc = vpc_by_id.get(&vid).copied();
                let mut parts = Vec::new();
                if let Some(cidr) = vpc.map(|v| v.cidr.as_str()).filter(|c| !c.is_empty()) {
                    parts.push(cidr);
                }
                if empty {
                    parts.push("no members");
                }
                (
                    format!("vpc-{vid}"),
                    GroupKind::Vpc,
                    vpc.map(|v| v.name.clone())
                        .unwrap_or_else(|| format!("VPC #{vid}")),
                    if parts.is_empty() {
                        None
                    } else {
                        Some(parts.join(" \u{00b7} "))
                    },
                )
            }
        };

        let shifted_cols: Vec<LayoutColumn> = columns
            .iter()
            .map(|c| LayoutColumn {
                region: c.region.clone(),
                x: x + c.x,
                w: c.w,
            })
            .collect();

        groups.push(LayoutGroup {
            id,
            kind,
            label,
            sub,
            x,
            y,
            w: box_w,
            h: box_h,
            vpc_id: key,
            columns: shifted_cols,
        });

        for (ri, &region) in regions.iter().enumerate() {
            let col = &columns[ri];
            for (i, &s) in by_region[region].iter().enumerate() {
                let c = i / ROWS_PER_COLUMN;
                let r = i % ROWS_PER_COLUMN;
                let nid = server_node_id(s.id);
                let idx = nodes.len();
                nodes.push(LayoutNode {
                    id: nid.clone(),
                    kind: NodeKind::Server,
                    x: x + col.x + c as f64 * (NODE_W + NODE_GAP),
                    y: y + VPC_HEADER + COLUMN_HEADER + VPC_PAD + r as f64 * (NODE_H + NODE_GAP),
                    w: NODE_W,
                    h: NODE_H,
                    server: Some(s.clone()),
                    lb: None,
                });
                node_by_id.insert(nid, idx);
            }
        }

        x += box_w + VPC_GAP;
        row_bottom = row_bottom.max(y + box_h);
        max_right = max_right.max(x - VPC_GAP);
    }

    let height = (row_bottom + MARGIN).max(320.0);

    // Load balancers at the mean y of their members, pushed apart to avoid overlap.
    let mut placed: Vec<LayoutNode> = Vec::new();
    for lb in sorted_lbs {
        let ys: Vec<f64> = lb
            .server_ids
            .iter()
            .filter_map(|&sid| node_by_id.get(&server_node_id(sid)).map(|&i| &nodes[i]))
            .map(|n| n.y + n.h / 2.0)
            .collect();
        let cy = if ys.is_empty() {
            MARGIN + VPC_HEADER + LB_H / 2.0
        } else {
            ys.iter().sum::<f64>() / ys.len() as f64
        };
        placed.push(LayoutNode {
            id: lb_node_id(lb.id),
            kind: NodeKind::Lb,
            x: LB_X,
            y: cy - LB_H / 2.0,
            w: LB_W,
            h: LB_H,
            server: None,
            lb: Some(lb.clone()),
        });
    }
    placed.sort_by(|a, b| a.y.total_cmp(&b.y));
    for i in 1..placed.len() {
        let min_y = placed[i - 1].y + placed[i - 1].h + NODE_GAP;
        if placed[i].y < min_y {
            placed[i].y = min_y;
        }
    }
    let placed_ids: BTreeSet<String> = placed.iter().map(|n| n.id.clone()).collect();
    for n in placed {
        let idx = nodes.len();
        node_by_id.insert(n.id.clone(), idx);
        nodes.push(n);
    }

    // Internet rail.
    let rail = LayoutNode {
        id: INTERNET_ID.to_string(),
        kind: NodeKind::Internet,
        x: RAIL_X,
        y: MARGIN,
        w: RAIL_W,
        h: height - MARGIN * 2.0,
        server: None,
        lb: None,
    };
    let rail_right = rail.x + rail.w;
    let rail_idx = nodes.len();
    node_by_id.insert(rail.id.clone(), rail_idx);
    nodes.push(rail);

    // Edges: internet -> LBs -> backends.
    for n in &nodes {
        if !placed_ids.contains(&n.id) {
            continue;
        }
        let Some(lb) = n.lb.as_ref() else {
            continue;
        };
        let label = if lb.protocols.is_empty() {
            None
        } else {
            Some(lb.protocols.join(" "))
        };
        edges.push(LayoutEdge {
            id: format!("e-{INTERNET_ID}-{}", n.id),
            from: INTERNET_ID.to_string(),
            to: n.id.clone(),
            kind: EdgeKind::Public,
            label,
            level: None,
            on_demand: false,
            path: bezier(rail_right, n.y + n.h / 2.0, n.x, n.y + n.h / 2.0),
            lx: (rail_right + n.x) / 2.0,
            ly: n.y + n.h / 2.0 - 6.0,
        });
        for &sid in &lb.server_ids {
            if let Some(&ti) = node_by_id.get(&server_node_id(sid)) {
                let t = &nodes[ti];
                edges.push(LayoutEdge {
                    id: format!("e-{}-{}", n.id, t.id),
                    from: n.id.clone(),
                    to: t.id.clone(),
                    kind: EdgeKind::Lb,
                    label: None,
                    level: None,
                    on_demand: false,
                    path: bezier(n.x + n.w, n.y + n.h / 2.0, t.x, t.y + t.h / 2.0),
                    lx: (n.x + n.w + t.x) / 2.0,
                    ly: (n.y + n.h / 2.0 + t.y + t.h / 2.0) / 2.0,
                });
            }
        }
    }

    // On-demand direct internet -> server edges.
    for n in &nodes {
        if n.kind != NodeKind::Server {
            continue;
        }
        let Some(s) = n.server.as_ref() else {
            continue;
        };
        if s.public_ip.as_deref().is_none_or(str::is_empty) {
            continue;
        }
        edges.push(LayoutEdge {
            id: format!("e-{INTERNET_ID}-{}", n.id),
            from: INTERNET_ID.to_string(),
            to: n.id.clone(),
            kind: EdgeKind::Public,
            label: Some(s.exposure.clone()),
            level: s.exposure_level,
            on_demand: true,
            path: bezier(rail_right, n.y + n.h / 2.0, n.x, n.y + n.h / 2.0),
            lx: (rail_right + n.x) / 2.0,
            ly: n.y + n.h / 2.0 - 6.0,
        });
    }

    Layout {
        nodes,
        groups,
        edges,
        width: max_right + MARGIN,
        height,
        node_by_id,
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FitTransform {
    pub x: f64,
    pub y: f64,
    pub k: f64,
}

/// Fit a world of `w` x `h` into a viewport, centred, with padding.
pub fn fit_transform(w: f64, h: f64, vw: f64, vh: f64, pad: f64) -> FitTransform {
    let k = ((vw - pad * 2.0) / w.max(1.0))
        .min((vh - pad * 2.0) / h.max(1.0))
        .min(1.6);
    FitTransform {
        k,
        x: (vw - w * k) / 2.0,
        y: (vh - h * k) / 2.0,
    }
}
