//! Tab 3: Network Map using `rune_kit::ZoomPan` + `Canvas`, deterministic VPC/region topology,
//! load-balancer backend edges, exposure badges, node selection, SVG export, and PNG export.
//!
//! Geometry ported from BLDesk's `lib/networkMap.ts`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use rune::image::SvgRasterOptions;
use rune::{
    Color, El, LineCap, Shape, TextEdit, canvas, col, el, encode_png_rgba8, row, spacer,
    svg_rgba_with_options, text,
};
use rune_kit::{
    Badge, BadgeVariant, Button, ButtonVariant, Canvas, ControlSize, Kit, Switch, TextInput,
    ZoomPan,
};

use crate::firewall_logic::{AuditLevel, audit_server, exposes_tcp, exposure_label, worst_level};
use crate::model::{FixtureLb, FixtureServer, FixtureVpc, Power, account_addresses};

// Geometry constants matching BLDesk's networkMap.ts (world points at zoom 1.0)
const NODE_W: f32 = 196.0;
const NODE_H: f32 = 48.0;
const NODE_GAP: f32 = 10.0;
const ROWS_PER_COL: usize = 6;
const VPC_PAD: f32 = 16.0;
const VPC_HEADER: f32 = 28.0;
const COL_HEADER: f32 = 22.0;
const VPC_GAP: f32 = 24.0;
const ROW_GAP: f32 = 30.0;
const MAX_ROW_W: f32 = 820.0;
const RAIL_X: f32 = 28.0;
const RAIL_W: f32 = 44.0;
const LB_X: f32 = 136.0;
const LB_W: f32 = 216.0;
const LB_H: f32 = 54.0;
const VPC_X_WITH_LB: f32 = 408.0;
const MARGIN: f32 = 28.0;

