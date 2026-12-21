//! Crisp, seam-free vector geometry for Unicode Box Drawing (`U+2500..=U+257F`) and Block
//! Elements (`U+2580..=U+259F`), drawn on [`rune::GridRow::shape`] directly over the cell grid.
//!
//! Why: font glyphs for `│`, `─`, `┼`, `█`, and `░` often leave 1–2 px seams between rows when
//! `cell_h` exceeds the font's ink ascent+descent, or shift columns if drawn by a fallback font.
//! Vector overlays guarantee exact edge-to-edge joins at every DPI and zoom level.

use rune::{Color, Shape};

/// Returns `true` if `ch` is handled by [`draw_cell_symbol`].
pub fn is_box_or_block(ch: char) -> bool {
    matches!(
        ch,
        '─' | '━'
            | '│'
            | '┃'
            | '┌'
            | '┐'
            | '└'
            | '┘'
            | '├'
            | '┤'
            | '┬'
            | '┴'
            | '┼'
            | '┏'
            | '┓'
            | '┗'
            | '┛'
            | '┣'
            | '┫'
            | '┳'
            | '┻'
            | '╋'
            | '═'
            | '║'
            | '╔'
            | '╗'
            | '╚'
            | '╝'
            | '╠'
            | '╣'
            | '╦'
            | '╩'
            | '╬'
            | '╭'
            | '╮'
            | '╯'
            | '╰'
            | '█'
            | '▀'
            | '▄'
            | '▌'
            | '▐'
            | '░'
            | '▒'
            | '▓'
            | '■'
            | '▁'
            | '▂'
            | '▃'
            | '▅'
            | '▆'
            | '▇'
    )
}

fn alpha(mut c: Color, a: f32) -> Color {
    c.a *= a;
    c
}

