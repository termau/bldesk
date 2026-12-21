//! Terminal state model over `alacritty_terminal::Term`:
//! - Full VT100/VT220/xterm parsing via `vte::ansi::Processor`
//! - Truecolor, 256-color, ANSI 16-color BLDesk `#212529` palette
//! - Bold, dim, italic, underline, double-underline, undercurl, dotted/dashed, strikeout, inverse
//! - Wide CJK / fallback glyph column pinning on Rune's `GridRow`
//! - Seamless vector box-drawing & block-element overlay via `box_draw`
//! - Scrollback buffer with auto-scroll-when-pinned & stay-put-when-scrolled-up
//! - Incremental scrollback search (match highlight, active match, next/prev navigation)
//! - Mouse selection (character / word / line) + plain-text extraction
//! - Dynamic resize with real line reflow
//! - Row-level `Rc<GridRow>` caching so unchanged rows replay GPU instances without reshaping

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::rc::Rc;

use alacritty_terminal::event::{Event, EventListener};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::cell::{Cell, Flags};
use alacritty_terminal::term::{Config, Term, TermMode};
use alacritty_terminal::vte::ansi::{Color as VteColor, NamedColor, Processor, Rgb};
use rune::el::GridRow;
use rune::text::TextDecoration;
use rune::tok::{Family, TextStyle};
use rune::{Color, Shape, Span};
use unicode_width::UnicodeWidthChar;

use crate::box_draw;

pub const DEFAULT_SCROLLBACK: usize = 5000;
pub const BG_HEX: u32 = 0x212529;
pub const FG_HEX: u32 = 0xf8f9fa;
pub const CURSOR_HEX: u32 = 0xf1ca00;
pub const SELECTION_HEX: u32 = 0x017cb6;
pub const SEARCH_MATCH_HEX: u32 = 0x8a6d00;
pub const SEARCH_ACTIVE_HEX: u32 = 0xf1ca00;

/// Grid dimensions implementing `alacritty_terminal::grid::Dimensions`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TermSize {
    pub cols: usize,
    pub rows: usize,
}

impl Dimensions for TermSize {
    fn total_lines(&self) -> usize {
        self.rows
    }

    fn screen_lines(&self) -> usize {
        self.rows
    }

    fn columns(&self) -> usize {
        self.cols
    }
}

/// Captures terminal events emitted by `alacritty_terminal` (title, bell, PTY writebacks).
#[derive(Clone, Default)]
pub struct TermEvents {
    pub title: Option<String>,
    pub pty_replies: Vec<Vec<u8>>,
    pub bells: u64,
}

#[derive(Clone)]
pub struct EventProxy(pub std::sync::Arc<parking_lot::Mutex<TermEvents>>);

impl EventListener for EventProxy {
    fn send_event(&self, event: Event) {
        let mut ev = self.0.lock();
        match event {
            Event::Title(t) => ev.title = Some(t),
            Event::ResetTitle => ev.title = None,
            Event::Bell => ev.bells += 1,
            Event::PtyWrite(s) => ev.pty_replies.push(s.into_bytes()),
            _ => {}
        }
    }
}

/// One search match inside the terminal grid (buffer `Line` + inclusive column span).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SearchMatch {
    pub line: Line,
    pub start_col: usize,
    pub end_col: usize,
}

/// Measured cell metrics in logical points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CellMetrics {
    pub cell_w: f32,
    pub cell_h: f32,
    pub style: TextStyle,
}

impl CellMetrics {
    /// Computes accurate monospace cell metrics for `font_size` using Rune's own text measurer.
    pub fn measure(font_size: f32, line_height_ratio: f32) -> Self {
        let line_h = (font_size * line_height_ratio).round().max(font_size);
        let style = TextStyle::new(font_size, 400.0)
            .family(Family::SystemMono)
            .lh(line_h);
        // Measure 20 ASCII chars to avoid single-glyph rounding error.
        let sample = "MMMMMMMMMMMMMMMMMMMM";
        let (w, _h) = rune::text::measure(sample, &[], style, None);
        let cell_w = if w.is_finite() && w > 1.0 {
            (w / 20.0).max(4.0)
        } else {
            font_size * 0.6
        };
        Self {
            cell_w,
            cell_h: line_h,
            style,
        }
    }
}