#[derive(Clone, Debug)]
pub struct MapServer {
    pub id: u32,
    pub name: String,
    pub power: Power,
    pub region: String,
    pub vpc_id: Option<u32>,
    pub public_ip: Option<String>,
    pub private_ip: Option<String>,
    pub exposure: String,
    pub exposure_level: Option<AuditLevel>,
    pub exposes_ssh: bool,
    pub flags: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct LayoutGroup {
    pub id: String,
    pub is_vpc: bool,
    pub label: String,
    pub sub: String,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub columns: Vec<(String, f32)>,
}

#[derive(Clone, Debug)]
pub enum NodeKind {
    Internet,
    Lb(FixtureLb),
    Server(MapServer),
}

#[derive(Clone, Debug)]
pub struct LayoutNode {
    pub id: String,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub kind: NodeKind,
}

#[derive(Clone, Debug)]
pub struct LayoutEdge {
    pub id: String,
    pub from: String,
    pub to: String,
    pub is_lb: bool,
    pub on_demand: bool,
    pub level: Option<AuditLevel>,
    pub label: Option<String>,
    pub x1: f32,
    pub y1: f32,
    pub x2: f32,
    pub y2: f32,
}

#[derive(Clone, Debug)]
pub struct TopologyLayout {
    pub groups: Vec<LayoutGroup>,
    pub nodes: Vec<LayoutNode>,
    pub edges: Vec<LayoutEdge>,
    pub width: f32,
    pub height: f32,
    pub vpcs: Vec<FixtureVpc>,
    pub lbs: Vec<FixtureLb>,
    pub servers: Vec<MapServer>,
}

pub fn build_layout(
    servers: &[FixtureServer],
    vpcs: &[FixtureVpc],
    lbs: &[FixtureLb],
) -> TopologyLayout {
    let acct_ips = account_addresses(servers);
    let mut map_servers = Vec::with_capacity(servers.len());
    for s in servers {
        let flags = audit_server(s.rules.as_deref(), &acct_ips, &s.public_ips());
        let exp = exposure_label(s.rules.as_deref(), &s.public_ips());
        let lvl = worst_level(&flags);
        let ssh = s
            .rules
            .as_deref()
            .is_some_and(|r| exposes_tcp(r, 22, &s.public_ips()));
        map_servers.push(MapServer {
            id: s.id,
            name: s.name.to_owned(),
            power: s.power,
            region: s.region.to_owned(),
            vpc_id: s.vpc_id,
            public_ip: s.public_ip.map(ToOwned::to_owned),
            private_ip: s.private_ip.map(ToOwned::to_owned),
            exposure: exp,
            exposure_level: lvl,
            exposes_ssh: ssh,
            flags: flags.into_iter().map(|f| f.text).collect(),
        });
    }

    let vpc_x = if lbs.is_empty() { LB_X } else { VPC_X_WITH_LB };
    let vpc_by_id: BTreeMap<u32, &FixtureVpc> = vpcs.iter().map(|v| (v.id, v)).collect();

    let mut by_vpc: BTreeMap<Option<u32>, Vec<MapServer>> = BTreeMap::new();
    for v in vpcs {
        by_vpc.entry(Some(v.id)).or_default();
    }
    let mut sorted_servers = map_servers.clone();
    sorted_servers.sort_by(|a, b| a.name.cmp(&b.name));
    for s in sorted_servers {
        by_vpc.entry(s.vpc_id).or_default().push(s);
    }

    // Order: fronted VPCs first, then remaining VPCs, then No VPC (None).
    let mut keys: Vec<Option<u32>> = by_vpc.keys().copied().collect();
    keys.sort_by_key(|k| match k {
        Some(id) => (0u8, *id),
        None => (1u8, u32::MAX),
    });

    let mut groups = Vec::new();
    let mut nodes = Vec::new();
    let mut node_pos: BTreeMap<String, (f32, f32, f32, f32)> = BTreeMap::new();

    let mut x = vpc_x;
    let mut y = MARGIN;
    let mut row_bottom = y;
    let mut max_right = vpc_x;

    for key in keys {
        let members = by_vpc.remove(&key).unwrap_or_default();
        let mut by_region: BTreeMap<String, Vec<MapServer>> = BTreeMap::new();
        for s in members.iter().cloned() {
            by_region.entry(s.region.clone()).or_default().push(s);
        }

        let mut columns = Vec::new();
        let mut cx = VPC_PAD;
        let mut max_rows = 0usize;
        for (region, list) in &by_region {
            let cols = list.len().div_ceil(ROWS_PER_COL);
            let w = cols as f32 * NODE_W + cols.saturating_sub(1) as f32 * NODE_GAP;
            columns.push((region.clone(), cx, w));
            cx += w + VPC_GAP;
            max_rows = max_rows.max(list.len().min(ROWS_PER_COL));
        }

        let empty = members.is_empty();
        let box_w = if empty {
            NODE_W + VPC_PAD * 2.0 + 92.0
        } else {
            cx - VPC_GAP + VPC_PAD
        };
        let box_h = if empty {
            VPC_HEADER + VPC_PAD + 20.0 + VPC_PAD
        } else {
            VPC_HEADER
                + COL_HEADER
                + VPC_PAD
                + max_rows as f32 * NODE_H
                + max_rows.saturating_sub(1) as f32 * NODE_GAP
                + VPC_PAD
        };

        if x > vpc_x && x + box_w > vpc_x + MAX_ROW_W {
            x = vpc_x;
            y = row_bottom + ROW_GAP;
        }

        let (gid, is_vpc, label, sub) = match key {
            Some(id) => {
                let v = vpc_by_id.get(&id);
                let name = v.map_or_else(|| format!("VPC #{id}"), |v| v.name.to_owned());
                let cidr = v.map(|v| v.cidr).unwrap_or("");
                let sub = if empty {
                    format!("{cidr} · no members")
                } else {
                    cidr.to_owned()
                };
                (format!("vpc-{id}"), true, name, sub)
            }
            None => (
                "novpc".to_owned(),
                false,
                "No VPC".to_owned(),
                "public network only".to_owned(),
            ),
        };

        let abs_cols: Vec<(String, f32)> = columns
            .iter()
            .map(|(r, col_x, _)| (r.clone(), x + col_x))
            .collect();
        groups.push(LayoutGroup {
            id: gid,
            is_vpc,
            label,
            sub,
            x,
            y,
            w: box_w,
            h: box_h,
            columns: abs_cols,
        });

        for ((region, col_x, _), (_, list)) in columns.iter().zip(by_region.iter()) {
            let _ = region;
            for (i, s) in list.iter().enumerate() {
                let c = i / ROWS_PER_COL;
                let r = i % ROWS_PER_COL;
                let nx = x + col_x + c as f32 * (NODE_W + NODE_GAP);
                let ny = y + VPC_HEADER + COL_HEADER + VPC_PAD + r as f32 * (NODE_H + NODE_GAP);
                let nid = format!("s{}", s.id);
                node_pos.insert(nid.clone(), (nx, ny, NODE_W, NODE_H));
                nodes.push(LayoutNode {
                    id: nid,
                    x: nx,
                    y: ny,
                    w: NODE_W,
                    h: NODE_H,
                    kind: NodeKind::Server(s.clone()),
                });
            }
        }

        x += box_w + VPC_GAP;
        row_bottom = row_bottom.max(y + box_h);
        max_right = max_right.max(x - VPC_GAP);
    }

    let height = (row_bottom + MARGIN).max(340.0);

    // Load balancers at mean Y of their backends, pushed apart to avoid overlap.
    let mut lb_nodes: Vec<LayoutNode> = Vec::new();
    let mut sorted_lbs = lbs.to_vec();
    sorted_lbs.sort_by(|a, b| a.name.cmp(b.name));
    for lb in sorted_lbs {
        let ys: Vec<f32> = lb
            .server_ids
            .iter()
            .filter_map(|sid| node_pos.get(&format!("s{sid}")))
            .map(|&(_, ny, _, nh)| ny + nh * 0.5)
            .collect();
        let cy = if ys.is_empty() {
            MARGIN + VPC_HEADER + LB_H * 0.5
        } else {
            ys.iter().sum::<f32>() / ys.len() as f32
        };
        lb_nodes.push(LayoutNode {
            id: format!("lb{}", lb.id),
            x: LB_X,
            y: cy - LB_H * 0.5,
            w: LB_W,
            h: LB_H,
            kind: NodeKind::Lb(lb),
        });
    }
    lb_nodes.sort_by(|a, b| a.y.total_cmp(&b.y));
    for i in 1..lb_nodes.len() {
        let min_y = lb_nodes[i - 1].y + lb_nodes[i - 1].h + NODE_GAP;
        if lb_nodes[i].y < min_y {
            lb_nodes[i].y = min_y;
        }
    }

    // Internet rail
    let rail = LayoutNode {
        id: "internet".to_owned(),
        x: RAIL_X,
        y: MARGIN,
        w: RAIL_W,
        h: height - MARGIN * 2.0,
        kind: NodeKind::Internet,
    };
    let rail_right = rail.x + rail.w;
    nodes.push(rail);

    let mut edges = Vec::new();
    for lb_node in &lb_nodes {
        let NodeKind::Lb(lb) = &lb_node.kind else {
            continue;
        };
        edges.push(LayoutEdge {
            id: format!("e-net-{}", lb_node.id),
            from: "internet".to_owned(),
            to: lb_node.id.clone(),
            is_lb: false,
            on_demand: false,
            level: None,
            label: if lb.protocols.is_empty() {
                None
            } else {
                Some(lb.protocols.join(" "))
            },
            x1: rail_right,
            y1: lb_node.y + lb_node.h * 0.5,
            x2: lb_node.x,
            y2: lb_node.y + lb_node.h * 0.5,
        });
        for sid in lb.server_ids {
            let tid = format!("s{sid}");
            if let Some(&(tx, ty, _, th)) = node_pos.get(&tid) {
                edges.push(LayoutEdge {
                    id: format!("e-{}-{tid}", lb_node.id),
                    from: lb_node.id.clone(),
                    to: tid,
                    is_lb: true,
                    on_demand: false,
                    level: None,
                    label: None,
                    x1: lb_node.x + lb_node.w,
                    y1: lb_node.y + lb_node.h * 0.5,
                    x2: tx,
                    y2: ty + th * 0.5,
                });
            }
        }
        node_pos.insert(
            lb_node.id.clone(),
            (lb_node.x, lb_node.y, lb_node.w, lb_node.h),
        );
    }
    nodes.extend(lb_nodes);

    for n in &nodes {
        if let NodeKind::Server(s) = &n.kind
            && s.public_ip.is_some()
        {
            edges.push(LayoutEdge {
                id: format!("e-net-{}", n.id),
                from: "internet".to_owned(),
                to: n.id.clone(),
                is_lb: false,
                on_demand: true,
                level: s.exposure_level,
                label: Some(s.exposure.clone()),
                x1: rail_right,
                y1: n.y + n.h * 0.5,
                x2: n.x,
                y2: n.y + n.h * 0.5,
            });
        }
    }

    TopologyLayout {
        groups,
        nodes,
        edges,
        width: max_right + MARGIN,
        height,
        vpcs: vpcs.to_vec(),
        lbs: lbs.to_vec(),
        servers: map_servers,
    }
}

pub struct NetworkMapState {
    pub layout: TopologyLayout,
    pub zoom: ZoomPan,
    pub selected: Option<String>,
    pub show_public: bool,
    pub search: TextEdit,
    pub last_export: Option<String>,
}

impl NetworkMapState {
    pub fn new(servers: Vec<FixtureServer>, vpcs: Vec<FixtureVpc>, lbs: Vec<FixtureLb>) -> Self {
        let layout = build_layout(&servers, &vpcs, &lbs);
        Self {
            layout,
            zoom: ZoomPan::new(),
            selected: Some("s1".to_owned()),
            show_public: false,
            search: TextEdit::new(""),
            last_export: None,
        }
    }

