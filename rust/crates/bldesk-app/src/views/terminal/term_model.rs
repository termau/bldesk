//! Terminal state model over `alacritty_terminal::Term` with **`RefCell` `Rc<GridRow>` caching**
//! so unchanged rows replay Rune's GPU `DrawnRow` instance cache across frames even inside
//! read-only `view(&AppState)` calls!

use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::rc::Rc;
use std::sync::{Arc, Mutex};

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

use super::box_draw;

pub const DEFAULT_SCROLLBACK: usize = 5000;
pub const BG_HEX: u32 = 0x212529;
pub const FG_HEX: u32 = 0xf8f9fa;
pub const CURSOR_HEX: u32 = 0xf1ca00;
pub const SELECTION_HEX: u32 = 0x017cb6;
pub const SEARCH_MATCH_HEX: u32 = 0x8a6d00;
pub const SEARCH_ACTIVE_HEX: u32 = 0xf1ca00;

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

#[derive(Clone, Default)]
pub struct TermEvents {
    pub title: Option<String>,
    pub pty_replies: Vec<Vec<u8>>,
    pub bells: u64,
}

#[derive(Clone)]
pub struct EventProxy(pub Arc<Mutex<TermEvents>>);

impl EventListener for EventProxy {
    fn send_event(&self, event: Event) {
        if let Ok(mut ev) = self.0.lock() {
            match event {
                Event::Title(t) => ev.title = Some(t),
                Event::ResetTitle => ev.title = None,
                Event::Bell => ev.bells += 1,
                Event::PtyWrite(s) => ev.pty_replies.push(s.into_bytes()),
                _ => {}
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SearchMatch {
    pub line: Line,
    pub start_col: usize,
    pub end_col: usize,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CellMetrics {
    pub cell_w: f32,
    pub cell_h: f32,
    pub style: TextStyle,
}

impl CellMetrics {
    pub fn measure(font_size: f32, line_height_ratio: f32) -> Self {
        let line_h = (font_size * line_height_ratio).round().max(font_size);
        let style = TextStyle::new(font_size, 400.0)
            .family(Family::SystemMono)
            .lh(line_h);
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

#[derive(Default)]
struct RowCache {
    last_render_sig: u64,
    rows: HashMap<u64, Rc<GridRow>>,
}

/// Wrapper owning `alacritty_terminal::Term`, VTE parser, search state, and `RefCell` `GridRow` cache.
pub struct TerminalModel {
    pub term: Term<EventProxy>,
    processor: Processor,
    pub events: Arc<Mutex<TermEvents>>,
    pub search_query: String,
    pub search_matches: Vec<SearchMatch>,
    pub active_match: Option<usize>,
    pub vector_box_drawing: bool,
    revision: u64,
    row_cache: RefCell<RowCache>,
}

impl TerminalModel {
    pub fn new(cols: u16, rows: u16) -> Self {
        let events = Arc::new(Mutex::new(TermEvents::default()));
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
            row_cache: RefCell::new(RowCache::default()),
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
        self.events
            .lock()
            .map(|mut ev| std::mem::take(&mut ev.pty_replies))
            .unwrap_or_default()
    }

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
        self.row_cache.borrow_mut().rows.clear();
        if !self.search_query.is_empty() {
            self.recompute_search(false);
        }
        true
    }

    pub fn scroll_lines(&mut self, delta: i32) {
        if delta != 0 {
            self.term.scroll_display(Scroll::Delta(delta));
            self.revision = self.revision.wrapping_add(1);
        }
    }

    pub fn scroll_page_up(&mut self) {
        self.term.scroll_display(Scroll::PageUp);
        self.revision = self.revision.wrapping_add(1);
    }

    pub fn scroll_page_down(&mut self) {
        self.term.scroll_display(Scroll::PageDown);
        self.revision = self.revision.wrapping_add(1);
    }

    pub fn scroll_bottom(&mut self) {
        self.term.scroll_display(Scroll::Bottom);
        self.revision = self.revision.wrapping_add(1);
    }

    pub fn viewport_to_point(&self, col: usize, vp_row: usize) -> Point {
        let cols = self.term.grid().columns().saturating_sub(1);
        let rows = self.term.grid().screen_lines().saturating_sub(1);
        let offset = self.term.grid().display_offset() as i32;
        Point::new(
            Line(vp_row.min(rows) as i32 - offset),
            Column(col.min(cols)),
        )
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
        let next = self
            .active_match
            .map(|i| (i + 1) % self.search_matches.len())
            .unwrap_or(0);
        self.active_match = Some(next);
        let m = self.search_matches[next];
        self.term
            .scroll_to_point(Point::new(m.line, Column(m.start_col)));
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
        self.term
            .scroll_to_point(Point::new(m.line, Column(m.start_col)));
        self.revision = self.revision.wrapping_add(1);
        Some(m)
    }

    pub fn search_count(&self) -> (usize, usize) {
        match self.active_match {
            Some(i) => (i + 1, self.search_matches.len()),
            None => (0, self.search_matches.len()),
        }
    }

    fn recompute_search(&mut self, jump_to_match: bool) {
        self.search_matches.clear();
        let needle_chars: Vec<char> = self.search_query.to_lowercase().chars().collect();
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
                    self.search_matches.push(SearchMatch {
                        line,
                        start_col: line_chars[i].1,
                        end_col: line_chars[i + needle_chars.len() - 1].1,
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
            let idx = self.search_matches.len() - 1;
            self.active_match = Some(idx);
            let m = self.search_matches[idx];
            self.term
                .scroll_to_point(Point::new(m.line, Column(m.start_col)));
        } else {
            self.active_match = self
                .active_match
                .map(|i| i.min(self.search_matches.len() - 1))
                .or(Some(0));
        }
    }

    /// Builds `Vec<Rc<GridRow>>` using the interior `RefCell` cache so unchanged rows
    /// share the exact same `Rc<GridRow>` pointer across frames for Rune's GPU `DrawnRow` cache.
    pub fn build_grid_rows_cached(&self, metrics: CellMetrics) -> Vec<Rc<GridRow>> {
        let grid = self.term.grid();
        let cols = grid.columns();
        let rows = grid.screen_lines();
        let offset = grid.display_offset() as i32;
        let sel_range = self
            .term
            .selection
            .as_ref()
            .and_then(|s| s.to_range(&self.term));
        let bg_default = color_u32(BG_HEX);
        let fg_default = color_u32(FG_HEX);
        let sel_bg = color_u32(SELECTION_HEX);
        let match_bg = Color::srgba_u8(
            ((SEARCH_MATCH_HEX >> 16) & 0xff) as u8,
            ((SEARCH_MATCH_HEX >> 8) & 0xff) as u8,
            (SEARCH_MATCH_HEX & 0xff) as u8,
            220,
        );
        let active_match_bg = color_u32(SEARCH_ACTIVE_HEX);

        let render_sig = hash_val(&(
            cols,
            rows,
            metrics.style.size.to_bits(),
            metrics.cell_w.to_bits(),
            metrics.cell_h.to_bits(),
            self.vector_box_drawing,
        ));
        let mut cache = self.row_cache.borrow_mut();
        if render_sig != cache.last_render_sig {
            cache.rows.clear();
            cache.last_render_sig = render_sig;
        }

        let mut active_keys = Vec::with_capacity(rows);
        let mut out = Vec::with_capacity(rows);
        for vp_row in 0..rows {
            let line = Line(vp_row as i32 - offset);
            let grid_row = &grid[line];

            let mut h = std::collections::hash_map::DefaultHasher::new();
            cols.hash(&mut h);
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
            if let Some(cached) = cache.rows.get(&key) {
                out.push(cached.clone());
                continue;
            }
            let built = Rc::new(build_single_row(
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
            ));
            cache.rows.insert(key, built.clone());
            out.push(built);
        }

        if cache.rows.len() > rows * 4 {
            cache.rows.retain(|k, _| active_keys.contains(k));
        }
        if out.is_empty() {
            out.push(Rc::new(GridRow::new("", Vec::new(), metrics.style)));
        }
        out
    }

    pub fn cached_row_count(&self) -> usize {
        self.row_cache.borrow().rows.len()
    }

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

pub fn color_u32(hex: u32) -> Color {
    Color::srgb_u8(
        ((hex >> 16) & 0xff) as u8,
        ((hex >> 8) & 0xff) as u8,
        (hex & 0xff) as u8,
    )
}

fn hash_val<T: Hash>(v: &T) -> u64 {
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

#[derive(Clone, Copy, PartialEq, Eq)]
struct SpanKey {
    fg: [u8; 4],
    bold: bool,
    italic: bool,
}

fn color_key(c: Color) -> [u8; 4] {
    [
        (c.r.clamp(0.0, 1.0) * 255.0).round() as u8,
        (c.g.clamp(0.0, 1.0) * 255.0).round() as u8,
        (c.b.clamp(0.0, 1.0) * 255.0).round() as u8,
        (c.a.clamp(0.0, 1.0) * 255.0).round() as u8,
    ]
}

fn flush_span(spans: &mut Vec<Span>, cur: &mut Option<(usize, usize, SpanKey)>) {
    if let Some((start, end, key)) = cur.take()
        && end > start
    {
        let color = Color::srgba_u8(key.fg[0], key.fg[1], key.fg[2], key.fg[3]);
        let mut s = Span::new(start, end).color(color);
        if key.bold {
            s = s.weight(700.0);
        }
        if key.italic {
            s = s.italic();
        }
        spans.push(s);
    }
}

fn resolve_color(c: VteColor, fg_default: Color, bg_default: Color, bold: bool) -> Color {
    match c {
        VteColor::Spec(Rgb { r, g, b }) => Color::srgb_u8(r, g, b),
        VteColor::Named(n) => {
            let bright = |idx: usize| ansi_color(idx);
            match n {
                NamedColor::Foreground | NamedColor::BrightForeground => fg_default,
                NamedColor::Background => bg_default,
                NamedColor::DimForeground => fg_default.alpha(0.65),
                NamedColor::Cursor => color_u32(CURSOR_HEX),
                NamedColor::Black => bright(if bold { 8 } else { 0 }),
                NamedColor::Red => bright(if bold { 9 } else { 1 }),
                NamedColor::Green => bright(if bold { 10 } else { 2 }),
                NamedColor::Yellow => bright(if bold { 11 } else { 3 }),
                NamedColor::Blue => bright(if bold { 12 } else { 4 }),
                NamedColor::Magenta => bright(if bold { 13 } else { 5 }),
                NamedColor::Cyan => bright(if bold { 14 } else { 6 }),
                NamedColor::White => bright(if bold { 15 } else { 7 }),
                NamedColor::BrightBlack => bright(8),
                NamedColor::BrightRed => bright(9),
                NamedColor::BrightGreen => bright(10),
                NamedColor::BrightYellow => bright(11),
                NamedColor::BrightBlue => bright(12),
                NamedColor::BrightMagenta => bright(13),
                NamedColor::BrightCyan => bright(14),
                NamedColor::BrightWhite => bright(15),
                _ => fg_default,
            }
        }
        VteColor::Indexed(i) => {
            if i < 16 {
                ansi_color(i as usize)
            } else if i < 232 {
                let n = i - 16;
                let r = n / 36;
                let g = (n % 36) / 6;
                let b = n % 6;
                let chan = |v: u8| if v == 0 { 0 } else { 55 + v * 40 };
                Color::srgb_u8(chan(r), chan(g), chan(b))
            } else {
                let v = 8 + (i - 232) * 10;
                Color::srgb_u8(v, v, v)
            }
        }
    }
}

fn ansi_color(idx: usize) -> Color {
    const TABLE: [u32; 16] = [
        0x212529, 0xe05d5d, 0x4cc38a, 0xf1ca00, 0x3b8eea, 0xc678dd, 0x56b6c2, 0xdbe0e5, 0x6c757d,
        0xff7b7b, 0x6ee7a8, 0xffe066, 0x6cb6ff, 0xdda0ff, 0x76d6e4, 0xffffff,
    ];
    color_u32(TABLE[idx.min(15)])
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
    let mut spans: Vec<Span> = Vec::new();
    let mut decorations: Vec<TextDecoration> = Vec::new();
    let mut fills: Vec<(u16, u16, Color)> = Vec::new();
    let mut shape = Shape::new();
    let mut shape_used = false;
    let mut cur_fill: Option<(u16, u16, Color)> = None;
    let mut cur_span: Option<(usize, usize, SpanKey)> = None;

    for col in 0..cols {
        let cell = &grid_row[Column(col)];
        let ch = if cell.c == '\0' { ' ' } else { cell.c };
        let flags = cell.flags;

        let selected = sel_range.is_some_and(|sr| sr.contains(Point::new(line, Column(col))));
        let mut search_hit: Option<bool> = None;
        for (mi, m) in search_matches.iter().enumerate() {
            if m.line == line && col >= m.start_col && col <= m.end_col {
                search_hit = Some(search_hit.unwrap_or(false) || active_match == Some(mi));
            }
        }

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
            fg = Color::WHITE;
        }

        match (cur_fill.as_mut(), fill_color) {
            (Some((_s, e, cc)), Some(nc)) if *cc == nc && *e == col as u16 => *e = col as u16 + 1,
            (_, Some(nc)) => {
                if let Some(prev) = cur_fill.take() {
                    fills.push(prev);
                }
                cur_fill = Some((col as u16, col as u16 + 1, nc));
            }
            (_, None) => {
                if let Some(prev) = cur_fill.take() {
                    fills.push(prev);
                }
            }
        }

        if flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) {
            continue;
        }

        if vector_box_drawing && box_draw::is_box_or_block(ch) {
            let (next_shape, drew) = box_draw::draw_cell_symbol(
                shape,
                ch,
                col as f32 * metrics.cell_w,
                metrics.cell_w,
                metrics.cell_h,
                fg,
            );
            shape = next_shape;
            if drew {
                shape_used = true;
                text.push(' ');
                flush_span(&mut spans, &mut cur_span);
                continue;
            }
        }

        let start_b = text.len();
        text.push(ch);
        let end_b = text.len();
        if flags.contains(Flags::WIDE_CHAR) {
            text.push(' ');
        }

        let key = SpanKey {
            fg: color_key(fg),
            bold: flags.contains(Flags::BOLD),
            italic: flags.contains(Flags::ITALIC),
        };
        match cur_span.as_mut() {
            Some((_s, e, k)) if *k == key && *e == start_b => *e = end_b,
            _ => {
                flush_span(&mut spans, &mut cur_span);
                cur_span = Some((start_b, end_b, key));
            }
        }

        if flags.intersects(Flags::ALL_UNDERLINES) {
            decorations.push(TextDecoration::underline(start_b..end_b).solid().color(fg));
        }
        if flags.contains(Flags::STRIKEOUT) {
            decorations.push(TextDecoration::strikethrough(start_b..end_b).color(fg));
        }
    }
    if let Some(prev) = cur_fill.take() {
        fills.push(prev);
    }
    flush_span(&mut spans, &mut cur_span);

    let mut row = GridRow::new(text, spans, metrics.style).color(fg_default);
    for (s, e, c) in fills {
        row = row.fill(s, e, c);
    }
    if !decorations.is_empty() {
        row = row.text_decorations(decorations);
    }
    if shape_used {
        row = row.shape(shape);
    }
    if line_wraps {
        row = row.wraps(true);
    }
    let _ = has_wrap_spacer;
    row
}
