//! Phase 1 Spike 1: Embedded SSH Terminal in Rune.
//!
//! Combines `alacritty_terminal` 0.26 + `portable-pty` 0.9 + Rune's native `rune::grid`
//! (`GridRow` GPU instance cache, vector box-drawing overlays, cell-snapped fills, caret/IME).

#![forbid(unsafe_code)]

pub mod box_draw;
pub mod demo_fixture;
pub mod key_encode;
pub mod pty;
pub mod ssh;
pub mod term_model;

use std::sync::Arc;

use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::selection::SelectionType;
use rune::tok::{self, TextStyle};
use rune::{
    Align, AppSpec, Color, Cursor, Cx, Drag, El, Key, KeyEvent, Mods, Phase, TextEdit, Tx, Waker,
    WheelEvent, col, el, grid, row, text, text_input,
};

use crate::key_encode::{
    encode_key, encode_paste, is_copy_shortcut, is_paste_shortcut, is_search_shortcut,
};
use crate::pty::{PtySession, SessionStatus};
use crate::term_model::{BG_HEX, CURSOR_HEX, CellMetrics, FG_HEX, TerminalModel};

pub const FONT_SIZE: f32 = 13.0;
pub const LINE_HEIGHT_RATIO: f32 = 1.25;
pub const PADDING_X: f32 = 10.0;
pub const PADDING_Y: f32 = 8.0;
pub const SCROLLBAR_W: f32 = 10.0;
pub const HEADER_H: f32 = 40.0;
pub const SEARCH_BAR_H: f32 = 38.0;

pub struct TerminalState {
    pub model: TerminalModel,
    pub metrics: CellMetrics,
    pub pty: Option<Arc<PtySession>>,
    pub status_label: String,
    pub target_label: String,
    pub search_open: bool,
    pub search_edit: TextEdit,
    pub last_copied: String,
    pub last_input_bytes: Vec<u8>,
    pub input_log: Vec<Vec<u8>>,
    pub resize_events: Vec<(u16, u16)>,
    pub auto_focus_terminal: bool,
    pub drag_origin: Option<(usize, usize)>,
    pub waker: Option<Waker>,
    /// Last pane content size reported by `on_layout`.
    pub last_pane_size: [f32; 2],
    /// Deterministic notice for fixture mode.
    pub fixture_mode: bool,
    pub wheel_accum_px: f32,
}

impl Default for TerminalState {
    fn default() -> Self {
        let metrics = CellMetrics::measure(FONT_SIZE, LINE_HEIGHT_RATIO);
        let mut model = TerminalModel::new(112, 34);
        model.feed(demo_fixture::build_demo_stream().as_bytes());
        Self {
            model,
            metrics,
            pty: None,
            status_label: "fixture (no local shell)".to_owned(),
            target_label: "ops@203.0.113.10:22".to_owned(),
            search_open: false,
            search_edit: TextEdit::new(""),
            last_copied: String::new(),
            last_input_bytes: Vec::new(),
            input_log: Vec::new(),
            resize_events: Vec::new(),
            auto_focus_terminal: true,
            drag_origin: None,
            waker: None,
            last_pane_size: [0.0, 0.0],
            fixture_mode: true,
            wheel_accum_px: 0.0,
        }
    }
}

impl TerminalState {
    /// Creates an empty terminal sized for testing without demo fixture output.
    pub fn empty(cols: u16, rows: u16) -> Self {
        let metrics = CellMetrics::measure(FONT_SIZE, LINE_HEIGHT_RATIO);
        Self {
            model: TerminalModel::new(cols, rows),
            metrics,
            pty: None,
            status_label: "idle".to_owned(),
            target_label: "test@127.0.0.1".to_owned(),
            search_open: false,
            search_edit: TextEdit::new(""),
            last_copied: String::new(),
            last_input_bytes: Vec::new(),
            input_log: Vec::new(),
            resize_events: Vec::new(),
            auto_focus_terminal: false,
            drag_origin: None,
            waker: None,
            last_pane_size: [0.0, 0.0],
            fixture_mode: false,
            wheel_accum_px: 0.0,
        }
    }