    pub fn export_svg_to(&mut self, path: &std::path::Path, dark: bool) -> Result<usize, String> {
        let svg = render_svg_document(&self.layout, dark, self.show_public);
        std::fs::write(path, svg.as_bytes()).map_err(|e| format!("SVG write failed: {e}"))?;
        let n = svg.len();
        self.last_export = Some(format!("Exported SVG: {} ({n} bytes)", path.display()));
        Ok(n)
    }

    pub fn export_png_to(
        &mut self,
        path: &std::path::Path,
        dark: bool,
    ) -> Result<(u32, u32, usize), String> {
        let svg = render_svg_document(&self.layout, dark, self.show_public);
        let (w, h, png) = rasterize_svg_to_png(&svg, 1600)?;
        std::fs::write(path, &png).map_err(|e| format!("PNG write failed: {e}"))?;
        let n = png.len();
        self.last_export = Some(format!(
            "Exported PNG: {} ({w}×{h}, {n} bytes)",
            path.display()
        ));
        Ok((w, h, n))
    }

    pub fn default_export_dir() -> PathBuf {
        std::env::temp_dir().join("bldesk-rune-spike-widgets")
    }
}

fn xml_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

fn level_hex(level: Option<AuditLevel>) -> &'static str {
    match level {
        Some(AuditLevel::Red) => "#f43f5e",
        Some(AuditLevel::Amber) => "#f59e0b",
        Some(AuditLevel::Info) => "#0ea5e9",
        None => "#10b981",
    }
}

fn level_color(level: Option<AuditLevel>) -> Color {
    match level {
        Some(AuditLevel::Red) => Color::srgb(0xf43f5e),
        Some(AuditLevel::Amber) => Color::srgb(0xf59e0b),
        Some(AuditLevel::Info) => Color::srgb(0x0ea5e9),
        None => Color::srgb(0x10b981),
    }
}

