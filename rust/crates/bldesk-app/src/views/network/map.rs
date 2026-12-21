//! Network Map (`NetworkMap.tsx`) using `rune_kit::ZoomPan` + `Canvas` + Bezier edges
//! + bundled-font pure-Rust SVG/PNG export (zero OS font directory scanning!).
//!
//! Includes Spike 2 polish fix: clean spacing (`gap(10.0)`) between port exposure badge and IP
//! label on live server cards so they never abut.

use std::collections::{BTreeMap, BTreeSet};

use bldesk_core::api::schema::{LoadBalancerStatus, NetworkType, ResourceType};
use bldesk_core::firewall::{
    AuditCode, AuditLevel, FirewallRuleLike, NetworkV4, ServerNetworkInfo, audit_server,
    exposure_label, public_addresses_of, worst_level,
};
use bldesk_core::fleet::map_footer::card_footer;
use bldesk_core::fleet::network_map::{
    EdgeKind, GroupKind, Layout, MapLb, MapServer, MapVpc, NodeKind, layout_topology,
};
use bldesk_core::fleet::power_state::PowerState;
use rune::image::SvgRasterOptions;
use rune::{
    Color, Cursor, El, LineCap, Shape, TextEdit, canvas, col, el, encode_png_rgba8, row, spacer,
    svg_rgba_with_options, text,
};
use rune_kit::{
    Badge, BadgeVariant, Button, ButtonVariant, Canvas, ControlSize, Kit, Switch, TextInput,
    ZoomPan,
};

use crate::icons::{UiIcon, ui_icon};
use crate::state::{AppIntent, AppState, ServerTab};
use crate::theme::{self, ThemePalette};
use crate::views::network::firewall::FirewallViewState;

// Bundled fonts from `rust/crates/bldesk-app/assets/fonts/` — zero OS font scanning!
const BUNDLED_SANS: &[u8] = include_bytes!("../../../assets/fonts/DejaVuSans.ttf");
const BUNDLED_SANS_BOLD: &[u8] = include_bytes!("../../../assets/fonts/DejaVuSans-Bold.ttf");
const BUNDLED_MONO: &[u8] = include_bytes!("../../../assets/fonts/DejaVuSansMono.ttf");

struct CoreRuleRef(bldesk_core::firewall::FirewallRule);

impl FirewallRuleLike for CoreRuleRef {
    fn action(&self) -> Option<&str> {
        Some(self.0.action.as_str())
    }
    fn protocol(&self) -> Option<&str> {
        Some(self.0.protocol.as_str())
    }
    fn source_addresses(&self) -> Option<&[String]> {
        Some(&self.0.source_addresses)
    }
    fn destination_addresses(&self) -> Option<&[String]> {
        Some(&self.0.destination_addresses)
    }
    fn destination_ports(&self) -> Option<&[String]> {
        self.0.destination_ports.as_deref()
    }
    fn description(&self) -> Option<&str> {
        self.0.description.as_deref()
    }
}

pub struct NetworkMapState {
    pub zoom: ZoomPan,
    pub selected: Option<String>,
    pub show_public: bool,
    pub search: TextEdit,
    pub last_export: Option<String>,
}

impl Default for NetworkMapState {
    fn default() -> Self {
        Self {
            zoom: ZoomPan::new(),
            selected: None,
            show_public: false,
            search: TextEdit::new(""),
            last_export: None,
        }
    }
}

pub struct BuiltMap {
    pub layout: Layout,
    pub exposed_ssh: usize,
    pub server_count: usize,
    pub vpc_count: usize,
    pub lb_count: usize,
}