/// Wrapper owning `alacritty_terminal::Term`, VTE parser, search state, and `GridRow` cache.
pub struct TerminalModel {
    pub term: Term<EventProxy>,
    processor: Processor,
    pub events: std::sync::Arc<parking_lot::Mutex<TermEvents>>,
    pub search_query: String,
    pub search_matches: Vec<SearchMatch>,
    pub active_match: Option<usize>,
    pub vector_box_drawing: bool,
    revision: u64,
    row_cache: HashMap<u64, Rc<GridRow>>,
    last_render_sig: u64,
}

impl TerminalModel {
    pub fn new(cols: u16, rows: u16) -> Self {
        let events = std::sync::Arc::new(parking_lot::Mutex::new(TermEvents::default()));
        let config = Config {
            scrolling_history: DEFAULT_SCROLLBACK,
            ..Config::default()
        };
        let size = TermSize {
            cols: usize::from(cols.max(2)),
            rows: usize::from(rows.max(1)),
        };
        let term = Term::new(config, &size, EventProxy(events.clone()));
        Self {
            term,
            processor: Processor::new(),
            events,
            search_query: String::new(),
            search_matches: Vec::new(),
            active_match: None,
            vector_box_drawing: true,
            revision: 1,
            row_cache: HashMap::new(),
            last_render_sig: 0,
        }
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn cols(&self) -> u16 {
        self.term.grid().columns() as u16
    }

    pub fn rows(&self) -> u16 {
        self.term.grid().screen_lines() as u16
    }

    pub fn history_size(&self) -> usize {
        self.term.grid().history_size()
    }

    pub fn display_offset(&self) -> usize {
        self.term.grid().display_offset()
    }

    pub fn is_at_bottom(&self) -> bool {
        self.term.grid().display_offset() == 0
    }

    pub fn mode(&self) -> TermMode {
        *self.term.mode()
    }

    pub fn cursor_viewport_pos(&self) -> Option<(u16, u16)> {
        if !self.term.mode().contains(TermMode::SHOW_CURSOR) {
            return None;
        }
        let cursor = self.term.grid().cursor.point;
        let offset = self.term.grid().display_offset() as i32;
        let vp_line = cursor.line.0 + offset;
        if vp_line < 0 || vp_line >= self.term.grid().screen_lines() as i32 {
            return None;
        }
        Some((cursor.column.0 as u16, vp_line as u16))
    }

    /// Feeds raw PTY/VT bytes into the terminal emulator.
    ///
    /// Preserves viewport position when scrolled up (`display_offset > 0`), and stays pinned
    /// at the bottom when `display_offset == 0`.
    pub fn feed(&mut self, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        self.processor.advance(&mut self.term, bytes);
        self.revision = self.revision.wrapping_add(1);
        if !self.search_query.is_empty() {
            self.recompute_search(false);
        }
    }

    pub fn take_pty_replies(&self) -> Vec<Vec<u8>> {
        std::mem::take(&mut self.events.lock().pty_replies)
    }

    pub fn title(&self) -> Option<String> {
        self.events.lock().title.clone()
    }

    /// Resizes the terminal grid with real line reflow. Returns `true` if size changed.
    pub fn resize(&mut self, cols: u16, rows: u16) -> bool {
        let cols = cols.max(2);
        let rows = rows.max(1);
        if self.cols() == cols && self.rows() == rows {
            return false;
        }
        self.term.resize(TermSize {
            cols: usize::from(cols),
            rows: usize::from(rows),
        });
        self.revision = self.revision.wrapping_add(1);
        self.row_cache.clear();
        if !self.search_query.is_empty() {
            self.recompute_search(false);
        }
        true
    }

    pub fn scroll_lines(&mut self, delta: i32) {
        if delta == 0 {
            return;
        }
        self.term.scroll_display(Scroll::Delta(delta));
        self.revision = self.revision.wrapping_add(1);
    }

    pub fn scroll_page_up(&mut self) {
        self.term.scroll_display(Scroll::PageUp);
        self.revision = self.revision.wrapping_add(1);
    }

    pub fn scroll_page_down(&mut self) {
        self.term.scroll_display(Scroll::PageDown);
        self.revision = self.revision.wrapping_add(1);
    }

    pub fn scroll_top(&mut self) {
        self.term.scroll_display(Scroll::Top);
        self.revision = self.revision.wrapping_add(1);
    }

    pub fn scroll_bottom(&mut self) {
        self.term.scroll_display(Scroll::Bottom);
        self.revision = self.revision.wrapping_add(1);
    }

    // -----------------------------------------------------------------------
    // Mouse text selection
    // -----------------------------------------------------------------------

    pub fn viewport_to_point(&self, col: usize, vp_row: usize) -> Point {
        let cols = self.term.grid().columns().saturating_sub(1);
        let rows = self.term.grid().screen_lines().saturating_sub(1);
        let col = col.min(cols);
        let vp_row = vp_row.min(rows);
        let offset = self.term.grid().display_offset() as i32;
        Point::new(Line(vp_row as i32 - offset), Column(col))
    }

    pub fn start_selection(&mut self, col: usize, vp_row: usize, ty: SelectionType) {
        let pt = self.viewport_to_point(col, vp_row);
        self.term.selection = Some(Selection::new(ty, pt, Side::Left));
        self.revision = self.revision.wrapping_add(1);
    }

    pub fn update_selection(&mut self, col: usize, vp_row: usize) {
        let pt = self.viewport_to_point(col, vp_row);
        if let Some(sel) = &mut self.term.selection {
            sel.update(pt, Side::Right);
            self.revision = self.revision.wrapping_add(1);
        }
    }

    pub fn clear_selection(&mut self) {
        if self.term.selection.take().is_some() {
            self.revision = self.revision.wrapping_add(1);
        }
    }

    pub fn selected_text(&self) -> Option<String> {
        self.term.selection_to_string().filter(|s| !s.is_empty())
    }

    pub fn has_selection(&self) -> bool {
        self.selected_text().is_some()
    }

    // -----------------------------------------------------------------------
    // Incremental scrollback search
    // -----------------------------------------------------------------------

    pub fn set_search_query(&mut self, query: impl Into<String>) {
        let q = query.into();
        if q == self.search_query {
            return;
        }
        self.search_query = q;
        self.recompute_search(true);
        self.revision = self.revision.wrapping_add(1);
    }

    pub fn clear_search(&mut self) {
        if !self.search_query.is_empty() || !self.search_matches.is_empty() {
            self.search_query.clear();
            self.search_matches.clear();
            self.active_match = None;
            self.revision = self.revision.wrapping_add(1);
        }
    }

    pub fn search_next(&mut self) -> Option<SearchMatch> {
        if self.search_matches.is_empty() {
            self.active_match = None;
            return None;
        }
        let next = match self.active_match {
            Some(i) => (i + 1) % self.search_matches.len(),
            None => 0,
        };
        self.active_match = Some(next);
        let m = self.search_matches[next];
        self.scroll_match_into_view(m);
        self.revision = self.revision.wrapping_add(1);
        Some(m)
    }

    pub fn search_prev(&mut self) -> Option<SearchMatch> {
        if self.search_matches.is_empty() {
            self.active_match = None;
            return None;
        }
        let prev = match self.active_match {
            Some(0) | None => self.search_matches.len() - 1,
            Some(i) => i - 1,
        };
        self.active_match = Some(prev);
        let m = self.search_matches[prev];
        self.scroll_match_into_view(m);
        self.revision = self.revision.wrapping_add(1);
        Some(m)
    }

    pub fn search_count(&self) -> (usize, usize) {
        match self.active_match {
            Some(i) => (i + 1, self.search_matches.len()),
            None => (0, self.search_matches.len()),
        }
    }

    fn scroll_match_into_view(&mut self, m: SearchMatch) {
        let pt = Point::new(m.line, Column(m.start_col));
        self.term.scroll_to_point(pt);
    }

    fn recompute_search(&mut self, jump_to_match: bool) {
        self.search_matches.clear();
        if self.search_query.is_empty() {
            self.active_match = None;
            return;
        }
        let needle = self.search_query.to_lowercase();
        let needle_chars: Vec<char> = needle.chars().collect();
        if needle_chars.is_empty() {
            self.active_match = None;
            return;
        }
        let grid = self.term.grid();
        let cols = grid.columns();
        let start_line = -(grid.history_size() as i32);
        let end_line = grid.screen_lines() as i32;

        let mut line_chars: Vec<(char, usize)> = Vec::with_capacity(cols);
        for line_idx in start_line..end_line {
            let line = Line(line_idx);
            line_chars.clear();
            let row = &grid[line];
            for col in 0..cols {
                let cell = &row[Column(col)];
                if cell
                    .flags
                    .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
                {
                    continue;
                }
                for lc in cell.c.to_lowercase() {
                    line_chars.push((lc, col));
                }
            }
            if line_chars.len() < needle_chars.len() {
                continue;
            }
            let mut i = 0;
            while i + needle_chars.len() <= line_chars.len() {
                let matched = needle_chars
                    .iter()
                    .enumerate()
                    .all(|(k, nc)| line_chars[i + k].0 == *nc);
                if matched {
                    let start_col = line_chars[i].1;
                    let end_col = line_chars[i + needle_chars.len() - 1].1;
                    self.search_matches.push(SearchMatch {
                        line,
                        start_col,
                        end_col,
                    });
                    i += needle_chars.len();
                } else {
                    i += 1;
                }
            }
        }

        if self.search_matches.is_empty() {
            self.active_match = None;
        } else if jump_to_match {
            // Jump to the latest match (closest to bottom, matching terminal search expectations).
            let idx = self.search_matches.len() - 1;
            self.active_match = Some(idx);
            let m = self.search_matches[idx];
            self.scroll_match_into_view(m);
        } else {
            self.active_match = self
                .active_match
                .map(|i| i.min(self.search_matches.len() - 1))
                .or(Some(0));
        }
    }

    // -----------------------------------------------------------------------
    // Rune GridRow construction (with row-level Rc<GridRow> caching)
    // -----------------------------------------------------------------------

    /// Builds `Vec<Rc<GridRow>>` for the current visible viewport.
    /// Unchanged rows return cached `Rc<GridRow>` so Rune skips reshaping and replays GPU instances.
    pub fn build_grid_rows(&mut self, metrics: CellMetrics) -> Vec<Rc<GridRow>> {
        let grid = self.term.grid();
        let cols = grid.columns();
        let rows = grid.screen_lines();
        let offset = grid.display_offset() as i32;
        let sel_range = self.term.selection.as_ref().and_then(|s| s.to_range(&self.term));
        let bg_default = Color::srgb_u8(
            ((BG_HEX >> 16) & 0xff) as u8,
            ((BG_HEX >> 8) & 0xff) as u8,
            (BG_HEX & 0xff) as u8,
        );
        let fg_default = Color::srgb_u8(
            ((FG_HEX >> 16) & 0xff) as u8,
            ((FG_HEX >> 8) & 0xff) as u8,
            (FG_HEX & 0xff) as u8,
        );
        let sel_bg = Color::srgb_u8(
            ((SELECTION_HEX >> 16) & 0xff) as u8,
            ((SELECTION_HEX >> 8) & 0xff) as u8,
            (SELECTION_HEX & 0xff) as u8,
        );
        let match_bg = Color::srgba_u8(
            ((SEARCH_MATCH_HEX >> 16) & 0xff) as u8,
            ((SEARCH_MATCH_HEX >> 8) & 0xff) as u8,
            (SEARCH_MATCH_HEX & 0xff) as u8,
            220,
        );
        let active_match_bg = Color::srgb_u8(
            ((SEARCH_ACTIVE_HEX >> 16) & 0xff) as u8,
            ((SEARCH_ACTIVE_HEX >> 8) & 0xff) as u8,
            (SEARCH_ACTIVE_HEX & 0xff) as u8,
        );

        let mut render_sig = rune_hash((
            cols,
            rows,
            metrics.style.size.to_bits(),
            metrics.cell_w.to_bits(),
            metrics.cell_h.to_bits(),
            self.vector_box_drawing,
        ));
        if render_sig != self.last_render_sig {
            self.row_cache.clear();
            self.last_render_sig = render_sig;
        }
        let mut active_keys = Vec::with_capacity(rows);
        let mut out = Vec::with_capacity(rows);
        render_sig = render_sig.wrapping_add(0);

        for vp_row in 0..rows {
            let line = Line(vp_row as i32 - offset);
            let grid_row = &grid[line];

            // Compute row hash covering cells, selection slice, and search hits on this line.
            let mut h = std::collections::hash_map::DefaultHasher::new();
            cols.hash(&mut h);
            self.vector_box_drawing.hash(&mut h);
            metrics.cell_w.to_bits().hash(&mut h);
            metrics.cell_h.to_bits().hash(&mut h);
            let mut line_wraps = false;
            let mut has_wrap_spacer = false;
            for col in 0..cols {
                let c = &grid_row[Column(col)];
                c.c.hash(&mut h);
                hash_vte_color(c.fg, &mut h);
                hash_vte_color(c.bg, &mut h);
                c.flags.bits().hash(&mut h);
                if let Some(uc) = c.underline_color() {
                    hash_vte_color(uc, &mut h);
                }
                if col + 1 == cols {
                    line_wraps = c.flags.contains(Flags::WRAPLINE);
                    has_wrap_spacer = c.flags.contains(Flags::LEADING_WIDE_CHAR_SPACER);
                }
                if let Some(sr) = &sel_range {
                    sr.contains(Point::new(line, Column(col))).hash(&mut h);
                }
            }
            for (mi, m) in self.search_matches.iter().enumerate() {
                if m.line == line {
                    m.start_col.hash(&mut h);
                    m.end_col.hash(&mut h);
                    (self.active_match == Some(mi)).hash(&mut h);
                }
            }
            let key = h.finish() ^ render_sig;
            active_keys.push(key);
            if let Some(cached) = self.row_cache.get(&key) {
                out.push(cached.clone());
                continue;
            }

            let built = build_single_row(
                grid_row,
                line,
                cols,
                metrics,
                self.vector_box_drawing,
                bg_default,
                fg_default,
                sel_bg,
                match_bg,
                active_match_bg,
                sel_range.as_ref(),
                &self.search_matches,
                self.active_match,
                line_wraps,
                has_wrap_spacer,
            );
            let rc = Rc::new(built);
            self.row_cache.insert(key, rc.clone());
            out.push(rc);
        }

        // Keep cache bounded to current viewport + modest slack.
        if self.row_cache.len() > rows * 4 {
            self.row_cache.retain(|k, _| active_keys.contains(k));
        }

        out
    }

    /// Plain text of the entire buffer (scrollback + screen), useful for tests & diagnostics.
    pub fn dump_text(&self) -> String {
        let grid = self.term.grid();
        let cols = grid.columns();
        let start = -(grid.history_size() as i32);
        let end = grid.screen_lines() as i32;
        let mut out = String::new();
        for l in start..end {
            let row = &grid[Line(l)];
            let mut s = String::with_capacity(cols);
            for col in 0..cols {
                let c = &row[Column(col)];
                if c.flags.contains(Flags::WIDE_CHAR_SPACER) {
                    continue;
                }
                s.push(c.c);
            }
            out.push_str(s.trim_end());
            out.push('\n');
        }
        out
    }
}

fn rune_hash<T: Hash>(v: T) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    v.hash(&mut h);
    h.finish()
}