/// Generates a complete standalone SVG XML document for the topology.
pub fn render_svg_document(layout: &TopologyLayout, dark: bool, show_public: bool) -> String {
    let w = layout.width.ceil() as u32;
    let h = layout.height.ceil() as u32;
    let (bg, card_fill, card_stroke, fg, muted, vpc_fill, vpc_stroke, edge_brand, grid_col) =
        if dark {
            (
                "#1c2024",
                "#2b3035",
                "#3d4349",
                "#f8f9fa",
                "#9aa4b2",
                "#017cb618",
                "#017cb699",
                "#2997d8",
                "#ffffff0d",
            )
        } else {
            (
                "#f8f9fa",
                "#ffffff",
                "#ced4da",
                "#212529",
                "#6c757d",
                "#017cb60c",
                "#017cb666",
                "#017cb6",
                "#21252910",
            )
        };

    let mut s = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w}\" height=\"{h}\" viewBox=\"0 0 {w} {h}\">\n\
         <defs>\n\
           <pattern id=\"g\" width=\"24\" height=\"24\" patternUnits=\"userSpaceOnUse\">\n\
             <path d=\"M 24 0 L 0 0 0 24\" fill=\"none\" stroke=\"{grid_col}\" stroke-width=\"1\"/>\n\
           </pattern>\n\
           <marker id=\"arr-lb\" viewBox=\"0 0 10 10\" refX=\"9\" refY=\"5\" markerWidth=\"7\" markerHeight=\"7\" orient=\"auto\">\n\
             <path d=\"M 0 0 L 10 5 L 0 10 z\" fill=\"{edge_brand}\"/>\n\
           </marker>\n\
           <marker id=\"arr-red\" viewBox=\"0 0 10 10\" refX=\"9\" refY=\"5\" markerWidth=\"7\" markerHeight=\"7\" orient=\"auto\">\n\
             <path d=\"M 0 0 L 10 5 L 0 10 z\" fill=\"#f43f5e\"/>\n\
           </marker>\n\
           <marker id=\"arr-grey\" viewBox=\"0 0 10 10\" refX=\"9\" refY=\"5\" markerWidth=\"7\" markerHeight=\"7\" orient=\"auto\">\n\
             <path d=\"M 0 0 L 10 5 L 0 10 z\" fill=\"#6c757d\"/>\n\
           </marker>\n\
         </defs>\n\
         <rect width=\"{w}\" height=\"{h}\" fill=\"{bg}\"/>\n\
         <rect width=\"{w}\" height=\"{h}\" fill=\"url(#g)\"/>\n"
    );

    // VPC & No-VPC groups
    for g in &layout.groups {
        let (fill, stroke, dash) = if g.is_vpc {
            (vpc_fill, vpc_stroke, "")
        } else {
            ("none", "#6c757d", " stroke-dasharray=\"5 4\"")
        };
        s.push_str(&format!(
            "<rect x=\"{:.1}\" y=\"{:.1}\" width=\"{:.1}\" height=\"{:.1}\" rx=\"10\" fill=\"{fill}\" stroke=\"{stroke}\" stroke-width=\"1.25\"{dash}/>\n",
            g.x, g.y, g.w, g.h
        ));
        s.push_str(&format!(
            "<text x=\"{:.1}\" y=\"{:.1}\" fill=\"{fg}\" font-family=\"sans-serif\" font-size=\"11\" font-weight=\"700\">{}</text>\n",
            g.x + 14.0,
            g.y + 18.0,
            xml_escape(&g.label)
        ));
        if !g.sub.is_empty() {
            let sub_x = g.x + 14.0 + g.label.len() as f32 * 7.8 + 12.0;
            s.push_str(&format!(
                "<text x=\"{sub_x:.1}\" y=\"{:.1}\" fill=\"{muted}\" font-family=\"monospace\" font-size=\"10\">{}</text>\n",
                g.y + 18.0,
                xml_escape(&g.sub)
            ));
        }
        for (region, cx) in &g.columns {
            s.push_str(&format!(
                "<text x=\"{cx:.1}\" y=\"{:.1}\" fill=\"{muted}\" font-family=\"sans-serif\" font-size=\"9.5\" font-weight=\"700\">{}</text>\n",
                g.y + VPC_HEADER + 12.0,
                xml_escape(&region.to_ascii_uppercase())
            ));
            s.push_str(&format!(
                "<line x1=\"{cx:.1}\" y1=\"{:.1}\" x2=\"{:.1}\" y2=\"{:.1}\" stroke=\"#f1ca00\" stroke-width=\"2\"/>\n",
                g.y + VPC_HEADER + 17.0,
                cx + 24.0,
                g.y + VPC_HEADER + 17.0
            ));
        }
    }

    // Edges
    for e in &layout.edges {
        if e.on_demand && !show_public {
            continue;
        }
        let dx = ((e.x2 - e.x1) * 0.5).max(40.0);
        let (col, marker) = if e.is_lb {
            (edge_brand, "url(#arr-lb)")
        } else if e.level == Some(AuditLevel::Red) {
            ("#f43f5e", "url(#arr-red)")
        } else {
            ("#6c757d", "url(#arr-grey)")
        };
        s.push_str(&format!(
            "<path d=\"M {:.1} {:.1} C {:.1} {:.1}, {:.1} {:.1}, {:.1} {:.1}\" fill=\"none\" stroke=\"{col}\" stroke-width=\"1.6\" marker-end=\"{marker}\"/>\n",
            e.x1,
            e.y1,
            e.x1 + dx,
            e.y1,
            e.x2 - dx,
            e.y2,
            e.x2,
            e.y2
        ));
        if let Some(lbl) = &e.label {
            s.push_str(&format!(
                "<text x=\"{:.1}\" y=\"{:.1}\" text-anchor=\"middle\" fill=\"{col}\" font-family=\"monospace\" font-size=\"8.5\">{}</text>\n",
                (e.x1 + e.x2) * 0.5,
                (e.y1 + e.y2) * 0.5 - 6.0,
                xml_escape(lbl)
            ));
        }
    }

    // Nodes
    for n in &layout.nodes {
        match &n.kind {
            NodeKind::Internet => {
                s.push_str(&format!(
                    "<rect x=\"{:.1}\" y=\"{:.1}\" width=\"{:.1}\" height=\"{:.1}\" rx=\"22\" fill=\"#212529\" stroke=\"#495057\" stroke-width=\"1\"/>\n\
                     <circle cx=\"{:.1}\" cy=\"{:.1}\" r=\"10\" fill=\"none\" stroke=\"#f1ca00\" stroke-width=\"1.5\"/>\n\
                     <ellipse cx=\"{:.1}\" cy=\"{:.1}\" rx=\"4.5\" ry=\"10\" fill=\"none\" stroke=\"#f1ca00\" stroke-width=\"1.1\"/>\n\
                     <line x1=\"{:.1}\" y1=\"{:.1}\" x2=\"{:.1}\" y2=\"{:.1}\" stroke=\"#f1ca00\" stroke-width=\"1.1\"/>\n\
                     <text x=\"{:.1}\" y=\"{:.1}\" fill=\"#adb5bd\" font-family=\"sans-serif\" font-size=\"9.5\" font-weight=\"700\" transform=\"rotate(90 {:.1} {:.1})\">INTERNET</text>\n",
                    n.x,
                    n.y,
                    n.w,
                    n.h,
                    n.x + n.w * 0.5,
                    n.y + 28.0,
                    n.x + n.w * 0.5,
                    n.y + 28.0,
                    n.x + n.w * 0.5 - 10.0,
                    n.y + 28.0,
                    n.x + n.w * 0.5 + 10.0,
                    n.y + 28.0,
                    n.x + n.w * 0.5 - 3.0,
                    n.y + 62.0,
                    n.x + n.w * 0.5 - 3.0,
                    n.y + 62.0,
                ));
            }
            NodeKind::Lb(lb) => {
                s.push_str(&format!(
                    "<rect x=\"{:.1}\" y=\"{:.1}\" width=\"{:.1}\" height=\"{:.1}\" rx=\"27\" fill=\"{card_fill}\" stroke=\"{edge_brand}\" stroke-width=\"1.6\"/>\n\
                     <circle cx=\"{:.1}\" cy=\"{:.1}\" r=\"4.5\" fill=\"#10b981\"/>\n\
                     <text x=\"{:.1}\" y=\"{:.1}\" fill=\"{fg}\" font-family=\"sans-serif\" font-size=\"12\" font-weight=\"700\">{}</text>\n\
                     <text x=\"{:.1}\" y=\"{:.1}\" fill=\"{muted}\" font-family=\"monospace\" font-size=\"9.5\">{} · {} backends</text>\n",
                    n.x,
                    n.y,
                    n.w,
                    n.h,
                    n.x + 22.0,
                    n.y + n.h * 0.5,
                    n.x + 36.0,
                    n.y + 22.0,
                    xml_escape(lb.name),
                    n.x + 36.0,
                    n.y + 38.0,
                    xml_escape(lb.ip),
                    lb.server_ids.len()
                ));
            }
            NodeKind::Server(srv) => {
                let pcol = level_hex(srv.exposure_level);
                let dot = if srv.power == Power::On {
                    "#10b981"
                } else {
                    "#f43f5e"
                };
                let ip = srv
                    .public_ip
                    .as_deref()
                    .or(srv.private_ip.as_deref())
                    .unwrap_or("—");
                s.push_str(&format!(
                    "<rect x=\"{:.1}\" y=\"{:.1}\" width=\"{:.1}\" height=\"{:.1}\" rx=\"7\" fill=\"{card_fill}\" stroke=\"{card_stroke}\" stroke-width=\"1\"/>\n\
                     <rect x=\"{:.1}\" y=\"{:.1}\" width=\"5\" height=\"{:.1}\" rx=\"2\" fill=\"{pcol}\"/>\n\
                     <circle cx=\"{:.1}\" cy=\"{:.1}\" r=\"3.5\" fill=\"{dot}\"/>\n\
                     <text x=\"{:.1}\" y=\"{:.1}\" fill=\"{fg}\" font-family=\"sans-serif\" font-size=\"11.5\" font-weight=\"700\">{}</text>\n\
                     <text x=\"{:.1}\" y=\"{:.1}\" fill=\"{pcol}\" font-family=\"monospace\" font-size=\"9\" font-weight=\"700\">{}</text>\n\
                     <text x=\"{:.1}\" y=\"{:.1}\" text-anchor=\"end\" fill=\"{muted}\" font-family=\"monospace\" font-size=\"9\">{}</text>\n",
                    n.x,
                    n.y,
                    n.w,
                    n.h,
                    n.x,
                    n.y + 8.0,
                    n.h - 16.0,
                    n.x + 16.0,
                    n.y + 15.0,
                    n.x + 25.0,
                    n.y + 19.0,
                    xml_escape(&srv.name),
                    n.x + 12.0,
                    n.y + n.h - 9.0,
                    xml_escape(&srv.exposure),
                    n.x + n.w - 8.0,
                    n.y + n.h - 9.0,
                    xml_escape(ip)
                ));
            }
        }
    }

    s.push_str("</svg>\n");
    s
}

