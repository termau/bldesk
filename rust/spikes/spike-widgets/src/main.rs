//! Phase 1 Spike 2: Complex UI Widgets in Rune.
//!
//! Demonstrates all 5 complex BLDesk surfaces with fictional fixture data:
//! 1. Firewall Rule Editor (`SortableList` + `with_handle` drag reorder + Save diff)
//! 2. Fleet Matrix Table (`Table` + `scroll_wide` + `frozen_columns(2)` + audit flags)
//! 3. Network Map (`ZoomPan` + `Canvas` + VPC/region topology + SVG & PNG export)
//! 4. Usage Charts (`LineChart` + `BarChart` + hover readouts + Day/Week/Month/Year)
//! 5. Bundled Help Pages (`Markdown` + front matter strip + search + highlights + cross-links)

#![forbid(unsafe_code)]

mod firewall_editor;
mod firewall_logic;
mod fleet_matrix;
mod help_view;
mod model;
mod network_map;
mod usage_charts;

use bldesk_core::{ZOOM_DEFAULT, ZOOM_MAX, ZOOM_MIN};
use firewall_editor::FirewallEditorState;
use fleet_matrix::FleetMatrixState;
use help_view::HelpState;
use model::{default_editor_rules, fixture_lbs, fixture_servers, fixture_vpcs};
use network_map::NetworkMapState;
use rune::{App, AppSpec, Cx, El, Key, KeyEvent, col, el, row, spacer, text};
use rune_kit::{Badge, BadgeVariant, Button, ButtonVariant, ControlSize, Kit};
use usage_charts::UsageChartsState;

const APP_ID: &str = "au.com.binarylane.bldesk-rune-spike-widgets";
const APP_TITLE: &str = "BLDesk Spike: Complex UI Widgets";

const ZOOM_STEPS: [f32; 4] = [0.80, 1.00, 1.25, 1.50];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpikeTab {
    Firewall,
    Matrix,
    Map,
    Charts,
    Help,
}

impl SpikeTab {
    pub const ALL: [SpikeTab; 5] = [
        SpikeTab::Firewall,
        SpikeTab::Matrix,
        SpikeTab::Map,
        SpikeTab::Charts,
        SpikeTab::Help,
    ];

    pub fn key(self) -> &'static str {
        match self {
            SpikeTab::Firewall => "nav-firewall",
            SpikeTab::Matrix => "nav-matrix",
            SpikeTab::Map => "nav-map",
            SpikeTab::Charts => "nav-charts",
            SpikeTab::Help => "nav-help",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            SpikeTab::Firewall => "Firewall Editor",
            SpikeTab::Matrix => "Fleet Matrix",
            SpikeTab::Map => "Network Map",
            SpikeTab::Charts => "Usage Charts",
            SpikeTab::Help => "Help Pages",
        }
    }

    pub fn compact_label(self) -> &'static str {
        match self {
            SpikeTab::Firewall => "Rules",
            SpikeTab::Matrix => "Matrix",
            SpikeTab::Map => "Map",
            SpikeTab::Charts => "Charts",
            SpikeTab::Help => "Help",
        }
    }
}

pub struct State {
    pub tab: SpikeTab,
    pub dark: bool,
    pub zoom: f32,
    pub firewall: FirewallEditorState,
    pub matrix: FleetMatrixState,
    pub map: NetworkMapState,
    pub charts: UsageChartsState,
    pub help: HelpState,
}

impl Default for State {
    fn default() -> Self {
        let servers = fixture_servers();
        let vpcs = fixture_vpcs();
        let lbs = fixture_lbs();
        Self {
            tab: SpikeTab::Firewall,
            dark: true,
            zoom: ZOOM_DEFAULT,
            firewall: FirewallEditorState::new(default_editor_rules()),
            matrix: FleetMatrixState::new(servers.clone()),
            map: NetworkMapState::new(servers, vpcs, lbs),
            charts: UsageChartsState::default(),
            help: HelpState::default(),
        }
    }
}

impl State {
    pub fn set_zoom(&mut self, z: f32) {
        self.zoom = z.clamp(ZOOM_MIN, ZOOM_MAX);
    }

    pub fn step_zoom(&mut self, dir: i32) {
        let cur = self.zoom;
        let next = if dir > 0 {
            ZOOM_STEPS
                .iter()
                .copied()
                .find(|&s| s > cur + 0.01)
                .unwrap_or(ZOOM_MAX)
        } else {
            ZOOM_STEPS
                .iter()
                .rev()
                .copied()
                .find(|&s| s < cur - 0.01)
                .unwrap_or(ZOOM_MIN)
        };
        self.set_zoom(next);
    }
}