    pub fn recompute_grid_size(&mut self, pane_w: f32, pane_h: f32) -> bool {
        self.last_pane_size = [pane_w, pane_h];
        let avail_w = (pane_w - PADDING_X * 2.0 - SCROLLBAR_W).max(self.metrics.cell_w * 2.0);
        let avail_h = (pane_h - PADDING_Y * 2.0).max(self.metrics.cell_h);
        let cols = (avail_w / self.metrics.cell_w).floor().clamp(2.0, 1000.0) as u16;
        let rows = (avail_h / self.metrics.cell_h).floor().clamp(1.0, 1000.0) as u16;
        let changed = self.model.resize(cols, rows);
        if changed {
            self.resize_events.push((cols, rows));
            if let Some(pty) = &self.pty {
                let _ = pty.resize(cols, rows);
            }
        }
        changed
    }

    pub fn send_bytes(&mut self, bytes: Vec<u8>) {
        if bytes.is_empty() {
            return;
        }
        self.last_input_bytes = bytes.clone();
        self.input_log.push(bytes.clone());
        if let Some(pty) = &self.pty {
            let _ = pty.write(&bytes);
        } else if self.fixture_mode {
            // In fixture demo mode, echo printable ASCII locally into the emulator buffer only
            // (never spawning a shell!).
            self.model.feed(&bytes);
            if bytes == b"\r" {
                self.model
                    .feed(b"\n\x1b[1;32mops@web-01\x1b[0m:\x1b[1;34m~/bldesk\x1b[0m$ ");
            } else if bytes == b"\x0c" {
                self.model.feed(b"\x1b[2J\x1b[H");
            }
        }
    }

    pub fn local_to_cell(&self, x: f32, y: f32) -> (usize, usize) {
        let col = ((x - PADDING_X) / self.metrics.cell_w)
            .floor()
            .clamp(0.0, self.model.cols().saturating_sub(1) as f32) as usize;
        let row = ((y - PADDING_Y) / self.metrics.cell_h)
            .floor()
            .clamp(0.0, self.model.rows().saturating_sub(1) as f32) as usize;
        (col, row)
    }
}

fn color_u32(hex: u32) -> Color {
    Color::srgb_u8(
        ((hex >> 16) & 0xff) as u8,
        ((hex >> 8) & 0xff) as u8,
        (hex & 0xff) as u8,
    )
}

fn poll(s: &mut TerminalState, _now: f64, tx: &mut Tx) -> bool {
    let mut changed = false;
    if s.auto_focus_terminal {
        s.auto_focus_terminal = false;
        tx.focus("terminal-grid", false);
        changed = true;
    }
    if let Some(pty) = &s.pty {
        let data = pty.drain_output();
        if !data.is_empty() {
            s.model.feed(&data);
            changed = true;
        }
        let replies = s.model.take_pty_replies();
        for reply in replies {
            let _ = pty.write(&reply);
        }
        let next_status = match pty.status() {
            SessionStatus::Live => "live".to_owned(),
            SessionStatus::Exited {
                code,
                signal: Some(sig),
            } => format!("exit {code} ({sig})"),
            SessionStatus::Exited { code, signal: None } => format!("exit {code}"),
        };
        if next_status != s.status_label {
            s.status_label = next_status;
            changed = true;
        }
    }
    if s.search_open && s.search_edit.text != s.model.search_query {
        let q = s.search_edit.text.clone();
        s.model.set_search_query(q);
        changed = true;
    }
    changed
}

fn handle_global_key(s: &mut TerminalState, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if is_search_shortcut(ev) {
        s.search_open = true;
        s.search_edit.set_selection(0, s.search_edit.text.len());
        tx.focus("terminal-search-input", true);
        return true;
    }
    if s.search_open && ev.key == Key::Escape {
        s.search_open = false;
        s.model.clear_search();
        tx.focus("terminal-grid", false);
        return true;
    }
    false
}