/// Rasterizes an SVG string to a PNG byte vector using pure-Rust `rune::svg_rgba_with_options`
/// (with `svg-text` isolated font loading) + `rune::encode_png_rgba8`.
pub fn rasterize_svg_to_png(svg: &str, max_side: u32) -> Result<(u32, u32, Vec<u8>), String> {
    let mut opts = SvgRasterOptions::new(max_side);
    // Load local TTF fonts explicitly because rune-svg intentionally never scans OS font dirs.
    let font_paths = [
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
    ];
    let mut loaded_any = false;
    for fp in font_paths {
        if let Ok(bytes) = std::fs::read(fp) {
            opts = opts.font_bytes(bytes);
            loaded_any = true;
        }
    }
    if loaded_any {
        opts = opts.fallback_family("DejaVu Sans");
    }
    let (w, h, rgba) = svg_rgba_with_options(svg.as_bytes(), &opts)
        .map_err(|e| format!("SVG raster failed: {e}"))?;
    let png = encode_png_rgba8(w, h, &rgba).map_err(|e| format!("PNG encode failed: {e}"))?;
    Ok((w, h, png))
}

fn cubic_polyline(
    mut shape: Shape,
    x1: f32,
    y1: f32,
    x2: f32,
    y2: f32,
    width: f32,
    ink: Color,
) -> Shape {
    let dx = ((x2 - x1) * 0.5).max(40.0);
    let (cx1, cy1, cx2, cy2) = (x1 + dx, y1, x2 - dx, y2);
    let steps = 20usize;
    let mut pts = Vec::with_capacity(steps + 1);
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let u = 1.0 - t;
        let px = u * u * u * x1 + 3.0 * u * u * t * cx1 + 3.0 * u * t * t * cx2 + t * t * t * x2;
        let py = u * u * u * y1 + 3.0 * u * u * t * cy1 + 3.0 * u * t * t * cy2 + t * t * t * y2;
        pts.push([px, py]);
    }
    shape = shape.stroke(pts, width, ink);
    // Arrowhead
    let tip = [x2, y2];
    let back_top = [x2 - 7.0, y2 - 3.5];
    let back_bot = [x2 - 7.0, y2 + 3.5];
    shape.line(back_top, tip, width, LineCap::Round, ink).line(
        back_bot,
        tip,
        width,
        LineCap::Round,
        ink,
    )
}