fn view(s: &State, cx: &mut Cx<State>) -> El {
    cx.zoom(s.zoom);
    let win_size = cx.window_size();
    let k = Kit::neutral(s.dark);
    let c = &k.c;
    // Match BLDesk's compact threshold: narrow window at 150% uses compact top nav strip.
    let compact = win_size.0 < 768.0;
    let mut layer = Vec::new();

    // Estimate canvas viewport for NetworkMap's ZoomPan measure
    let sidebar_w = if compact { 0.0 } else { 184.0 };
    let top_h = if compact { 96.0 } else { 52.0 };
    let map_vp = [
        (win_size.0 - sidebar_w - 40.0).max(280.0),
        (win_size.1 - top_h - 110.0).max(200.0),
    ];

    let top_bar = row()
        .key("top-bar")
        .w_full()
        .px(14.0)
        .py(8.0)
        .gap(8.0)
        .center_y()
        .fill(c.layer_01)
        .border_sides([0.0, 0.0, 1.0, 0.0], c.border_base)
        .child(
            text("BLDesk Rune · Spike 2")
                .key("app-title")
                .role("heading")
                .level(1)
                .font(k.ty.body_medium)
                .color(c.text_strong)
                .single_line(),
        )
        .child(
            Badge::new(if compact { "compact" } else { "desktop" })
                .variant(BadgeVariant::Subtle)
                .build(&k),
        )
        .child(spacer())
        .child(
            row()
                .key("zoom-controls")
                .gap(3.0)
                .center_y()
                .child(
                    Button::new("−")
                        .variant(ButtonVariant::Ghost)
                        .control_size(ControlSize::Mini)
                        .on_press(|st: &mut State| st.step_zoom(-1))
                        .build(&k)
                        .key("zoom-out"),
                )
                .child(
                    Badge::new(format!("{:.0}%", s.zoom * 100.0))
                        .variant(BadgeVariant::Accent)
                        .build(&k)
                        .key("zoom-readout"),
                )
                .child(
                    Button::new("+")
                        .variant(ButtonVariant::Ghost)
                        .control_size(ControlSize::Mini)
                        .on_press(|st: &mut State| st.step_zoom(1))
                        .build(&k)
                        .key("zoom-in"),
                )
                .child(
                    Button::new("100%")
                        .variant(ButtonVariant::Ghost)
                        .control_size(ControlSize::Mini)
                        .on_press(|st: &mut State| st.set_zoom(1.0))
                        .build(&k)
                        .key("zoom-reset"),
                )
                .child(
                    Button::new(if s.dark { "Light" } else { "Dark" })
                        .variant(ButtonVariant::Outline)
                        .control_size(ControlSize::Mini)
                        .on_press(|st: &mut State| st.dark = !st.dark)
                        .build(&k)
                        .key("theme-toggle"),
                ),
        );

    let active_content = match s.tab {
        SpikeTab::Firewall => firewall_editor::view(
            s,
            |app| &app.firewall,
            |app| &mut app.firewall,
            &k,
            &mut layer,
        ),
        SpikeTab::Matrix => fleet_matrix::view(s, |app| &app.matrix, |app| &mut app.matrix, &k),
        SpikeTab::Map => {
            network_map::view(s, |app| &app.map, |app| &mut app.map, &k, s.dark, map_vp)
        }
        SpikeTab::Charts => usage_charts::view(s, |app| &app.charts, |app| &mut app.charts, &k),
        SpikeTab::Help => help_view::view(s, |app| &app.help, |app| &mut app.help, &k),
    };

    let content_pane = el()
        .key("content-pane")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .min_h(0.0)
        .padding(14.0)
        .child(active_content);

    let shell = if compact {
        let mut strip = row()
            .key("compact-nav")
            .w_full()
            .px(10.0)
            .py(6.0)
            .gap(6.0)
            .center_y()
            .scroll_x()
            .fill(c.layer_01)
            .border_sides([0.0, 0.0, 1.0, 0.0], c.border_base);
        for t in SpikeTab::ALL {
            strip = strip.child(
                Button::new(t.compact_label())
                    .variant(if s.tab == t {
                        ButtonVariant::Contrast
                    } else {
                        ButtonVariant::Ghost
                    })
                    .control_size(ControlSize::Small)
                    .on_press(move |app: &mut State| app.tab = t)
                    .build(&k)
                    .key(t.key()),
            );
        }
        col()
            .key("root-shell")
            .w_full()
            .h_full()
            .min_h(0.0)
            .fill(c.bg_base)
            .child(top_bar)
            .child(strip)
            .child(content_pane)
    } else {
        let mut nav_items = col()
            .key("sidebar-nav-scroll")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .scroll(rune::ScrollSpec::default())
            .gap(4.0);
        for t in SpikeTab::ALL {
            nav_items = nav_items.child(
                Button::new(t.label())
                    .variant(if s.tab == t {
                        ButtonVariant::Contrast
                    } else {
                        ButtonVariant::Ghost
                    })
                    .control_size(ControlSize::Regular)
                    .on_press(move |app: &mut State| app.tab = t)
                    .build(&k)
                    .w_full()
                    .key(t.key()),
            );
        }
        let sidebar = col()
            .key("sidebar")
            .w(184.0)
            .h_full()
            .min_h(0.0)
            .padding(10.0)
            .gap(8.0)
            .fill(c.layer_01)
            .border_sides([0.0, 1.0, 0.0, 0.0], c.border_base)
            .child(
                text("WIDGET SURFACES")
                    .font(k.ty.small_medium)
                    .color(c.text_faint)
                    .px(6.0),
            )
            .child(nav_items)
            .child(
                col()
                    .key("sidebar-footer")
                    .w_full()
                    .pt(8.0)
                    .gap(2.0)
                    .border_sides([1.0, 0.0, 0.0, 0.0], c.border_muted)
                    .child(
                        text("Fictional fixtures")
                            .font(k.ty.small)
                            .color(c.text_faint),
                    )
                    .child(text("Ctrl +/−/0 zoom").font(k.ty.mono).color(c.text_faint)),
            );
        col()
            .key("root-shell")
            .w_full()
            .h_full()
            .min_h(0.0)
            .fill(c.bg_base)
            .child(top_bar)
            .child(
                row()
                    .w_full()
                    .grow(1.0)
                    .min_h(0.0)
                    .child(sidebar)
                    .child(content_pane),
            )
    };

    rune_kit::root(shell, layer)
}