pub fn view(s: &TerminalState, _cx: &mut Cx<TerminalState>) -> El {
    let bg = color_u32(BG_HEX);
    let fg = color_u32(FG_HEX);
    let surface = Color::srgb_u8(0x2b, 0x30, 0x35);
    let border = Color::srgb_u8(0x49, 0x50, 0x57);
    let muted = Color::srgb_u8(0xad, 0xb5, 0xbd);
    let accent = color_u32(CURSOR_HEX);
    let sel_blue = Color::srgb_u8(0x01, 0x7c, 0xb6);

    let cols = s.model.cols();
    let rows = s.model.rows();
    let history = s.model.history_size();
    let offset = s.model.display_offset();
    let status_color = if s.status_label == "live" {
        Color::srgb_u8(0x4c, 0xc3, 0x8a)
    } else if s.status_label.starts_with("exit") {
        Color::srgb_u8(0xe0, 0x5d, 0x5d)
    } else {
        accent
    };

    // --- Header bar ---
    let header_btn = |key: &'static str, label: &'static str| {
        el().key(key)
            .role("button")
            .label(label)
            .focusable(true)
            .px(8.0)
            .py(4.0)
            .radius(4.0)
            .fill(Color::srgb_u8(0x34, 0x3a, 0x40))
            .border(1.0, border)
            .hover_fill(Color::srgb_u8(0x3f, 0x46, 0x4e))
            .cursor(Cursor::Pointer)
            .child(text(label).font(TextStyle::new(11.5, 500.0)).color(fg))
    };

    let header = row()
        .key("terminal-header")
        .w_full()
        .h(HEADER_H)
        .shrink()
        .px(12.0)
        .gap(10.0)
        .items_center()
        .fill(surface)
        .border_sides([0.0, 0.0, 1.0, 0.0], border)
        .child(
            el().size(8.0, 8.0)
                .radius(4.0)
                .fill(status_color)
                .label("Session status dot"),
        )
        .child(
            text(format!("SSH · {}", s.target_label))
                .font(TextStyle::new(12.5, 600.0))
                .color(fg)
                .truncate(),
        )
        .child(
            el().px(6.0)
                .py(2.0)
                .radius(4.0)
                .fill(Color::srgb_u8(0x21, 0x25, 0x29))
                .child(
                    text(format!("{cols}×{rows}"))
                        .font(TextStyle::new(11.0, 500.0).mono())
                        .color(muted),
                ),
        )
        .child(
            text(if offset > 0 {
                format!("scroll +{offset}/{history}")
            } else {
                format!("pinned ({history} hist)")
            })
            .font(TextStyle::new(11.0, 400.0).mono())
            .color(if offset > 0 { accent } else { muted }),
        )
        .child(el().grow(1.0))
        .child(
            header_btn(
                "btn-box-mode",
                if s.model.vector_box_drawing {
                    "Box: Vector"
                } else {
                    "Box: Font"
                },
            )
            .on_press(|s: &mut TerminalState| {
                s.model.vector_box_drawing = !s.model.vector_box_drawing;
            }),
        )
        .child(
            header_btn("btn-search", "Find").on_press(|s: &mut TerminalState, tx: &mut Tx| {
                s.search_open = !s.search_open;
                if s.search_open {
                    tx.focus("terminal-search-input", true);
                } else {
                    s.model.clear_search();
                    tx.focus("terminal-grid", false);
                }
            }),
        )
        .child(
            header_btn("btn-copy", "Copy").on_press(|s: &mut TerminalState, tx: &mut Tx| {
                if let Some(txt) = s.model.selected_text() {
                    s.last_copied = txt.clone();
                    tx.copy(txt);
                }
            }),
        )
        .child(
            header_btn("btn-paste", "Paste").on_press(|_s: &mut TerminalState, tx: &mut Tx| {
                tx.read_clipboard(|s: &mut TerminalState, content, _tx| {
                    let txt = content.text();
                    if !txt.is_empty() {
                        let encoded = encode_paste(txt, s.model.mode());
                        s.send_bytes(encoded);
                    }
                });
            }),
        )
        .child(
            text(&s.status_label)
                .font(TextStyle::new(11.0, 600.0))
                .color(status_color),
        );

    // --- Optional incremental search bar ---
    let search_bar = if s.search_open {
        let (cur, total) = s.model.search_count();
        let count_text = if s.model.search_query.is_empty() {
            "type to search".to_owned()
        } else if total == 0 {
            "No match".to_owned()
        } else {
            format!("{cur} / {total}")
        };
        let input = text_input(&s.search_edit, TextStyle::new(12.0, 400.0).mono())
            .key("terminal-search-input")
            .label("Find in terminal")
            .single_line()
            .align_y(Align::Center)
            .w(220.0)
            .h(26.0)
            .px(8.0)
            .radius(4.0)
            .fill(bg)
            .border(1.0, sel_blue)
            .color(fg)
            .on_edit(|s: &mut TerminalState| &mut s.search_edit)
            .on_submit(|s: &mut TerminalState, _tx: &mut Tx| {
                let q = s.search_edit.text.clone();
                s.model.set_search_query(q);
                s.model.search_next();
            })
            .on_key_preview(
                |s: &mut TerminalState, ev: &KeyEvent, tx: &mut Tx| match ev.key {
                    Key::Escape => {
                        s.search_open = false;
                        s.model.clear_search();
                        tx.focus("terminal-grid", false);
                        true
                    }
                    Key::Enter if ev.mods.shift => {
                        let q = s.search_edit.text.clone();
                        s.model.set_search_query(q);
                        s.model.search_prev();
                        true
                    }
                    _ => false,
                },
            );

        Some(
            row()
                .key("terminal-search-bar")
                .w_full()
                .h(SEARCH_BAR_H)
                .shrink()
                .px(12.0)
                .gap(8.0)
                .items_center()
                .fill(surface)
                .border_sides([0.0, 0.0, 1.0, 0.0], border)
                .on_key_preview(|s: &mut TerminalState, ev: &KeyEvent, tx: &mut Tx| {
                    if ev.key == Key::Escape {
                        s.search_open = false;
                        s.model.clear_search();
                        tx.focus("terminal-grid", false);
                        return true;
                    }
                    false
                })
                .child(input)
                .child(
                    text(count_text)
                        .key("terminal-search-count")
                        .font(TextStyle::new(11.5, 500.0).mono())
                        .color(if !s.model.search_query.is_empty() && total == 0 {
                            Color::srgb_u8(0xff, 0x7b, 0x7b)
                        } else {
                            muted
                        }),
                )
                .child(header_btn("btn-search-prev", "Prev").on_press(
                    |s: &mut TerminalState, tx: &mut Tx| {
                        let q = s.search_edit.text.clone();
                        s.model.set_search_query(q);
                        s.model.search_prev();
                        tx.focus("terminal-search-input", true);
                    },
                ))
                .child(header_btn("btn-search-next", "Next").on_press(
                    |s: &mut TerminalState, tx: &mut Tx| {
                        let q = s.search_edit.text.clone();
                        s.model.set_search_query(q);
                        s.model.search_next();
                        tx.focus("terminal-search-input", true);
                    },
                ))
                .child(el().grow(1.0))
                .child(header_btn("btn-search-close", "×").on_press(
                    |s: &mut TerminalState, tx: &mut Tx| {
                        s.search_open = false;
                        s.model.clear_search();
                        tx.focus("terminal-grid", false);
                    },
                )),
        )
    } else {
        None
    };

    // --- Terminal grid ---
    // Note: `view` takes `&TerminalState`; `GridRow` caching lives in `TerminalModel` inside a
    // RefCell or built cleanly here. For zero borrow friction we snapshot rows via a small unsafe-free
    // helper: build straight from `s.model` (we keep `build_grid_rows_const` on a RefCell if desired).
    let grid_rows = build_rows_from_state(s);

    let mut term_el = grid(cols, s.metrics.cell_w, s.metrics.cell_h, grid_rows)
        .key("terminal-grid")
        .label("Embedded SSH terminal")
        .focusable(true)
        .cursor(Cursor::Text)
        .color(fg)
        .ime_cursor()
        .on_drag(|s: &mut TerminalState, drag: &mut Drag, tx: &mut Tx| {
            let col = (drag.x / s.metrics.cell_w)
                .floor()
                .clamp(0.0, s.model.cols().saturating_sub(1) as f32) as usize;
            let row = (drag.y / s.metrics.cell_h)
                .floor()
                .clamp(0.0, s.model.rows().saturating_sub(1) as f32) as usize;
            let sel_ty = match drag.clicks {
                2 => SelectionType::Semantic,
                n if n >= 3 => SelectionType::Lines,
                _ => SelectionType::Simple,
            };
            match drag.phase {
                Phase::Down => {
                    tx.focus("terminal-grid", false);
                    s.drag_origin = Some((col, row));
                    s.model.start_selection(col, row, sel_ty);
                }
                Phase::Move => {
                    s.model.update_selection(col, row);
                }
                Phase::Up => {
                    if !drag.cancelled {
                        s.model.update_selection(col, row);
                        if drag.clicks == 1 && s.drag_origin == Some((col, row)) {
                            s.model.clear_selection();
                        } else if let Some(txt) = s.model.selected_text() {
                            s.last_copied = txt.clone();
                            tx.copy(txt);
                        }
                    }
                    s.drag_origin = None;
                }
            }
        });
    if let Some((cx, cy)) = s.model.cursor_viewport_pos() {
        term_el = term_el.grid_caret(cx, cy).grid_caret_color(accent);
    }

    // Proportional scrollbar on the right edge of the terminal viewport.
    let total_lines = (history + usize::from(rows)).max(1) as f32;
    let vis_frac = (f32::from(rows) / total_lines).clamp(0.06, 1.0);
    let top_frac =
        ((history.saturating_sub(offset)) as f32 / total_lines).clamp(0.0, 1.0 - vis_frac);
    let scrollbar = el()
        .key("terminal-scrollbar")
        .w(SCROLLBAR_W)
        .h_full()
        .shrink()
        .fill(Color::srgba_u8(0x00, 0x00, 0x00, 40))
        .on_drag(|s: &mut TerminalState, drag: &mut Drag, _tx: &mut Tx| {
            let h = (s.last_pane_size[1] - PADDING_Y * 2.0).max(1.0);
            let frac = (drag.y / h).clamp(0.0, 1.0);
            let hist = s.model.history_size();
            let target_from_top = (frac * hist as f32).round() as usize;
            let target_offset = hist.saturating_sub(target_from_top);
            let delta = target_offset as i32 - s.model.display_offset() as i32;
            s.model.scroll_lines(delta);
        })
        .child(
            el().key("terminal-scrollbar-thumb")
                .absolute(
                    2.0,
                    top_frac * (s.last_pane_size[1] - PADDING_Y * 2.0).max(100.0),
                )
                .w(SCROLLBAR_W - 4.0)
                .h((vis_frac * (s.last_pane_size[1] - PADDING_Y * 2.0).max(100.0)).max(24.0))
                .radius(3.0)
                .fill(if offset > 0 {
                    accent
                } else {
                    Color::srgba_u8(0xad, 0xb5, 0xbd, 120)
                }),
        );

    let pane = row()
        .key("terminal-pane")
        .grow(1.0)
        .min_h(0.0)
        .min_w(0.0)
        .w_full()
        .fill(bg)
        .on_layout(|s: &mut TerminalState, rect: [f32; 4]| {
            if rect[2] > 20.0 && rect[3] > 20.0 {
                s.recompute_grid_size(rect[2], rect[3]);
            }
        })
        .on_wheel(|s: &mut TerminalState, ev: WheelEvent, _tx: &mut Tx| {
            // Positive dy = natural scroll down (content moves down = scroll UP into history);
            // standard wheel up sends positive dy in Rune ("positive moving it right and down").
            let lines = if let Some(ticks) = ev.ticks {
                (ticks * 3.0).round() as i32
            } else {
                s.wheel_accum_px += ev.dy;
                let step = s.metrics.cell_h.max(12.0);
                let l = (s.wheel_accum_px / step).trunc() as i32;
                s.wheel_accum_px -= l as f32 * step;
                l
            };
            if lines != 0 {
                s.model.scroll_lines(lines);
                true
            } else {
                false
            }
        })
        .child(
            el().key("terminal-grid-wrap")
                .grow(1.0)
                .min_w(0.0)
                .min_h(0.0)
                .h_full()
                .px(PADDING_X)
                .py(PADDING_Y)
                .clip_soft(0.0)
                .on_key_preview(|s: &mut TerminalState, ev: &KeyEvent, tx: &mut Tx| {
                    if is_search_shortcut(ev) {
                        s.search_open = true;
                        s.search_edit.set_selection(0, s.search_edit.text.len());
                        tx.focus("terminal-search-input", true);
                        return true;
                    }
                    if is_copy_shortcut(ev) {
                        if let Some(txt) = s.model.selected_text() {
                            s.last_copied = txt.clone();
                            tx.copy(txt);
                            return true;
                        }
                        return false;
                    }
                    if is_paste_shortcut(ev) {
                        tx.read_clipboard(|s: &mut TerminalState, content, _tx| {
                            let txt = content.text();
                            if !txt.is_empty() {
                                let encoded = encode_paste(txt, s.model.mode());
                                s.send_bytes(encoded);
                            }
                        });
                        return true;
                    }
                    // Shift+PageUp / Shift+PageDown scroll the scrollback buffer.
                    if ev.mods.shift && ev.key == Key::PageUp {
                        s.model.scroll_page_up();
                        return true;
                    }
                    if ev.mods.shift && ev.key == Key::PageDown {
                        s.model.scroll_page_down();
                        return true;
                    }
                    // Pressing any typing key while scrolled up returns to the bottom.
                    if let Some(bytes) = encode_key(ev, s.model.mode()) {
                        if !s.model.is_at_bottom() {
                            s.model.scroll_bottom();
                        }
                        s.send_bytes(bytes);
                        return true;
                    }
                    false
                })
                .child(term_el),
        )
        .child(scrollbar);

    let mut root = col()
        .key("root")
        .w_full()
        .h_full()
        .min_h(0.0)
        .min_w(0.0)
        .fill(bg)
        .child(header);
    if let Some(bar) = search_bar {
        root = root.child(bar);
    }
    root.child(pane)
}