pub fn build_topology(state: &AppState) -> BuiltMap {
    let mut server_vpc: BTreeMap<i64, i64> = BTreeMap::new();
    let mut lb_vpc: BTreeMap<i64, i64> = BTreeMap::new();
    for (&vpc_id, members) in &state.fleet.vpc_members {
        for m in members {
            if let Ok(rid) = m.resource_id.to_string().parse::<i64>() {
                match m.resource_type {
                    ResourceType::Server => {
                        server_vpc.insert(rid, vpc_id);
                    }
                    ResourceType::LoadBalancer => {
                        lb_vpc.insert(rid, vpc_id);
                    }
                    _ => {}
                }
            }
        }
    }

    let mut account_ips = BTreeSet::new();
    for s in &state.fleet.servers {
        for n in &s.networks.v4 {
            account_ips.insert(n.ip_address.clone());
        }
    }

    let mut exposed_ssh = 0usize;
    let map_servers: Vec<MapServer> = state
        .fleet
        .servers
        .iter()
        .map(|s| {
            let mut v4_public = Vec::new();
            let mut v4_private = Vec::new();
            let mut net_v4 = Vec::new();
            for n in &s.networks.v4 {
                let nt = match n.r#type {
                    NetworkType::Public => {
                        v4_public.push(n.ip_address.clone());
                        "public"
                    }
                    NetworkType::Private => {
                        v4_private.push(n.ip_address.clone());
                        "private"
                    }
                };
                net_v4.push(NetworkV4 {
                    ip_address: n.ip_address.clone(),
                    network_type: nt.to_owned(),
                });
            }
            let pub_addrs = public_addresses_of(&ServerNetworkInfo {
                v4: Some(net_v4),
                failover_ips: s.failover_ips.clone(),
            });
            let (exposure, exposure_level, flags) = match state.fleet.server_firewalls.get(&s.id) {
                Some(api_rules) => {
                    let wraps: Vec<CoreRuleRef> = api_rules
                        .iter()
                        .map(|r| CoreRuleRef(FirewallViewState::api_to_core(r)))
                        .collect();
                    let audit = audit_server(Some(&wraps), &account_ips, pub_addrs.as_deref());
                    if audit.iter().any(|f| f.code == AuditCode::SshWorld) {
                        exposed_ssh += 1;
                    }
                    let exp = exposure_label(Some(&wraps), pub_addrs.as_deref());
                    let lvl = worst_level(&audit);
                    let flag_texts = audit.into_iter().map(|f| f.text).collect();
                    (exp, lvl, flag_texts)
                }
                None => ("?".to_owned(), None, Vec::new()),
            };
            let status_str = format!("{:?}", s.status).to_ascii_lowercase();
            let power = match status_str.as_str() {
                "active" => PowerState::On,
                "off" => PowerState::Off,
                _ => PowerState::Unknown,
            };
            MapServer {
                id: s.id,
                name: s.name.clone(),
                status: status_str,
                power,
                region: s.region.name.clone(),
                region_slug: s.region.slug.clone(),
                vpc_id: server_vpc.get(&s.id).copied().or(s.vpc_id),
                public_ip: v4_public.first().cloned(),
                private_ip: v4_private.first().cloned(),
                exposure,
                exposure_level,
                flags,
            }
        })
        .collect();

    let map_vpcs: Vec<MapVpc> = state
        .fleet
        .vpcs
        .iter()
        .map(|v| MapVpc {
            id: v.id,
            name: v.name.clone(),
            cidr: v.ip_range.clone(),
        })
        .collect();

    let map_lbs: Vec<MapLb> = state
        .fleet
        .load_balancers
        .iter()
        .map(|lb| {
            let status = match lb.status {
                LoadBalancerStatus::New => "new",
                LoadBalancerStatus::Active => "active",
                LoadBalancerStatus::Errored => "errored",
            }
            .to_owned();
            let protocols = lb
                .forwarding_rules
                .iter()
                .map(|r| match r.entry_protocol {
                    bldesk_core::api::schema::LoadBalancerRuleProtocol::Http => "http".to_owned(),
                    bldesk_core::api::schema::LoadBalancerRuleProtocol::Https => "https".to_owned(),
                })
                .collect();
            MapLb {
                id: lb.id,
                name: lb.name.clone(),
                ip: lb.ip.clone(),
                status,
                protocols,
                server_ids: lb.server_ids.clone(),
                region: lb
                    .region
                    .as_ref()
                    .map(|r| r.name.clone())
                    .unwrap_or_default(),
                vpc_id: lb_vpc.get(&lb.id).copied(),
            }
        })
        .collect();

    let server_count = map_servers.len();
    let vpc_count = map_vpcs.len();
    let lb_count = map_lbs.len();
    let layout = layout_topology(&map_servers, &map_vpcs, &map_lbs);
    BuiltMap {
        layout,
        exposed_ssh,
        server_count,
        vpc_count,
        lb_count,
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
        Some(AuditLevel::Red) => Color::srgb_u8(0xf4, 0x3f, 0x5e),
        Some(AuditLevel::Amber) => Color::srgb_u8(0xf5, 0x9e, 0x0b),
        Some(AuditLevel::Info) => Color::srgb_u8(0x0e, 0xa5, 0xe9),
        None => Color::srgb_u8(0x10, 0xb9, 0x81),
    }
}