/// Appends seam-free rects for `ch` inside cell `(x, 0, cw, ch_h)` to `shape`.
/// Returns `true` if the character was drawn as vector geometry.
pub fn draw_cell_symbol(
    shape: Shape,
    ch: char,
    x: f32,
    cw: f32,
    h: f32,
    fg: Color,
) -> (Shape, bool) {
    let thin = (cw * 0.13).clamp(1.0, 1.5);
    let thick = (cw * 0.25).clamp(2.0, 3.0);
    let mx = x + (cw - thin) * 0.5;
    let my = (h - thin) * 0.5;
    let tx = x + (cw - thick) * 0.5;
    let ty = (h - thick) * 0.5;
    let gap = thin * 1.4;

    let h_line = |s: Shape, y: f32, t: f32, x0: f32, x1: f32| s.rect([x0, y, x1 - x0, t], fg);
    let v_line = |s: Shape, lx: f32, t: f32, y0: f32, y1: f32| s.rect([lx, y0, t, y1 - y0], fg);

    let s = match ch {
        // Light lines
        '─' => h_line(shape, my, thin, x, x + cw),
        '│' => v_line(shape, mx, thin, 0.0, h),
        '┌' | '╭' => {
            let s = h_line(shape, my, thin, mx, x + cw);
            v_line(s, mx, thin, my, h)
        }
        '┐' | '╮' => {
            let s = h_line(shape, my, thin, x, mx + thin);
            v_line(s, mx, thin, my, h)
        }
        '└' | '╰' => {
            let s = h_line(shape, my, thin, mx, x + cw);
            v_line(s, mx, thin, 0.0, my + thin)
        }
        '┘' | '╯' => {
            let s = h_line(shape, my, thin, x, mx + thin);
            v_line(s, mx, thin, 0.0, my + thin)
        }
        '├' => {
            let s = v_line(shape, mx, thin, 0.0, h);
            h_line(s, my, thin, mx, x + cw)
        }
        '┤' => {
            let s = v_line(shape, mx, thin, 0.0, h);
            h_line(s, my, thin, x, mx + thin)
        }
        '┬' => {
            let s = h_line(shape, my, thin, x, x + cw);
            v_line(s, mx, thin, my, h)
        }
        '┴' => {
            let s = h_line(shape, my, thin, x, x + cw);
            v_line(s, mx, thin, 0.0, my + thin)
        }
        '┼' => {
            let s = h_line(shape, my, thin, x, x + cw);
            v_line(s, mx, thin, 0.0, h)
        }

        // Heavy lines
        '━' => h_line(shape, ty, thick, x, x + cw),
        '┃' => v_line(shape, tx, thick, 0.0, h),
        '┏' => {
            let s = h_line(shape, ty, thick, tx, x + cw);
            v_line(s, tx, thick, ty, h)
        }
        '┓' => {
            let s = h_line(shape, ty, thick, x, tx + thick);
            v_line(s, tx, thick, ty, h)
        }
        '┗' => {
            let s = h_line(shape, ty, thick, tx, x + cw);
            v_line(s, tx, thick, 0.0, ty + thick)
        }
        '┛' => {
            let s = h_line(shape, ty, thick, x, tx + thick);
            v_line(s, tx, thick, 0.0, ty + thick)
        }
        '┣' => {
            let s = v_line(shape, tx, thick, 0.0, h);
            h_line(s, ty, thick, tx, x + cw)
        }
        '┫' => {
            let s = v_line(shape, tx, thick, 0.0, h);
            h_line(s, ty, thick, x, tx + thick)
        }
        '┳' => {
            let s = h_line(shape, ty, thick, x, x + cw);
            v_line(s, tx, thick, ty, h)
        }
        '┻' => {
            let s = h_line(shape, ty, thick, x, x + cw);
            v_line(s, tx, thick, 0.0, ty + thick)
        }
        '╋' => {
            let s = h_line(shape, ty, thick, x, x + cw);
            v_line(s, tx, thick, 0.0, h)
        }

        // Double lines
        '═' => {
            let s = h_line(shape, my - gap * 0.5, thin, x, x + cw);
            h_line(s, my + gap * 0.5 + thin, thin, x, x + cw)
        }
        '║' => {
            let s = v_line(shape, mx - gap * 0.5, thin, 0.0, h);
            v_line(s, mx + gap * 0.5 + thin, thin, 0.0, h)
        }
        '╔' => {
            let top = my - gap * 0.5;
            let bot = my + gap * 0.5 + thin;
            let left = mx - gap * 0.5;
            let right = mx + gap * 0.5 + thin;
            let s = h_line(shape, top, thin, left, x + cw);
            let s = h_line(s, bot, thin, right, x + cw);
            let s = v_line(s, left, thin, top, h);
            v_line(s, right, thin, bot, h)
        }
        '╗' => {
            let top = my - gap * 0.5;
            let bot = my + gap * 0.5 + thin;
            let left = mx - gap * 0.5;
            let right = mx + gap * 0.5 + thin;
            let s = h_line(shape, top, thin, x, right + thin);
            let s = h_line(s, bot, thin, x, left + thin);
            let s = v_line(s, right, thin, top, h);
            v_line(s, left, thin, bot, h)
        }
        '╚' => {
            let top = my - gap * 0.5;
            let bot = my + gap * 0.5 + thin;
            let left = mx - gap * 0.5;
            let right = mx + gap * 0.5 + thin;
            let s = h_line(shape, top, thin, right, x + cw);
            let s = h_line(s, bot, thin, left, x + cw);
            let s = v_line(s, left, thin, 0.0, bot + thin);
            v_line(s, right, thin, 0.0, top + thin)
        }
        '╝' => {
            let top = my - gap * 0.5;
            let bot = my + gap * 0.5 + thin;
            let left = mx - gap * 0.5;
            let right = mx + gap * 0.5 + thin;
            let s = h_line(shape, top, thin, x, left + thin);
            let s = h_line(s, bot, thin, x, right + thin);
            let s = v_line(s, right, thin, 0.0, bot + thin);
            v_line(s, left, thin, 0.0, top + thin)
        }
        '╠' => {
            let top = my - gap * 0.5;
            let bot = my + gap * 0.5 + thin;
            let left = mx - gap * 0.5;
            let right = mx + gap * 0.5 + thin;
            let s = v_line(shape, left, thin, 0.0, h);
            let s = v_line(s, right, thin, 0.0, top + thin);
            let s = v_line(s, right, thin, bot, h);
            let s = h_line(s, top, thin, right, x + cw);
            h_line(s, bot, thin, right, x + cw)
        }
        '╣' => {
            let top = my - gap * 0.5;
            let bot = my + gap * 0.5 + thin;
            let left = mx - gap * 0.5;
            let right = mx + gap * 0.5 + thin;
            let s = v_line(shape, right, thin, 0.0, h);
            let s = v_line(s, left, thin, 0.0, top + thin);
            let s = v_line(s, left, thin, bot, h);
            let s = h_line(s, top, thin, x, left + thin);
            h_line(s, bot, thin, x, left + thin)
        }
        '╦' => {
            let top = my - gap * 0.5;
            let bot = my + gap * 0.5 + thin;
            let left = mx - gap * 0.5;
            let right = mx + gap * 0.5 + thin;
            let s = h_line(shape, top, thin, x, x + cw);
            let s = h_line(s, bot, thin, x, left + thin);
            let s = h_line(s, bot, thin, right, x + cw);
            let s = v_line(s, left, thin, bot, h);
            v_line(s, right, thin, bot, h)
        }
        '╩' => {
            let top = my - gap * 0.5;
            let bot = my + gap * 0.5 + thin;
            let left = mx - gap * 0.5;
            let right = mx + gap * 0.5 + thin;
            let s = h_line(shape, bot, thin, x, x + cw);
            let s = h_line(s, top, thin, x, left + thin);
            let s = h_line(s, top, thin, right, x + cw);
            let s = v_line(s, left, thin, 0.0, top + thin);
            v_line(s, right, thin, 0.0, top + thin)
        }
        '╬' => {
            let top = my - gap * 0.5;
            let bot = my + gap * 0.5 + thin;
            let left = mx - gap * 0.5;
            let right = mx + gap * 0.5 + thin;
            let s = h_line(shape, top, thin, x, left + thin);
            let s = h_line(s, top, thin, right, x + cw);
            let s = h_line(s, bot, thin, x, left + thin);
            let s = h_line(s, bot, thin, right, x + cw);
            let s = v_line(s, left, thin, 0.0, top + thin);
            let s = v_line(s, left, thin, bot, h);
            let s = v_line(s, right, thin, 0.0, top + thin);
            v_line(s, right, thin, bot, h)
        }

        // Block elements
        '█' => shape.rect([x, 0.0, cw, h], fg),
        '▀' => shape.rect([x, 0.0, cw, h * 0.5], fg),
        '▄' => shape.rect([x, h * 0.5, cw, h * 0.5], fg),
        '▌' => shape.rect([x, 0.0, cw * 0.5, h], fg),
        '▐' => shape.rect([x + cw * 0.5, 0.0, cw * 0.5, h], fg),
        '░' => shape.rect([x, 0.0, cw, h], alpha(fg, 0.25)),
        '▒' => shape.rect([x, 0.0, cw, h], alpha(fg, 0.5)),
        '▓' => shape.rect([x, 0.0, cw, h], alpha(fg, 0.75)),
        '■' => shape.rect([x + cw * 0.15, h * 0.25, cw * 0.7, h * 0.5], fg),
        '▁' => shape.rect([x, h * 0.875, cw, h * 0.125], fg),
        '▂' => shape.rect([x, h * 0.75, cw, h * 0.25], fg),
        '▃' => shape.rect([x, h * 0.625, cw, h * 0.375], fg),
        '▅' => shape.rect([x, h * 0.375, cw, h * 0.625], fg),
        '▆' => shape.rect([x, h * 0.25, cw, h * 0.75], fg),
        '▇' => shape.rect([x, h * 0.125, cw, h * 0.875], fg),

        _ => return (shape, false),
    };
    (s, true)
}