fn on_key(s: &mut State, ev: &KeyEvent, _tx: &mut rune::Tx) -> bool {
    let primary = ev.mods.ctrl || ev.mods.cmd;
    if !primary {
        return false;
    }
    match &ev.key {
        Key::Command('=') | Key::Command('+') => {
            s.step_zoom(1);
            true
        }
        Key::Command('-') => {
            s.step_zoom(-1);
            true
        }
        Key::Command('0') => {
            s.set_zoom(1.0);
            true
        }
        Key::Text(t) if t == "=" || t == "+" => {
            s.step_zoom(1);
            true
        }
        Key::Text(t) if t == "-" => {
            s.step_zoom(-1);
            true
        }
        Key::Text(t) if t == "0" => {
            s.set_zoom(1.0);
            true
        }
        _ => false,
    }
}

fn build_app() -> App<State> {
    rune::set_app_id(APP_ID);
    App::new(AppSpec::<State> {
        scenes: &[
            ("firewall", |s| s.tab = SpikeTab::Firewall),
            ("firewall-150", |s| {
                s.tab = SpikeTab::Firewall;
                s.set_zoom(1.50);
            }),
            ("matrix", |s| s.tab = SpikeTab::Matrix),
            ("matrix-150", |s| {
                s.tab = SpikeTab::Matrix;
                s.set_zoom(1.50);
            }),
            ("matrix-80", |s| {
                s.tab = SpikeTab::Matrix;
                s.set_zoom(0.80);
            }),
            ("matrix-scrolled", |s| {
                s.tab = SpikeTab::Matrix;
                s.matrix.scroll_x_by(480.0);
            }),
            ("map", |s| {
                s.tab = SpikeTab::Map;
                s.map.selected = None;
            }),
            ("map-selected", |s| {
                s.tab = SpikeTab::Map;
                s.map.selected = Some("s1".to_owned());
            }),
            ("map-public", |s| {
                s.tab = SpikeTab::Map;
                s.map.selected = None;
                s.map.show_public = true;
            }),
            ("map-150", |s| {
                s.tab = SpikeTab::Map;
                s.set_zoom(1.50);
            }),
            ("charts", |s| s.tab = SpikeTab::Charts),
            ("charts-week", |s| {
                s.tab = SpikeTab::Charts;
                s.charts.range = usage_charts::TimeRange::Week;
            }),
            ("charts-125", |s| {
                s.tab = SpikeTab::Charts;
                s.set_zoom(1.25);
            }),
            ("help", |s| s.tab = SpikeTab::Help),
            ("help-table", |s| {
                s.tab = SpikeTab::Help;
                s.help.active_slug = "table-demo".to_owned();
            }),
            ("help-search", |s| {
                s.tab = SpikeTab::Help;
                s.help.query = rune::TextEdit::new("port 22");
            }),
            ("help-150", |s| {
                s.tab = SpikeTab::Help;
                s.set_zoom(1.50);
            }),
        ],
        on_key: Some(on_key),
        ..AppSpec::new(APP_TITLE, (1280.0, 840.0), State::default, view)
    })
    .strict_keys(true)
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--export-map") {
        let dir = args
            .windows(2)
            .find(|w| w[0] == "--export-map")
            .map(|w| std::path::PathBuf::from(&w[1]))
            .unwrap_or_else(NetworkMapState::default_export_dir);
        let _ = std::fs::create_dir_all(&dir);
        let mut st = NetworkMapState::new(fixture_servers(), fixture_vpcs(), fixture_lbs());
        let svg_path = dir.join("network-map.svg");
        let png_path = dir.join("network-map.png");
        let svg_bytes = st
            .export_svg_to(&svg_path, true)
            .expect("SVG export should succeed");
        let (pw, ph, png_bytes) = st
            .export_png_to(&png_path, true)
            .expect("PNG export should succeed");
        println!(
            "EXPORT OK svg={} ({svg_bytes} bytes) png={} ({pw}x{ph}, {png_bytes} bytes)",
            svg_path.display(),
            png_path.display()
        );
        return;
    }
    build_app().run();
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::Env;

    fn has_key(rt: &rune::Runtime<State>, key: &str) -> bool {
        rt.find(key).is_some()
    }

    #[test]
    fn all_five_tabs_render_without_duplicate_keys_at_matrix_sizes_and_zooms() {
        for (w, h) in [(1024.0, 680.0), (1280.0, 840.0)] {
            for z in [0.80f32, 1.00, 1.25, 1.50] {
                let mut rt = build_app().headless_runtime((w, h), Env::new(true, 1.0));
                rt.update(|s, _| s.set_zoom(z));
                for tab in SpikeTab::ALL {
                    rt.update(|s, _| s.tab = tab);
                    rt.frame(1.0 / 60.0);
                    assert!(
                        rt.duplicate_keys().is_empty(),
                        "duplicate keys on {tab:?} {w}x{h} @ {z}: {:?}",
                        rt.duplicate_keys()
                    );
                    assert!(
                        has_key(&rt, "nav-firewall") && has_key(&rt, "nav-help"),
                        "all nav items must exist on {tab:?} {w}x{h} @ {z}"
                    );
                }
            }
        }
    }

    #[test]
    fn firewall_editor_reorder_add_diff_and_explicit_save() {
        let mut rt = build_app().headless_runtime((1280.0, 840.0), Env::new(true, 1.0));
        rt.frame(0.0);
        assert!(!rt.state.firewall.is_dirty());
        let first_desc_before = rt.state.firewall.rows[0].description.text.clone();
        let initial_len = rt.state.firewall.saved.len();

        // Reorder row 0 down and add a rule.
        rt.update(|s, _| {
            s.firewall.move_row(0, 1);
            s.firewall.add_rule();
            s.firewall.show_diff = true;
        });
        rt.frame(1.0 / 60.0);
        assert!(rt.state.firewall.is_dirty());
        assert!(has_key(&rt, "fw-diff-preview"));
        // Still not persisted until Save changes is explicitly invoked.
        assert_eq!(rt.state.firewall.saved.len(), initial_len);

        // Explicit save commits draft & clears dirty flag.
        assert!(rt.state.firewall.save());
        rt.frame(1.0 / 60.0);
        assert!(!rt.state.firewall.is_dirty());
        assert_eq!(rt.state.firewall.saved.len(), initial_len + 1);
        assert_eq!(rt.state.firewall.saved[1].description, first_desc_before);
    }

    #[test]
    fn firewall_editor_pointer_drag_handle_reorders_rows() {
        let mut rt = build_app().headless_runtime((1280.0, 840.0), Env::new(true, 1.0));
        rt.frame(0.0);
        let id0 = rt.state.firewall.rows[0].id;
        let id1 = rt.state.firewall.rows[1].id;
        let g0 = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("fw-grip-1"))
            .expect("grip 1 rect")
            .rect;
        let g2 = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("fw-grip-3"))
            .expect("grip 3 rect")
            .rect;
        let from = [g0[0] + g0[2] * 0.5, g0[1] + g0[3] * 0.5];
        let to = [g2[0] + g2[2] * 0.5, g2[1] + g2[3] * 0.5];
        rt.pointer_move(from[0], from[1]);
        rt.pointer_down(from[0], from[1]);
        rt.frame(1.0 / 60.0);
        rt.pointer_move((from[0] + to[0]) * 0.5, (from[1] + to[1]) * 0.5);
        rt.frame(1.0 / 60.0);
        rt.pointer_move(to[0], to[1]);
        rt.frame(1.0 / 60.0);
        rt.pointer_up(to[0], to[1]);
        rt.frame(1.0 / 60.0);
        assert_ne!(
            (rt.state.firewall.rows[0].id, rt.state.firewall.rows[1].id),
            (id0, id1),
            "dragging fw-grip-1 down past fw-grip-3 must reorder rows"
        );
    }

    #[test]
    fn fleet_matrix_has_dense_columns_and_horizontal_scroll() {
        let mut rt = build_app().headless_runtime((1024.0, 680.0), Env::new(true, 1.0));
        rt.update(|s, _| s.tab = SpikeTab::Matrix);
        rt.frame(0.0);
        assert!(rt.state.matrix.servers.len() >= 10);
        assert!(rt.state.matrix.matrix.columns.len() >= 12);
        rt.update(|s, tx| {
            let x = s.matrix.scroll_x_by(420.0);
            tx.scroll_to_x("fleet-matrix-table/viewport-scroll-area/viewport", x);
        });
        rt.frame(1.0 / 60.0);
        assert!(rt.state.matrix.scroll_x_hint >= 400.0);
    }

    #[test]
    fn network_map_exports_valid_svg_and_png() {
        let mut st = NetworkMapState::new(fixture_servers(), fixture_vpcs(), fixture_lbs());
        let dir = std::env::temp_dir().join("bldesk-spike-widgets-test-export");
        let _ = std::fs::create_dir_all(&dir);
        let svg_path = dir.join("map.svg");
        let png_path = dir.join("map.png");
        let svg_len = st.export_svg_to(&svg_path, true).expect("svg export");
        assert!(svg_len > 1000);
        let svg_text = std::fs::read_to_string(&svg_path).expect("read svg");
        assert!(svg_text.starts_with("<svg ") && svg_text.contains("</svg>"));

        let (pw, ph, png_len) = st.export_png_to(&png_path, true).expect("png export");
        assert!(pw > 400 && ph > 200 && png_len > 5000);
        let png_bytes = std::fs::read(&png_path).expect("read png");
        assert_eq!(&png_bytes[..8], b"\x89PNG\r\n\x1a\n");
    }

    #[test]
    fn network_map_zoom_and_selection_work() {
        let mut rt = build_app().headless_runtime((1280.0, 840.0), Env::new(true, 1.0));
        rt.update(|s, _| s.tab = SpikeTab::Map);
        rt.frame(0.0);
        let before_scale = rt.state.map.zoom.scale();
        rt.update(|s, tx| {
            s.map
                .zoom
                .zoom_at((before_scale * 1.4).min(3.0), [400.0, 300.0], tx)
        });
        rt.frame(1.0 / 60.0);
        assert!(rt.state.map.zoom.scale() > before_scale);
        assert!(has_key(&rt, "map-detail-panel"));
    }

    #[test]
    fn help_pages_strip_front_matter_search_and_follow_cross_links() {
        let mut rt = build_app().headless_runtime((1280.0, 840.0), Env::new(true, 1.0));
        rt.update(|s, _| {
            s.tab = SpikeTab::Help;
            s.help.query = rune::TextEdit::new("port 22 unreachable");
        });
        rt.frame(1.0 / 60.0);
        let hits = rt.state.help.search();
        assert!(!hits.is_empty());
        assert_eq!(hits[0].0.slug, "firewall");

        rt.update(|s, _| s.help.open_href("help:map#navigate-and-export"));
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.help.active_slug, "map");
        assert!(
            rt.state
                .help
                .active_doc()
                .is_some_and(|d| !d.body.starts_with("---"))
        );
    }

    #[test]
    fn zoom_is_bounded_between_80_and_150_percent() {
        let mut st = State::default();
        st.set_zoom(0.2);
        assert_eq!(st.zoom, ZOOM_MIN);
        st.set_zoom(2.5);
        assert_eq!(st.zoom, ZOOM_MAX);
    }
}