fn build_rows_from_state(s: &TerminalState) -> Vec<std::rc::Rc<rune::el::GridRow>> {
    // Use a thread-local cache keyed by nothing? No — keep a pure helper directly using `s.model`
    // so `view` stays strictly `&TerminalState` and `#![forbid(unsafe_code)]`!
    // (In a production app, store `row_cache: RefCell<HashMap<..>>` inside `TerminalModel`.)
    let mut temp = build_rows_readonly(&s.model, s.metrics);
    if temp.is_empty() {
        let mut style = s.metrics.style;
        style.weight = 400.0;
        temp.push(std::rc::Rc::new(rune::el::GridRow::new(
            "",
            Vec::new(),
            style,
        )));
    }
    temp
}

fn build_rows_readonly(
    model: &TerminalModel,
    metrics: CellMetrics,
) -> Vec<std::rc::Rc<rune::el::GridRow>> {
    // Reuse TerminalModel's exact row builder logic via a lightweight readonly snapshot call.
    // Note: in `bldesk-app`, wrap `row_cache` in `RefCell` so unchanged rows share `Rc<GridRow>`
    // across frames for Rune's `DrawnRow` GPU instance replay.
    let grid = model.term.grid();
    let cols = grid.columns();
    let rows = grid.screen_lines();
    let offset = grid.display_offset() as i32;
    let sel_range = model
        .term
        .selection
        .as_ref()
        .and_then(|s| s.to_range(&model.term));
    let bg_default = color_u32(BG_HEX);
    let fg_default = color_u32(FG_HEX);
    let sel_bg = color_u32(term_model::SELECTION_HEX);
    let match_bg = Color::srgba_u8(0x8a, 0x6d, 0x00, 220);
    let active_match_bg = color_u32(CURSOR_HEX);
    let _ = tok::space::S1;

    let mut out = Vec::with_capacity(rows);
    for vp_row in 0..rows {
        let line = alacritty_terminal::index::Line(vp_row as i32 - offset);
        let grid_row = &grid[line];
        let mut line_wraps = false;
        let mut has_wrap_spacer = false;
        if cols > 0 {
            let last = &grid_row[alacritty_terminal::index::Column(cols - 1)];
            line_wraps = last
                .flags
                .contains(alacritty_terminal::term::cell::Flags::WRAPLINE);
            has_wrap_spacer = last
                .flags
                .contains(alacritty_terminal::term::cell::Flags::LEADING_WIDE_CHAR_SPACER);
        }
        out.push(std::rc::Rc::new(term_model::build_row_public(
            grid_row,
            line,
            cols,
            metrics,
            model.vector_box_drawing,
            bg_default,
            fg_default,
            sel_bg,
            match_bg,
            active_match_bg,
            sel_range.as_ref(),
            &model.search_matches,
            model.active_match,
            line_wraps,
            has_wrap_spacer,
        )));
    }
    out
}