/// Renders a standalone SVG document for the topology map.
pub fn render_svg_document(layout: &Layout, dark: bool, show_public: bool) -> String {
    let w = layout.width.ceil().max(1.0) as u32;
    let h = layout.height.ceil().max(1.0) as u32;
    let (
        bg,
        card_fill,
        card_stroke,
        fg,
        muted,
        vpc_fill,
        vpc_stroke,
        edge_brand,
        grid_col,
        vpc_label,
    ) = if dark {
        (
            "#1e2226", "#23272b", "#373b3e", "#f8f9fa", "#adb5bd", "#2b3035", "#017cb6", "#017cb6",
            "#2a2f35", "#4fb3e8",
        )
    } else {
        (
            "#f1f3f5", "#f8f9fa", "#ced4da", "#212529", "#6c757d", "#ffffff", "#017cb6", "#017cb6",
            "#dee2e6", "#017cb6",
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

    for g in &layout.groups {
        let (fill, stroke, dash) = match g.kind {
            GroupKind::Vpc => (vpc_fill, vpc_stroke, ""),
            GroupKind::NoVpc => ("none", "#6c757d", " stroke-dasharray=\"5 4\""),
        };
        s.push_str(&format!(
            "<rect x=\"{:.1}\" y=\"{:.1}\" width=\"{:.1}\" height=\"{:.1}\" rx=\"10\" fill=\"{fill}\" stroke=\"{stroke}\" stroke-width=\"1.5\"{dash}/>\n",
            g.x, g.y, g.w, g.h
        ));
        s.push_str(&format!(
            "<text x=\"{:.1}\" y=\"{:.1}\" fill=\"{vpc_label}\" font-family=\"DejaVu Sans\" font-size=\"11\" font-weight=\"700\">{}</text>\n",
            g.x + 14.0,
            g.y + 18.0,
            xml_escape(&g.label)
        ));
        if let Some(sub) = &g.sub {
            let sub_x = g.x + 14.0 + g.label.len() as f64 * 7.8 + 12.0;
            s.push_str(&format!(
                "<text x=\"{sub_x:.1}\" y=\"{:.1}\" fill=\"{muted}\" font-family=\"DejaVu Sans Mono\" font-size=\"10\">{}</text>\n",
                g.y + 18.0,
                xml_escape(sub)
            ));
        }
        for c in &g.columns {
            s.push_str(&format!(
                "<text x=\"{:.1}\" y=\"{:.1}\" fill=\"{muted}\" font-family=\"DejaVu Sans\" font-size=\"9.5\" font-weight=\"700\">{}</text>\n",
                c.x,
                g.y + 40.0,
                xml_escape(&c.region.to_ascii_uppercase())
            ));
            s.push_str(&format!(
                "<line x1=\"{:.1}\" y1=\"{:.1}\" x2=\"{:.1}\" y2=\"{:.1}\" stroke=\"#f1ca00\" stroke-width=\"2\"/>\n",
                c.x,
                g.y + 45.0,
                c.x + 24.0,
                g.y + 45.0
            ));
        }
    }

    for e in &layout.edges {
        if e.on_demand && !show_public {
            continue;
        }
        let (col, marker) = match e.kind {
            EdgeKind::Lb => (edge_brand, "url(#arr-lb)"),
            EdgeKind::Public if e.level == Some(AuditLevel::Red) => ("#f43f5e", "url(#arr-red)"),
            EdgeKind::Public => ("#6c757d", "url(#arr-grey)"),
        };
        s.push_str(&format!(
            "<path d=\"{}\" fill=\"none\" stroke=\"{col}\" stroke-width=\"1.6\" marker-end=\"{marker}\"/>\n",
            e.path
        ));
        if let Some(lbl) = &e.label {
            s.push_str(&format!(
                "<text x=\"{:.1}\" y=\"{:.1}\" text-anchor=\"middle\" fill=\"{col}\" font-family=\"DejaVu Sans Mono\" font-size=\"8.5\">{}</text>\n",
                e.lx,
                e.ly,
                xml_escape(lbl)
            ));
        }
    }

    for n in &layout.nodes {
        match n.kind {
            NodeKind::Internet => {
                s.push_str(&format!(
                    "<rect x=\"{:.1}\" y=\"{:.1}\" width=\"{:.1}\" height=\"{:.1}\" rx=\"22\" fill=\"#212529\" stroke=\"#495057\" stroke-width=\"1\"/>\n\
                     <circle cx=\"{:.1}\" cy=\"{:.1}\" r=\"10\" fill=\"none\" stroke=\"#f1ca00\" stroke-width=\"1.5\"/>\n\
                     <text x=\"{:.1}\" y=\"{:.1}\" fill=\"#adb5bd\" font-family=\"DejaVu Sans\" font-size=\"9.5\" font-weight=\"700\" transform=\"rotate(90 {:.1} {:.1})\">INTERNET</text>\n",
                    n.x,
                    n.y,
                    n.w,
                    n.h,
                    n.x + n.w * 0.5,
                    n.y + 28.0,
                    n.x + n.w * 0.5 - 3.0,
                    n.y + 62.0,
                    n.x + n.w * 0.5 - 3.0,
                    n.y + 62.0,
                ));
            }
            NodeKind::Lb => {
                if let Some(lb) = &n.lb {
                    let count = lb.server_ids.len();
                    let backend_lbl = if count == 1 { "backend" } else { "backends" };
                    let sub_text = format!("{} · {count} {backend_lbl}", lb.ip);
                    let max_chars = ((n.w - 48.0) / 5.9).max(10.0) as usize;
                    let sub_disp = if sub_text.chars().count() > max_chars {
                        let cut = max_chars.saturating_sub(1);
                        format!("{}…", sub_text.chars().take(cut).collect::<String>())
                    } else {
                        sub_text
                    };
                    s.push_str(&format!(
                        "<rect x=\"{:.1}\" y=\"{:.1}\" width=\"{:.1}\" height=\"{:.1}\" rx=\"27\" fill=\"{card_fill}\" stroke=\"{edge_brand}\" stroke-width=\"1.6\"/>\n\
                         <circle cx=\"{:.1}\" cy=\"{:.1}\" r=\"4.5\" fill=\"#10b981\"/>\n\
                         <text x=\"{:.1}\" y=\"{:.1}\" fill=\"{fg}\" font-family=\"DejaVu Sans\" font-size=\"12\" font-weight=\"700\">{}</text>\n\
                         <text x=\"{:.1}\" y=\"{:.1}\" fill=\"{muted}\" font-family=\"DejaVu Sans Mono\" font-size=\"9\">{}</text>\n",
                        n.x,
                        n.y,
                        n.w,
                        n.h,
                        n.x + 22.0,
                        n.y + n.h * 0.5,
                        n.x + 36.0,
                        n.y + 22.0,
                        xml_escape(&lb.name),
                        n.x + 36.0,
                        n.y + 38.0,
                        xml_escape(&sub_disp),
                    ));
                }
            }
            NodeKind::Server => {
                if let Some(srv) = &n.server {
                    let pcol = level_hex(srv.exposure_level);
                    let dot = if srv.power == PowerState::On {
                        "#10b981"
                    } else {
                        "#f43f5e"
                    };
                    let footer = card_footer(
                        &srv.exposure,
                        srv.public_ip.as_deref(),
                        srv.private_ip.as_deref(),
                        n.w,
                    );
                    s.push_str(&format!(
                        "<rect x=\"{:.1}\" y=\"{:.1}\" width=\"{:.1}\" height=\"{:.1}\" rx=\"7\" fill=\"{card_fill}\" stroke=\"{card_stroke}\" stroke-width=\"1\"/>\n\
                         <rect x=\"{:.1}\" y=\"{:.1}\" width=\"5\" height=\"{:.1}\" rx=\"2\" fill=\"{pcol}\"/>\n\
                         <circle cx=\"{:.1}\" cy=\"{:.1}\" r=\"3.5\" fill=\"{dot}\"/>\n\
                         <text x=\"{:.1}\" y=\"{:.1}\" fill=\"{fg}\" font-family=\"DejaVu Sans\" font-size=\"11.5\" font-weight=\"700\">{}</text>\n\
                         <text x=\"{:.1}\" y=\"{:.1}\" fill=\"{pcol}\" font-family=\"DejaVu Sans Mono\" font-size=\"9\" font-weight=\"700\">{}</text>\n\
                         <text x=\"{:.1}\" y=\"{:.1}\" text-anchor=\"end\" fill=\"{muted}\" font-family=\"DejaVu Sans Mono\" font-size=\"9\">{}</text>\n",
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
                        xml_escape(&footer.exposure),
                        n.x + n.w - 10.0,
                        n.y + n.h - 9.0,
                        xml_escape(&footer.addresses)
                    ));
                }
            }
        }
    }

    s.push_str("</svg>\n");
    s
}

/// Rasterizes SVG to PNG using the **bundled** fonts from `assets/fonts/` (`include_bytes!`).
/// Never scans system font directories — works identically on every OS!
pub fn rasterize_svg_to_png(svg: &str, max_side: u32) -> Result<(u32, u32, Vec<u8>), String> {
    let opts = SvgRasterOptions::new(max_side)
        .font_bytes(BUNDLED_SANS.to_vec())
        .font_bytes(BUNDLED_SANS_BOLD.to_vec())
        .font_bytes(BUNDLED_MONO.to_vec())
        .fallback_family("DejaVu Sans");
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
    let tip = [x2, y2];
    shape
        .line([x2 - 7.0, y2 - 3.5], tip, width, LineCap::Round, ink)
        .line([x2 - 7.0, y2 + 3.5], tip, width, LineCap::Round, ink)
}

pub fn view(
    state: &AppState,
    p: &ThemePalette,
    k: &Kit,
    viewport_size: [f32; 2],
    on_intent: fn(&mut AppState, AppIntent),
) -> El {
    let built = build_topology(state);
    let layout = &built.layout;
    let st = &state.network.map;
    let dark = p.dark;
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

    let subtitle = format!(
        "{} servers · {} VPC{} · {} load balancer{}{}",
        built.server_count,
        built.vpc_count,
        if built.vpc_count == 1 { "" } else { "s" },
        built.lb_count,
        if built.lb_count == 1 { "" } else { "s" },
        if built.exposed_ssh > 0 {
            format!(
                " · SSH reachable from the internet on {}",
                built.exposed_ssh
            )
        } else {
            String::new()
        }
    );

    let right_toolbar = row()
        .gap(6.0)
        .center_y()
        .flex_wrap()
        .child(
            TextInput::new(&st.search)
                .placeholder("Find a server or address")
                .width(Some(175.0))
                .on_edit(|app: &mut AppState| &mut app.network.map.search)
                .build(k)
                .key("map-search"),
        )
        .child(
            row()
                .px(8.0)
                .py(4.0)
                .gap(6.0)
                .center_y()
                .radius(6.0)
                .fill(p.surface)
                .border(1.0, p.border)
                .child(ui_icon(UiIcon::Globe, 13.0, p.text_muted))
                .child(
                    Switch::new(st.show_public)
                        .label("Public paths")
                        .on_toggle(|app: &mut AppState| {
                            let st = &mut app.network.map;
                            st.show_public = !st.show_public;
                        })
                        .build(k)
                        .key("map-public-toggle"),
                ),
        )
        .child(
            row()
                .gap(2.0)
                .child(
                    Button::new("−")
                        .variant(ButtonVariant::Outline)
                        .control_size(ControlSize::Small)
                        .on_press(move |app: &mut AppState| {
                            let st = &mut app.network.map;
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
                        .on_press(|app: &mut AppState| {
                            app.network.map.zoom.fit(&mut rune::Tx::default());
                        })
                        .build(k)
                        .key("map-zoom-fit"),
                )
                .child(
                    Button::new("+")
                        .variant(ButtonVariant::Outline)
                        .control_size(ControlSize::Small)
                        .on_press(move |app: &mut AppState| {
                            let st = &mut app.network.map;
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
            theme::secondary_icon_btn("map-export-svg", UiIcon::Download, "SVG", p).on_press(
                move |app: &mut AppState| {
                    let b = build_topology(app);
                    let svg = render_svg_document(&b.layout, app.dark, app.network.map.show_public);
                    app.network.map.last_export =
                        Some(format!("Prepared SVG ({} bytes)", svg.len()));
                    on_intent(
                        app,
                        AppIntent::ExportFile {
                            suggested_name: "bldesk-network-map.svg".to_owned(),
                            contents: svg.into_bytes(),
                        },
                    );
                },
            ),
        )
        .child(
            theme::secondary_icon_btn("map-export-png", UiIcon::Download, "PNG", p).on_press(
                move |app: &mut AppState| {
                    let b = build_topology(app);
                    let svg = render_svg_document(&b.layout, app.dark, app.network.map.show_public);
                    match rasterize_svg_to_png(&svg, 1600) {
                        Ok((w, h, png)) => {
                            app.network.map.last_export =
                                Some(format!("Prepared PNG ({w}×{h}, {} bytes)", png.len()));
                            on_intent(
                                app,
                                AppIntent::ExportFile {
                                    suggested_name: "bldesk-network-map.png".to_owned(),
                                    contents: png,
                                },
                            );
                        }
                        Err(e) => {
                            app.network.map.last_export = Some(e.clone());
                            on_intent(
                                app,
                                AppIntent::NotifyFailure {
                                    title: "Could not export the network map".to_owned(),
                                    detail: e,
                                },
                            );
                        }
                    }
                },
            ),
        )
        .child(
            theme::help_link_btn("map-help", "map", p).on_press(move |app: &mut AppState| {
                on_intent(app, AppIntent::OpenHelp("map".to_owned()));
            }),
        );

    let toolbar = theme::page_header(
        UiIcon::Waypoints,
        "Network Map",
        None,
        Some(&subtitle),
        Some(right_toolbar),
        p,
    )
    .key("map-toolbar");

    let node_pos: BTreeMap<&str, (f32, f32, f32, f32)> = layout
        .nodes
        .iter()
        .map(|n| {
            (
                n.id.as_str(),
                (n.x as f32, n.y as f32, n.w as f32, n.h as f32),
            )
        })
        .collect();

    let mut edge_shape = Shape::new();
    let lb_color = Color::srgb_u8(0x29, 0x97, 0xd8);
    for e in &layout.edges {
        let is_active = sel.is_some_and(|s| e.from == s || e.to == s);
        if e.on_demand && !st.show_public && !is_active {
            continue;
        }
        let Some(&(fx, fy, fw, fh)) = node_pos.get(e.from.as_str()) else {
            continue;
        };
        let Some(&(tx, ty, _, th)) = node_pos.get(e.to.as_str()) else {
            continue;
        };
        let dim = sel.is_some() && !is_active;
        let base_ink = match e.kind {
            EdgeKind::Lb => lb_color,
            EdgeKind::Public if e.level == Some(AuditLevel::Red) => {
                Color::srgb_u8(0xf4, 0x3f, 0x5e)
            }
            EdgeKind::Public if e.level == Some(AuditLevel::Amber) => {
                Color::srgb_u8(0xf5, 0x9e, 0x0b)
            }
            EdgeKind::Public => k.c.text_faint,
        };
        let ink = if dim { base_ink.alpha(0.18) } else { base_ink };
        edge_shape = cubic_polyline(
            edge_shape,
            fx + fw,
            fy + fh * 0.5,
            tx,
            ty + th * 0.5,
            if is_active { 2.2 } else { 1.5 },
            ink,
        );
    }

    let world_w = layout.width as f32;
    let world_h = layout.height as f32;
    let canvas_bg = if dark {
        Color::srgb_u8(0x1e, 0x22, 0x26)
    } else {
        Color::srgb_u8(0xf1, 0xf3, 0xf5)
    };
    let grid_ink = if dark {
        Color::srgb_u8(0x2a, 0x2f, 0x35)
    } else {
        Color::srgb_u8(0xde, 0xe2, 0xe6)
    };
    let mut grid_shape = Shape::new();
    let step = 24.0f32;
    let mut gx = 0.0f32;
    while gx <= world_w {
        grid_shape = grid_shape.line([gx, 0.0], [gx, world_h], 1.0, LineCap::Butt, grid_ink);
        gx += step;
    }
    let mut gy = 0.0f32;
    while gy <= world_h {
        grid_shape = grid_shape.line([0.0, gy], [world_w, gy], 1.0, LineCap::Butt, grid_ink);
        gy += step;
    }
    let mut world = el()
        .key("map-world")
        .size(world_w, world_h)
        .fill(canvas_bg)
        .child(
            canvas(grid_shape.view_box(world_w, world_h))
                .key("map-grid")
                .absolute(0.0, 0.0)
                .size(world_w, world_h)
                .a11y_hidden(),
        );

    for g in &layout.groups {
        let is_vpc = g.kind == GroupKind::Vpc;
        let fill = if is_vpc {
            p.surface.alpha(if dark { 0.92 } else { 0.96 })
        } else {
            Color::TRANSPARENT
        };
        let border = if is_vpc {
            p.brand_blue
        } else {
            k.c.border_strong
        };
        let mut g_el = el()
            .key(g.id.clone())
            .absolute(g.x as f32, g.y as f32)
            .size(g.w as f32, g.h as f32)
            .radius(10.0)
            .fill(fill)
            .border(1.5, border)
            .child(
                row()
                    .absolute(14.0, 7.0)
                    .gap(8.0)
                    .center_y()
                    .child(text(g.label.clone()).font(theme::font::LABEL).color(p.link))
                    .child(
                        text(g.sub.clone().unwrap_or_default())
                            .font(k.ty.mono)
                            .color(p.text_dim),
                    ),
            );
        for c in &g.columns {
            g_el = g_el.child(
                col()
                    .absolute((c.x - g.x) as f32, 29.0)
                    .gap(2.0)
                    .child(
                        text(c.region.to_ascii_uppercase())
                            .font(k.ty.small_medium)
                            .color(k.c.text_muted),
                    )
                    .child(el().w(24.0).h(2.0).fill(Color::srgb_u8(0xf1, 0xca, 0x00))),
            );
        }
        world = world.child(g_el);
    }

    world = world.child(
        canvas(edge_shape.view_box(world_w, world_h))
            .key("map-edges")
            .absolute(0.0, 0.0)
            .size(world_w, world_h)
            .a11y_hidden(),
    );

    for n in &layout.nodes {
        let is_sel = sel == Some(n.id.as_str());
        let matches = query.is_empty()
            || match n.kind {
                NodeKind::Server => n.server.as_ref().is_some_and(|srv| {
                    srv.name.to_ascii_lowercase().contains(&query)
                        || srv.public_ip.as_deref().unwrap_or("").contains(&query)
                        || srv.private_ip.as_deref().unwrap_or("").contains(&query)
                        || srv.exposure.to_ascii_lowercase().contains(&query)
                }),
                NodeKind::Lb => n.lb.as_ref().is_some_and(|lb| {
                    lb.name.to_ascii_lowercase().contains(&query) || lb.ip.contains(&query)
                }),
                NodeKind::Internet => true,
            };
        let dim =
            (sel.is_some() && !related.contains(&n.id) && n.kind != NodeKind::Internet) || !matches;
        let opacity = if dim { 0.28 } else { 1.0 };
        let node_id = n.id.clone();

        let node_el = match n.kind {
            NodeKind::Internet => {
                let mut stack = col().gap(1.0).center();
                for ch in "INTERNET".chars() {
                    stack = stack.child(
                        text(ch.to_string())
                            .font(theme::font::TINY)
                            .color(Color::srgb_u8(0xad, 0xb5, 0xbd)),
                    );
                }
                col()
                    .key(n.id.clone())
                    .absolute(n.x as f32, n.y as f32)
                    .size(n.w as f32, n.h as f32)
                    .radius(22.0)
                    .fill(Color::srgb_u8(0x14, 0x17, 0x1a))
                    .border(1.0, Color::srgb_u8(0x49, 0x50, 0x57))
                    .pt(14.0)
                    .gap(12.0)
                    .items_center()
                    .child(ui_icon(UiIcon::Globe, 18.0, p.brand_gold))
                    .child(stack)
            }
            NodeKind::Lb => {
                let lb = n.lb.as_ref().expect("lb node");
                row()
                    .key(n.id.clone())
                    .absolute(n.x as f32, n.y as f32)
                    .size(n.w as f32, n.h as f32)
                    .px(14.0)
                    .gap(8.0)
                    .center_y()
                    .radius(27.0)
                    .clip_rounded(27.0)
                    .fill(p.surface_alt)
                    .border(
                        if is_sel { 2.0 } else { 1.5 },
                        if is_sel { p.brand_gold } else { lb_color },
                    )
                    .opacity(opacity)
                    .cursor(Cursor::Pointer)
                    .role("button")
                    .label(format!("Load balancer {}", lb.name))
                    .on_press(move |app: &mut AppState| {
                        let st = &mut app.network.map;
                        st.selected = if st.selected.as_deref() == Some(node_id.as_str()) {
                            None
                        } else {
                            Some(node_id.clone())
                        };
                    })
                    .child(theme::status_dot(p.success, 8.0))
                    .child(
                        col()
                            .grow(1.0)
                            .shrink()
                            .min_w(0.0)
                            .child(
                                text(lb.name.clone())
                                    .font(theme::font::LABEL)
                                    .color(p.text)
                                    .truncate(),
                            )
                            .child(
                                text(format!(
                                    "{} · {} {}",
                                    lb.ip,
                                    lb.server_ids.len(),
                                    if lb.server_ids.len() == 1 {
                                        "backend"
                                    } else {
                                        "backends"
                                    }
                                ))
                                .font(k.ty.small)
                                .color(p.text_muted)
                                .truncate(),
                            ),
                    )
            }
            NodeKind::Server => {
                let srv = n.server.as_ref().expect("server node");
                let pcol = level_color(srv.exposure_level);
                let dot = if srv.power == PowerState::On {
                    Color::srgb_u8(0x10, 0xb9, 0x81)
                } else {
                    Color::srgb_u8(0xf4, 0x3f, 0x5e)
                };
                // Polish fix from Spike 2: explicit card_footer sizing + gap(10.0) so port badge
                // and IP label never abut on live server cards!
                let footer = card_footer(
                    &srv.exposure,
                    srv.public_ip.as_deref(),
                    srv.private_ip.as_deref(),
                    n.w,
                );
                let badge_bg = pcol.alpha(0.16);
                row()
                    .key(n.id.clone())
                    .absolute(n.x as f32, n.y as f32)
                    .size(n.w as f32, n.h as f32)
                    .radius(7.0)
                    .clip_rounded(7.0)
                    .fill(p.surface_alt)
                    .border(
                        if is_sel { 2.0 } else { 1.0 },
                        if is_sel { p.brand_blue } else { p.border },
                    )
                    .opacity(opacity)
                    .cursor(Cursor::Pointer)
                    .role("button")
                    .label(format!("Server {} exposure {}", srv.name, srv.exposure))
                    .on_press(move |app: &mut AppState| {
                        let st = &mut app.network.map;
                        st.selected = if st.selected.as_deref() == Some(node_id.as_str()) {
                            None
                        } else {
                            Some(node_id.clone())
                        };
                    })
                    .child(el().w(4.0).h_full().fill(pcol).shrink_by(0.0))
                    .child(
                        col()
                            .grow(1.0)
                            .min_w(0.0)
                            .px(9.0)
                            .py(5.0)
                            .gap(3.0)
                            .child(
                                row()
                                    .gap(6.0)
                                    .center_y()
                                    .child(theme::status_dot(dot, 6.0))
                                    .child(
                                        text(srv.name.clone())
                                            .font(theme::font::LABEL)
                                            .color(p.text)
                                            .truncate(),
                                    ),
                            )
                            .child(
                                row()
                                    .w_full()
                                    .gap(10.0)
                                    .center_y()
                                    .child(
                                        el().px(4.0)
                                            .py(1.0)
                                            .radius(3.0)
                                            .fill(badge_bg)
                                            .shrink()
                                            .child(
                                                text(footer.exposure)
                                                    .font(k.ty.mono)
                                                    .color(pcol)
                                                    .single_line(),
                                            ),
                                    )
                                    .child(spacer())
                                    .child(
                                        text(footer.addresses)
                                            .font(k.ty.mono)
                                            .color(p.text_dim)
                                            .single_line(),
                                    ),
                            ),
                    )
            }
        };
        world = world.child(node_el);
    }

    let canvas_el = Canvas::new(
        |app: &mut AppState| &mut app.network.map.zoom,
        [world_w, world_h],
        world,
    )
    .key("map-zoom-canvas")
    .label("Interactive network topology map")
    .padding(18.0)
    .min_scale(0.25)
    .max_scale(3.0)
    .build(&st.zoom, viewport_size);

    let mut canvas_box = el()
        .key("map-canvas-box")
        .w_full()
        .grow(1.0)
        .min_h(220.0)
        .radius(k.radius.md)
        .fill(canvas_bg)
        .border(1.0, p.border)
        .clip_rounded(k.radius.md)
        .child(canvas_el);

    if let Some(sel_id) = sel
        && let Some(node) = layout.nodes.iter().find(|n| n.id == sel_id)
    {
        if let Some(srv) = &node.server {
            let sid = srv.id;
            let mut panel = col()
                .key("map-detail-panel")
                .pin(None, Some(10.0), Some(10.0), None)
                .w(248.0)
                .padding(12.0)
                .gap(6.0)
                .radius(k.radius.md)
                .fill(k.alpha(p.surface, 0.96))
                .border(1.0, p.border)
                .child(
                    row()
                        .w_full()
                        .center_y()
                        .child(
                            text(srv.name.clone())
                                .font(k.ty.body_medium)
                                .color(p.text)
                                .truncate(),
                        )
                        .child(spacer())
                        .child(
                            Button::new("×")
                                .variant(ButtonVariant::Ghost)
                                .control_size(ControlSize::Mini)
                                .on_press(|app: &mut AppState| app.network.map.selected = None)
                                .build(k)
                                .key("map-detail-close"),
                        ),
                )
                .child(theme::key_value_row("Region", &srv.region, p))
                .child(theme::key_value_row(
                    "Public IPv4",
                    srv.public_ip.as_deref().unwrap_or("—"),
                    p,
                ))
                .child(theme::key_value_row(
                    "Private IPv4",
                    srv.private_ip.as_deref().unwrap_or("—"),
                    p,
                ))
                .child(theme::key_value_row("Reachable", &srv.exposure, p));
            for fl in &srv.flags {
                panel = panel.child(
                    Badge::new(fl.clone())
                        .variant(BadgeVariant::Warning)
                        .build(k),
                );
            }
            panel = panel.child(
                row()
                    .w_full()
                    .gap(6.0)
                    .pt(4.0)
                    .child(
                        Button::new("Open")
                            .variant(ButtonVariant::Contrast)
                            .control_size(ControlSize::Small)
                            .on_press(move |app: &mut AppState| {
                                on_intent(app, AppIntent::OpenServer(sid, ServerTab::Overview));
                            })
                            .build(k)
                            .key("map-inspector-open"),
                    )
                    .child(
                        Button::new("SSH")
                            .variant(ButtonVariant::Outline)
                            .control_size(ControlSize::Small)
                            .on_press(move |app: &mut AppState| {
                                on_intent(app, AppIntent::OpenSsh(sid));
                            })
                            .build(k)
                            .key("map-inspector-ssh"),
                    ),
            );
            canvas_box = canvas_box.child(panel);
        } else if let Some(lb) = &node.lb {
            let panel = col()
                .key("map-detail-panel")
                .pin(None, Some(10.0), Some(10.0), None)
                .w(248.0)
                .padding(12.0)
                .gap(6.0)
                .radius(k.radius.md)
                .fill(k.alpha(p.surface, 0.96))
                .border(1.0, p.border)
                .child(
                    row()
                        .w_full()
                        .center_y()
                        .child(
                            text(lb.name.clone())
                                .font(k.ty.body_medium)
                                .color(p.text)
                                .truncate(),
                        )
                        .child(spacer())
                        .child(
                            Button::new("×")
                                .variant(ButtonVariant::Ghost)
                                .control_size(ControlSize::Mini)
                                .on_press(|app: &mut AppState| app.network.map.selected = None)
                                .build(k)
                                .key("map-detail-close"),
                        ),
                )
                .child(theme::key_value_row("Status", &lb.status, p))
                .child(theme::key_value_row("Address", &lb.ip, p))
                .child(theme::key_value_row(
                    "Entry",
                    if lb.protocols.is_empty() {
                        "no forwarding rules".to_owned()
                    } else {
                        lb.protocols.join(", ")
                    },
                    p,
                ))
                .child(theme::key_value_row(
                    "Backends",
                    lb.server_ids.len().to_string(),
                    p,
                ));
            canvas_box = canvas_box.child(panel);
        }
    }

    let legend_pill = |dot: Color, label: &'static str| {
        row()
            .gap(5.0)
            .center_y()
            .shrink()
            .child(el().size(7.0, 7.0).radius(2.0).fill(dot).shrink())
            .child(text(label).font(theme::font::SMALL).color(p.text_muted))
    };
    let footer = row()
        .key("map-footer")
        .w_full()
        .px(12.0)
        .py(7.0)
        .gap(14.0)
        .center_y()
        .flex_wrap()
        .radius(6.0)
        .fill(p.surface)
        .border(1.0, p.border)
        .child(legend_pill(p.success, "reachable ports"))
        .child(legend_pill(p.danger, "admin port open to the world"))
        .child(legend_pill(p.warning, "no rules / shadowed"))
        .child(
            row()
                .gap(5.0)
                .center_y()
                .shrink()
                .child(el().w(14.0).h(2.0).fill(lb_color).shrink())
                .child(
                    text("load balancer → backend")
                        .font(theme::font::SMALL)
                        .color(p.text_muted),
                ),
        )
        .child(spacer())
        .child(
            text(if let Some(exp) = &st.last_export {
                exp.clone()
            } else {
                format!(
                    "drag to pan · Ctrl + wheel to zoom ({:.0}%) · click a node",
                    st.zoom.scale() * 100.0
                )
            })
            .font(theme::font::SMALL)
            .color(p.text_dim),
        );

    col()
        .key("map-page")
        .w_full()
        .h_full()
        .min_h(0.0)
        .padding(18.0)
        .gap(12.0)
        .fill(p.bg)
        .child(toolbar)
        .child(canvas_box)
        .child(footer)
}