pub fn view<S: 'static>(
    s: &S,
    get: fn(&S) -> &NetworkMapState,
    get_mut: fn(&mut S) -> &mut NetworkMapState,
    k: &Kit,
    dark: bool,
    viewport_size: [f32; 2],
) -> El {
    let st = get(s);
    let c = &k.c;
    let layout = &st.layout;
    let query = st.search.text.trim().to_ascii_lowercase();
    let sel = st.selected.as_deref();

    let mut related = BTreeSet::new();
    if let Some(sid) = sel {
        related.insert(sid.to_owned());
        for e in &layout.edges {
            if e.from == sid {
                related.insert(e.to.clone());
            }
            if e.to == sid {
                related.insert(e.from.clone());
            }
        }
    }

    let exposed_ssh = layout.servers.iter().filter(|srv| srv.exposes_ssh).count();

    let toolbar = row()
        .key("map-toolbar")
        .w_full()
        .gap(8.0)
        .center_y()
        .flex_wrap()
        .child(
            col()
                .grow(1.0)
                .shrink()
                .min_w(200.0)
                .gap(2.0)
                .child(
                    text("Network Map — VPC & Region Topology")
                        .font(k.ty.body_medium)
                        .color(c.text_strong)
                        .truncate(),
                )
                .child(
                    text(format!(
                        "{} servers · {} VPCs · {} LBs · {exposed_ssh} with SSH reachable",
                        layout.servers.len(),
                        layout.vpcs.len(),
                        layout.lbs.len()
                    ))
                    .font(k.ty.small)
                    .color(c.text_muted)
                    .truncate(),
                ),
        )
        .child(
            TextInput::new(&st.search)
                .placeholder("Find server or IP")
                .width(Some(156.0))
                .on_edit(move |app: &mut S| &mut get_mut(app).search)
                .build(k)
                .key("map-search"),
        )
        .child(
            Switch::new(st.show_public)
                .label("Public paths")
                .on_toggle(move |app: &mut S| {
                    let st = get_mut(app);
                    st.show_public = !st.show_public;
                })
                .build(k)
                .key("map-public-toggle"),
        )
        .child(
            row()
                .gap(2.0)
                .child(
                    Button::new("−")
                        .variant(ButtonVariant::Outline)
                        .control_size(ControlSize::Small)
                        .on_press(move |app: &mut S| {
                            let st = get_mut(app);
                            let cur = st.zoom.scale();
                            st.zoom.zoom_at(
                                (cur / 1.25).max(0.25),
                                [viewport_size[0] * 0.5, viewport_size[1] * 0.5],
                                &mut rune::Tx::default(),
                            );
                        })
                        .build(k)
                        .key("map-zoom-out"),
                )
                .child(
                    Button::new("Fit")
                        .variant(ButtonVariant::Outline)
                        .control_size(ControlSize::Small)
                        .on_press(move |app: &mut S| {
                            get_mut(app).zoom.fit(&mut rune::Tx::default());
                        })
                        .build(k)
                        .key("map-zoom-fit"),
                )
                .child(
                    Button::new("+")
                        .variant(ButtonVariant::Outline)
                        .control_size(ControlSize::Small)
                        .on_press(move |app: &mut S| {
                            let st = get_mut(app);
                            let cur = st.zoom.scale();
                            st.zoom.zoom_at(
                                (cur * 1.25).min(3.0),
                                [viewport_size[0] * 0.5, viewport_size[1] * 0.5],
                                &mut rune::Tx::default(),
                            );
                        })
                        .build(k)
                        .key("map-zoom-in"),
                ),
        )
        .child(
            Button::new("Export SVG")
                .variant(ButtonVariant::Outline)
                .control_size(ControlSize::Small)
                .on_press(move |app: &mut S| {
                    let dir = NetworkMapState::default_export_dir();
                    let _ = std::fs::create_dir_all(&dir);
                    let path = dir.join("network-map.svg");
                    let _ = get_mut(app).export_svg_to(&path, dark);
                })
                .build(k)
                .key("map-export-svg"),
        )
        .child(
            Button::new("Export PNG")
                .variant(ButtonVariant::Contrast)
                .control_size(ControlSize::Small)
                .on_press(move |app: &mut S| {
                    let dir = NetworkMapState::default_export_dir();
                    let _ = std::fs::create_dir_all(&dir);
                    let path = dir.join("network-map.png");
                    let _ = get_mut(app).export_png_to(&path, dark);
                })
                .build(k)
                .key("map-export-png"),
        );

    // Edge layer drawn via Shape inside the zoomed world
    let mut edge_shape = Shape::new();
    let lb_color = Color::srgb(0x2997d8);
    for e in &layout.edges {
        let is_active = sel.is_some_and(|s| e.from == s || e.to == s);
        if e.on_demand && !st.show_public && !is_active {
            continue;
        }
        let dim = sel.is_some() && !is_active;
        let base_ink = if e.is_lb {
            lb_color
        } else if e.level == Some(AuditLevel::Red) {
            Color::srgb(0xf43f5e)
        } else if e.level == Some(AuditLevel::Amber) {
            Color::srgb(0xf59e0b)
        } else {
            c.text_faint
        };
        let ink = if dim { base_ink.alpha(0.18) } else { base_ink };
        edge_shape = cubic_polyline(
            edge_shape,
            e.x1,
            e.y1,
            e.x2,
            e.y2,
            if is_active { 2.2 } else { 1.5 },
            ink,
        );
    }

    let mut world = el()
        .key("map-world")
        .size(layout.width, layout.height)
        .fill(if dark {
            Color::srgb(0x161a1d)
        } else {
            Color::srgb(0xf4f6f8)
        });

    // VPC & No-VPC group boxes
    for g in &layout.groups {
        let fill = if g.is_vpc {
            k.alpha(Color::srgb(0x017cb6), if dark { 0.08 } else { 0.04 })
        } else {
            Color::TRANSPARENT
        };
        let border = if g.is_vpc {
            k.alpha(Color::srgb(0x017cb6), 0.55)
        } else {
            c.border_strong
        };
        let mut g_el = el()
            .key(g.id.clone())
            .absolute(g.x, g.y)
            .size(g.w, g.h)
            .radius(10.0)
            .fill(fill)
            .border(1.25, border)
            .child(
                row()
                    .absolute(14.0, 7.0)
                    .gap(8.0)
                    .center_y()
                    .child(
                        text(g.label.clone())
                            .font(k.ty.small_medium)
                            .color(c.text_strong),
                    )
                    .child(text(g.sub.clone()).font(k.ty.mono).color(c.text_faint)),
            );
        for (region, cx) in &g.columns {
            g_el = g_el.child(
                col()
                    .absolute(cx - g.x, VPC_HEADER + 1.0)
                    .gap(2.0)
                    .child(
                        text(region.to_ascii_uppercase())
                            .font(k.ty.small_medium)
                            .color(c.text_muted),
                    )
                    .child(el().w(24.0).h(2.0).fill(Color::srgb(0xf1ca00))),
            );
        }
        world = world.child(g_el);
    }

    // Bezier edges canvas layer
    world = world.child(
        canvas(edge_shape.view_box(layout.width, layout.height))
            .key("map-edges")
            .absolute(0.0, 0.0)
            .size(layout.width, layout.height)
            .a11y_hidden(),
    );

    // Interactive nodes
    for n in &layout.nodes {
        let is_sel = sel == Some(n.id.as_str());
        let matches = query.is_empty()
            || match &n.kind {
                NodeKind::Server(srv) => {
                    srv.name.to_ascii_lowercase().contains(&query)
                        || srv.public_ip.as_deref().unwrap_or("").contains(&query)
                        || srv.private_ip.as_deref().unwrap_or("").contains(&query)
                        || srv.exposure.to_ascii_lowercase().contains(&query)
                }
                NodeKind::Lb(lb) => {
                    lb.name.to_ascii_lowercase().contains(&query) || lb.ip.contains(&query)
                }
                NodeKind::Internet => true,
            };
        let dim =
            (sel.is_some() && !related.contains(&n.id) && !matches!(n.kind, NodeKind::Internet))
                || !matches;
        let opacity = if dim { 0.28 } else { 1.0 };
        let node_id = n.id.clone();

        let node_el = match &n.kind {
            NodeKind::Internet => col()
                .key(n.id.clone())
                .absolute(n.x, n.y)
                .size(n.w, n.h)
                .radius(22.0)
                .fill(Color::srgb(0x212529))
                .border(1.0, Color::srgb(0x495057))
                .center()
                .child(
                    text("NET")
                        .font(k.ty.small_medium)
                        .color(Color::srgb(0xf1ca00)),
                ),
            NodeKind::Lb(lb) => row()
                .key(n.id.clone())
                .absolute(n.x, n.y)
                .size(n.w, n.h)
                .px(12.0)
                .gap(8.0)
                .center_y()
                .radius(27.0)
                .fill(c.layer_01)
                .border(
                    if is_sel { 2.0 } else { 1.5 },
                    if is_sel {
                        Color::srgb(0xf1ca00)
                    } else {
                        lb_color
                    },
                )
                .opacity(opacity)
                .cursor(rune::Cursor::Pointer)
                .role("button")
                .label(format!("Load balancer {}", lb.name))
                .on_press(move |app: &mut S| {
                    let st = get_mut(app);
                    st.selected = if st.selected.as_deref() == Some(node_id.as_str()) {
                        None
                    } else {
                        Some(node_id.clone())
                    };
                })
                .child(
                    el().size(8.0, 8.0)
                        .radius(4.0)
                        .fill(Color::srgb(0x10b981))
                        .shrink_by(0.0),
                )
                .child(
                    col()
                        .min_w(0.0)
                        .child(
                            text(lb.name)
                                .font(k.ty.small_medium)
                                .color(c.text_strong)
                                .truncate(),
                        )
                        .child(
                            text(format!("{} · {} backends", lb.ip, lb.server_ids.len()))
                                .font(k.ty.mono)
                                .color(c.text_muted)
                                .truncate(),
                        ),
                ),
            NodeKind::Server(srv) => {
                let pcol = level_color(srv.exposure_level);
                let dot = if srv.power == Power::On {
                    Color::srgb(0x10b981)
                } else {
                    Color::srgb(0xf43f5e)
                };
                let ip = srv
                    .public_ip
                    .as_deref()
                    .or(srv.private_ip.as_deref())
                    .unwrap_or("—");
                row()
                    .key(n.id.clone())
                    .absolute(n.x, n.y)
                    .size(n.w, n.h)
                    .radius(7.0)
                    .fill(c.layer_01)
                    .border(
                        if is_sel { 2.0 } else { 1.0 },
                        if is_sel {
                            Color::srgb(0xf1ca00)
                        } else {
                            c.border_base
                        },
                    )
                    .opacity(opacity)
                    .cursor(rune::Cursor::Pointer)
                    .role("button")
                    .label(format!("Server {} exposure {}", srv.name, srv.exposure))
                    .on_press(move |app: &mut S| {
                        let st = get_mut(app);
                        st.selected = if st.selected.as_deref() == Some(node_id.as_str()) {
                            None
                        } else {
                            Some(node_id.clone())
                        };
                    })
                    .child(el().w(5.0).h_full().fill(pcol).shrink_by(0.0))
                    .child(
                        col()
                            .grow(1.0)
                            .min_w(0.0)
                            .px(8.0)
                            .py(5.0)
                            .gap(2.0)
                            .child(
                                row()
                                    .gap(6.0)
                                    .center_y()
                                    .child(el().size(6.0, 6.0).radius(3.0).fill(dot).shrink_by(0.0))
                                    .child(
                                        text(srv.name.clone())
                                            .font(k.ty.small_medium)
                                            .color(c.text_strong)
                                            .truncate(),
                                    ),
                            )
                            .child(
                                row()
                                    .w_full()
                                    .center_y()
                                    .child(
                                        text(srv.exposure.clone())
                                            .font(k.ty.mono)
                                            .color(pcol)
                                            .truncate(),
                                    )
                                    .child(spacer())
                                    .child(
                                        text(ip.to_owned())
                                            .font(k.ty.mono)
                                            .color(c.text_faint)
                                            .single_line(),
                                    ),
                            ),
                    )
            }
        };
        world = world.child(node_el);
    }

    let canvas_el = Canvas::new(
        move |app: &mut S| &mut get_mut(app).zoom,
        [layout.width, layout.height],
        world,
    )
    .key("map-zoom-canvas")
    .label("Interactive network topology map")
    .padding(18.0)
    .min_scale(0.25)
    .max_scale(3.0)
    .build(&st.zoom, viewport_size);

    // Floating detail inspector for selected node
    let mut canvas_box = el()
        .key("map-canvas-box")
        .w_full()
        .grow(1.0)
        .min_h(200.0)
        .radius(k.radius.md)
        .fill(if dark {
            Color::srgb(0x161a1d)
        } else {
            Color::srgb(0xf4f6f8)
        })
        .border(1.0, c.border_weak)
        .clip_rounded(k.radius.md)
        .child(canvas_el);

    if let Some(sel_id) = sel
        && let Some(node) = layout.nodes.iter().find(|n| n.id == sel_id)
    {
        let panel = match &node.kind {
            NodeKind::Server(srv) => {
                let mut p = col()
                    .key("map-detail-panel")
                    .pin(None, Some(10.0), Some(10.0), None)
                    .w(230.0)
                    .padding(10.0)
                    .gap(6.0)
                    .radius(k.radius.md)
                    .fill(k.alpha(c.layer_01, 0.96))
                    .border(1.0, c.border_strong)
                    .child(
                        row()
                            .w_full()
                            .center_y()
                            .child(
                                text(srv.name.clone())
                                    .font(k.ty.body_medium)
                                    .color(c.text_strong)
                                    .truncate(),
                            )
                            .child(spacer())
                            .child(
                                Button::new("×")
                                    .variant(ButtonVariant::Ghost)
                                    .control_size(ControlSize::Mini)
                                    .on_press(move |app: &mut S| get_mut(app).selected = None)
                                    .build(k)
                                    .key("map-detail-close"),
                            ),
                    )
                    .child(detail_row(k, "Region", srv.region.clone()))
                    .child(detail_row(
                        k,
                        "Public IP",
                        srv.public_ip.clone().unwrap_or_else(|| "—".into()),
                    ))
                    .child(detail_row(
                        k,
                        "Private IP",
                        srv.private_ip.clone().unwrap_or_else(|| "—".into()),
                    ))
                    .child(detail_row(k, "Exposure", srv.exposure.clone()));
                if !srv.flags.is_empty() {
                    for fl in &srv.flags {
                        p = p.child(
                            Badge::new(fl.clone())
                                .variant(BadgeVariant::Warning)
                                .build(k),
                        );
                    }
                }
                p
            }
            NodeKind::Lb(lb) => col()
                .key("map-detail-panel")
                .pin(None, Some(10.0), Some(10.0), None)
                .w(230.0)
                .padding(10.0)
                .gap(6.0)
                .radius(k.radius.md)
                .fill(k.alpha(c.layer_01, 0.96))
                .border(1.0, c.border_strong)
                .child(
                    row()
                        .w_full()
                        .center_y()
                        .child(
                            text(lb.name)
                                .font(k.ty.body_medium)
                                .color(c.text_strong)
                                .truncate(),
                        )
                        .child(spacer())
                        .child(
                            Button::new("×")
                                .variant(ButtonVariant::Ghost)
                                .control_size(ControlSize::Mini)
                                .on_press(move |app: &mut S| get_mut(app).selected = None)
                                .build(k)
                                .key("map-detail-close"),
                        ),
                )
                .child(detail_row(k, "VIP", lb.ip.to_owned()))
                .child(detail_row(k, "Status", lb.status.to_owned()))
                .child(detail_row(k, "Protocols", lb.protocols.join(", ")))
                .child(detail_row(k, "Backends", lb.server_ids.len().to_string())),
            NodeKind::Internet => el(),
        };
        canvas_box = canvas_box.child(panel);
    }

    let status_line = row()
        .key("map-footer")
        .w_full()
        .gap(10.0)
        .center_y()
        .flex_wrap()
        .child(
            text(format!(
                "Drag to pan · Ctrl+wheel or +/− to zoom ({:.0}%) · Double-click to fit · Click node to inspect",
                st.zoom.scale() * 100.0
            ))
            .font(k.ty.small)
            .color(c.text_faint),
        )
        .child(spacer())
        .child(
            text(
                st.last_export
                    .clone()
                    .unwrap_or_else(|| "PNG export uses rune::svg_rgba_with_options (svg-text) + encode_png_rgba8".into()),
            )
            .font(k.ty.mono)
            .color(c.text_muted),
        );

    col()
        .key("map-root")
        .w_full()
        .h_full()
        .min_h(0.0)
        .gap(10.0)
        .child(toolbar)
        .child(canvas_box)
        .child(status_line)
}

fn detail_row(k: &Kit, label: &str, value: String) -> El {
    row()
        .w_full()
        .gap(8.0)
        .center_y()
        .child(
            text(label.to_owned())
                .font(k.ty.small)
                .color(k.c.text_muted),
        )
        .child(spacer())
        .child(text(value).font(k.ty.mono).color(k.c.text_strong))
}