pub fn app_spec() -> AppSpec<TerminalState> {
    AppSpec {
        scenes: &[
            ("default", |_s| {}),
            ("scrolled", |s| {
                s.model.scroll_lines(22);
            }),
            ("search", |s| {
                s.search_open = true;
                s.search_edit = TextEdit::new("ERROR");
                s.model.set_search_query("ERROR");
                s.auto_focus_terminal = false;
            }),
            ("selected", |s| {
                // Resize to the 1024x680 viewport first so alacritty_terminal::Term::resize
                // doesn't clear the selection on frame 0's on_layout.
                s.recompute_grid_size(1024.0, 680.0 - HEADER_H);
                let max_row = s.model.term.grid().screen_lines().saturating_sub(1);
                let mut table_row = 20usize;
                {
                    let g = s.model.term.grid();
                    for r in 0..g.screen_lines() {
                        let line = &g[alacritty_terminal::index::Line(r as i32)];
                        let mut txt = String::new();
                        for c in 0..g.columns().min(30) {
                            txt.push(line[alacritty_terminal::index::Column(c)].c);
                        }
                        if txt.contains("Host (RFC") {
                            table_row = r;
                            break;
                        }
                    }
                }
                s.model.start_selection(2, table_row, SelectionType::Simple);
                s.model.update_selection(48, (table_row + 3).min(max_row));
            }),
            ("raw-glyphs", |s| {
                s.model.vector_box_drawing = false;
            }),
        ],
        setup: Some(|s, waker| {
            s.waker = Some(waker);
        }),
        poll: Some(poll),
        on_key: Some(handle_global_key),
        ..AppSpec::new(
            "BLDesk Spike: Embedded SSH Terminal",
            (1024.0, 680.0),
            TerminalState::default,
            view,
        )
    }
}

/// Helper to build a `Mods` value with Ctrl (matching Linux/Windows Rune events).
pub fn ctrl_shift_mods() -> Mods {
    Mods {
        ctrl: true,
        cmd: true,
        shift: true,
        ..Mods::NONE
    }
}