fn hash_vte_color(c: VteColor, h: &mut impl Hasher) {
    match c {
        VteColor::Named(n) => {
            0u8.hash(h);
            (n as u16).hash(h);
        }
        VteColor::Spec(Rgb { r, g, b }) => {
            1u8.hash(h);
            r.hash(h);
            g.hash(h);
            b.hash(h);
        }
        VteColor::Indexed(i) => {
            2u8.hash(h);
            i.hash(h);
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn build_row_public(
    grid_row: &alacritty_terminal::grid::Row<Cell>,
    line: Line,
    cols: usize,
    metrics: CellMetrics,
    vector_box_drawing: bool,
    bg_default: Color,
    fg_default: Color,
    sel_bg: Color,
    match_bg: Color,
    active_match_bg: Color,
    sel_range: Option<&alacritty_terminal::selection::SelectionRange>,
    search_matches: &[SearchMatch],
    active_match: Option<usize>,
    line_wraps: bool,
    has_wrap_spacer: bool,
) -> GridRow {
    build_single_row(
        grid_row,
        line,
        cols,
        metrics,
        vector_box_drawing,
        bg_default,
        fg_default,
        sel_bg,
        match_bg,
        active_match_bg,
        sel_range,
        search_matches,
        active_match,
        line_wraps,
        has_wrap_spacer,
    )
}

#[allow(clippy::too_many_arguments)]
fn build_single_row(
    grid_row: &alacritty_terminal::grid::Row<Cell>,
    line: Line,
    cols: usize,
    metrics: CellMetrics,
    vector_box_drawing: bool,
    bg_default: Color,
    fg_default: Color,
    sel_bg: Color,
    match_bg: Color,
    active_match_bg: Color,
    sel_range: Option<&alacritty_terminal::selection::SelectionRange>,
    search_matches: &[SearchMatch],
    active_match: Option<usize>,
    line_wraps: bool,
    has_wrap_spacer: bool,
) -> GridRow {
    let mut text = String::with_capacity(cols);
    let mut reading = String::with_capacity(cols);
    let mut spans: Vec<Span> = Vec::new();
    let mut decorations: Vec<TextDecoration> = Vec::new();
    let mut pinned: Vec<(u16, u16, String, TextStyle, Color, Option<TextDecoration>)> = Vec::new();
    let mut fills: Vec<(u16, u16, Color)> = Vec::new();
    let mut shape = Shape::new();
    let mut shape_used = false;

    let mut cur_fill: Option<(u16, u16, Color)> = None;
    let push_fill = |fills: &mut Vec<(u16, u16, Color)>,
                     cur: &mut Option<(u16, u16, Color)>,
                     col: u16,
                     color: Option<Color>| {
        match (cur.as_mut(), color) {
            (Some((_s, e, cc)), Some(nc)) if *cc == nc && *e == col => *e = col + 1,
            (_, Some(nc)) => {
                if let Some(prev) = cur.take() {
                    fills.push(prev);
                }
                *cur = Some((col, col + 1, nc));
            }
            (_, None) => {
                if let Some(prev) = cur.take() {
                    fills.push(prev);
                }
            }
        }
    };

    let mut cur_span: Option<(usize, usize, SpanKey)> = None;
    let mut col = 0usize;
    while col < cols {
        let cell = &grid_row[Column(col)];
        let ch = if cell.c == '\0' { ' ' } else { cell.c };
        let flags = cell.flags;

        // Determine selection & search overlay for this cell.
        let selected = sel_range.is_some_and(|sr| sr.contains(Point::new(line, Column(col))));
        let mut search_hit: Option<bool> = None; // Some(true) = active
        for (mi, m) in search_matches.iter().enumerate() {
            if m.line == line && col >= m.start_col && col <= m.end_col {
                let is_act = active_match == Some(mi);
                search_hit = Some(search_hit.unwrap_or(false) || is_act);
            }
        }

        // Resolve fg/bg including INVERSE, DIM, HIDDEN, selection, and search highlight.
        let mut fg = resolve_color(cell.fg, fg_default, bg_default, flags.contains(Flags::BOLD));
        let mut bg = resolve_color(cell.bg, fg_default, bg_default, false);
        let has_explicit_bg = !matches!(cell.bg, VteColor::Named(NamedColor::Background));
        if flags.contains(Flags::INVERSE) {
            std::mem::swap(&mut fg, &mut bg);
        }
        if flags.contains(Flags::DIM) {
            fg.a *= 0.62;
        }
        if flags.contains(Flags::HIDDEN) {
            fg = bg;
        }
        let mut fill_color: Option<Color> = if flags.contains(Flags::INVERSE) || has_explicit_bg {
            Some(bg)
        } else {
            None
        };
        if let Some(is_active) = search_hit {
            fill_color = Some(if is_active { active_match_bg } else { match_bg });
            if is_active {
                fg = Color::srgb_u8(0x11, 0x13, 0x15);
            }
        }
        if selected {
            fill_color = Some(sel_bg);
            fg = Color::srgb_u8(0xff, 0xff, 0xff);
        }
        push_fill(&mut fills, &mut cur_fill, col as u16, fill_color);

        // Skip wide-char spacers (the leading cell already emitted 2 placeholder spaces / pinned cell).
        if flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) {
            col += 1;
            continue;
        }

        let is_wide = flags.contains(Flags::WIDE_CHAR) || ch.width().unwrap_or(1) > 1;
        let cell_width_cols: u16 = if is_wide { 2 } else { 1 };
        let cell_x = col as f32 * metrics.cell_w;

        // Vector box-drawing / block elements for seam-free rendering.
        if vector_box_drawing && box_draw::is_box_or_block(ch) {
            let (next_shape, drew) = box_draw::draw_cell_symbol(
                shape,
                ch,
                cell_x,
                metrics.cell_w,
                metrics.cell_h,
                fg,
            );
            shape = next_shape;
            if drew {
                shape_used = true;
                text.push(' ');
                reading.push(ch);
                flush_span(&mut spans, &mut cur_span);
                col += 1;
                continue;
            }
        }

        let mut cell_style = metrics.style;
        if flags.contains(Flags::BOLD) {
            cell_style.weight = 700.0;
        }
        if flags.contains(Flags::ITALIC) {
            cell_style = cell_style.italic();
        }
        let deco_color = cell
            .underline_color()
            .map(|c| resolve_color(c, fg_default, bg_default, false))
            .unwrap_or(fg);

        let needs_pin = is_wide || !ch.is_ascii();
        if needs_pin {
            let mut cell_text = String::with_capacity(4);
            cell_text.push(ch);
            if let Some(zc) = cell.zerowidth() {
                for &z in zc {
                    cell_text.push(z);
                }
            }
            let deco = build_decoration(0..cell_text.len(), flags, deco_color);
            pinned.push((col as u16, cell_width_cols, cell_text, cell_style, fg, deco));
            // Reserve placeholder spaces in the narrow line so columns stay aligned.
            for _ in 0..cell_width_cols {
                text.push(' ');
            }
            reading.push(ch);
            flush_span(&mut spans, &mut cur_span);
            col += 1;
            continue;
        }

        let byte_start = text.len();
        text.push(ch);
        reading.push(ch);
        let byte_end = text.len();

        let skey = SpanKey {
            fg: color_bits(fg),
            bold: flags.contains(Flags::BOLD),
            italic: flags.contains(Flags::ITALIC),
        };
        if let Some((_ss, se, prev)) = cur_span.as_mut() {
            if *prev == skey && *se == byte_start {
                *se = byte_end;
            } else {
                flush_span(&mut spans, &mut cur_span);
                cur_span = Some((byte_start, byte_end, skey));
            }
        } else {
            cur_span = Some((byte_start, byte_end, skey));
        }

        if let Some(deco) = build_decoration(byte_start..byte_end, flags, deco_color) {
            decorations.push(deco);
        }
        if flags.contains(Flags::STRIKEOUT) {
            decorations.push(TextDecoration::strikethrough(byte_start..byte_end).color(fg));
        }

        col += 1;
    }

    if let Some(last) = cur_fill.take() {
        fills.push(last);
    }
    flush_span(&mut spans, &mut cur_span);

    let mut row = GridRow::new(text, spans, metrics.style)
        .color(fg_default)
        .byte_order(true)
        .wraps(line_wraps);
    if has_wrap_spacer {
        row = row.wrap_spacer();
    }
    for (s, e, c) in fills {
        row = row.fill(s, e, c);
    }
    for (c, w, txt, st, col_fg, deco) in pinned {
        row = row.cell(c, w, txt, st, col_fg);
        if let Some(d) = deco {
            row = row.cell_decoration(c, d);
        }
    }
    if !decorations.is_empty() {
        row = row.text_decorations(decorations);
    }
    if shape_used {
        row = row.shape(shape).reading_line(reading);
    }
    row
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct SpanKey {
    fg: [u32; 4],
    bold: bool,
    italic: bool,
}

fn color_bits(c: Color) -> [u32; 4] {
    [c.r.to_bits(), c.g.to_bits(), c.b.to_bits(), c.a.to_bits()]
}

fn bits_color(b: [u32; 4]) -> Color {
    Color {
        r: f32::from_bits(b[0]),
        g: f32::from_bits(b[1]),
        b: f32::from_bits(b[2]),
        a: f32::from_bits(b[3]),
    }
}

fn flush_span(spans: &mut Vec<Span>, cur: &mut Option<(usize, usize, SpanKey)>) {
    if let Some((start, end, key)) = cur.take() {
        let mut s = Span::new(start, end).color(bits_color(key.fg));
        if key.bold {
            s = s.weight(700.0);
        }
        if key.italic {
            s = s.italic();
        }
        spans.push(s);
    }
}

fn build_decoration(range: std::ops::Range<usize>, flags: Flags, color: Color) -> Option<TextDecoration> {
    if flags.contains(Flags::DOUBLE_UNDERLINE) {
        Some(TextDecoration::underline(range).double().color(color))
    } else if flags.contains(Flags::UNDERCURL) {
        Some(TextDecoration::underline(range).wavy().color(color))
    } else if flags.contains(Flags::DOTTED_UNDERLINE) {
        Some(TextDecoration::underline(range).dotted().color(color))
    } else if flags.contains(Flags::DASHED_UNDERLINE) {
        Some(TextDecoration::underline(range).dashed().color(color))
    } else if flags.contains(Flags::UNDERLINE) {
        Some(TextDecoration::underline(range).solid().color(color))
    } else {
        None
    }
}

fn resolve_color(c: VteColor, fg_default: Color, bg_default: Color, bold: bool) -> Color {
    match c {
        VteColor::Spec(Rgb { r, g, b }) => Color::srgb_u8(r, g, b),
        VteColor::Indexed(idx) => indexed_color(idx),
        VteColor::Named(named) => match named {
            NamedColor::Foreground | NamedColor::BrightForeground => fg_default,
            NamedColor::DimForeground => {
                let mut f = fg_default;
                f.a *= 0.7;
                f
            }
            NamedColor::Background => bg_default,
            NamedColor::Black if bold => indexed_color(8),
            NamedColor::Red if bold => indexed_color(9),
            NamedColor::Green if bold => indexed_color(10),
            NamedColor::Yellow if bold => indexed_color(11),
            NamedColor::Blue if bold => indexed_color(12),
            NamedColor::Magenta if bold => indexed_color(13),
            NamedColor::Cyan if bold => indexed_color(14),
            NamedColor::White if bold => indexed_color(15),
            NamedColor::Black => indexed_color(0),
            NamedColor::Red => indexed_color(1),
            NamedColor::Green => indexed_color(2),
            NamedColor::Yellow => indexed_color(3),
            NamedColor::Blue => indexed_color(4),
            NamedColor::Magenta => indexed_color(5),
            NamedColor::Cyan => indexed_color(6),
            NamedColor::White => indexed_color(7),
            NamedColor::BrightBlack => indexed_color(8),
            NamedColor::BrightRed => indexed_color(9),
            NamedColor::BrightGreen => indexed_color(10),
            NamedColor::BrightYellow => indexed_color(11),
            NamedColor::BrightBlue => indexed_color(12),
            NamedColor::BrightMagenta => indexed_color(13),
            NamedColor::BrightCyan => indexed_color(14),
            NamedColor::BrightWhite => indexed_color(15),
            _ => fg_default,
        },
    }
}

/// BLDesk / Bootstrap dark ANSI 16 palette + standard xterm 256-color cube & greyscale ramp.
fn indexed_color(idx: u8) -> Color {
    const ANSI16: [(u8, u8, u8); 16] = [
        (0x21, 0x25, 0x29), // 0 black
        (0xe0, 0x5d, 0x5d), // 1 red
        (0x4c, 0xc3, 0x8a), // 2 green
        (0xf1, 0xca, 0x00), // 3 yellow (BLDesk accent)
        (0x4d, 0xa3, 0xff), // 4 blue
        (0xc6, 0x78, 0xdd), // 5 magenta
        (0x56, 0xb6, 0xc2), // 6 cyan
        (0xde, 0xe2, 0xe6), // 7 white
        (0x6c, 0x75, 0x7d), // 8 bright black
        (0xff, 0x7b, 0x7b), // 9 bright red
        (0x6f, 0xe3, 0xab), // 10 bright green
        (0xff, 0xe0, 0x66), // 11 bright yellow
        (0x74, 0xc0, 0xfc), // 12 bright blue
        (0xd8, 0x9b, 0xeb), // 13 bright magenta
        (0x76, 0xd4, 0xe0), // 14 bright cyan
        (0xf8, 0xf9, 0xfa), // 15 bright white
    ];
    if idx < 16 {
        let (r, g, b) = ANSI16[idx as usize];
        return Color::srgb_u8(r, g, b);
    }
    if idx < 232 {
        let n = idx - 16;
        let levels = [0u8, 95, 135, 175, 215, 255];
        let r = levels[(n / 36) as usize];
        let g = levels[((n / 6) % 6) as usize];
        let b = levels[(n % 6) as usize];
        return Color::srgb_u8(r, g, b);
    }
    let v = 8 + (idx - 232) * 10;
    Color::srgb_u8(v, v, v)
}
