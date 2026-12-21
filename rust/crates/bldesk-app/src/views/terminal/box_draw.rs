//! Crisp, seam-free vector geometry for Unicode Box Drawing (`U+2500..=U+257F`) and Block
//! Elements (`U+2580..=U+259F`), drawn on [`rune::el::GridRow::shape`] directly over the cell grid.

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

/// Appends seam-free rects for `ch` inside cell `(x, 0, cw, h)` to `shape`.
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
        '─' => h_line(shape, my, thin, x, x + cw),
        '│' => v_line(shape, mx, thin, 0.0, h),
        '┌' | '╭' => v_line(h_line(shape, my, thin, mx, x + cw), mx, thin, my, h),
        '┐' | '╮' => v_line(h_line(shape, my, thin, x, mx + thin), mx, thin, my, h),
        '└' | '╰' => v_line(
            h_line(shape, my, thin, mx, x + cw),
            mx,
            thin,
            0.0,
            my + thin,
        ),
        '┘' | '╯' => v_line(
            h_line(shape, my, thin, x, mx + thin),
            mx,
            thin,
            0.0,
            my + thin,
        ),
        '├' => h_line(v_line(shape, mx, thin, 0.0, h), my, thin, mx, x + cw),
        '┤' => h_line(v_line(shape, mx, thin, 0.0, h), my, thin, x, mx + thin),
        '┬' => v_line(h_line(shape, my, thin, x, x + cw), mx, thin, my, h),
        '┴' => v_line(h_line(shape, my, thin, x, x + cw), mx, thin, 0.0, my + thin),
        '┼' => v_line(h_line(shape, my, thin, x, x + cw), mx, thin, 0.0, h),

        '━' => h_line(shape, ty, thick, x, x + cw),
        '┃' => v_line(shape, tx, thick, 0.0, h),
        '┏' => v_line(h_line(shape, ty, thick, tx, x + cw), tx, thick, ty, h),
        '┓' => v_line(h_line(shape, ty, thick, x, tx + thick), tx, thick, ty, h),
        '┗' => v_line(
            h_line(shape, ty, thick, tx, x + cw),
            tx,
            thick,
            0.0,
            ty + thick,
        ),
        '┛' => v_line(
            h_line(shape, ty, thick, x, tx + thick),
            tx,
            thick,
            0.0,
            ty + thick,
        ),
        '┣' => h_line(v_line(shape, tx, thick, 0.0, h), ty, thick, tx, x + cw),
        '┫' => h_line(v_line(shape, tx, thick, 0.0, h), ty, thick, x, tx + thick),
        '┳' => v_line(h_line(shape, ty, thick, x, x + cw), tx, thick, ty, h),
        '┻' => v_line(
            h_line(shape, ty, thick, x, x + cw),
            tx,
            thick,
            0.0,
            ty + thick,
        ),
        '╋' => v_line(h_line(shape, ty, thick, x, x + cw), tx, thick, 0.0, h),

        '═' => h_line(
            h_line(shape, my - gap * 0.5, thin, x, x + cw),
            my + gap * 0.5 + thin,
            thin,
            x,
            x + cw,
        ),
        '║' => v_line(
            v_line(shape, mx - gap * 0.5, thin, 0.0, h),
            mx + gap * 0.5 + thin,
            thin,
            0.0,
            h,
        ),
        '╔' => {
            let (top, bot) = (my - gap * 0.5, my + gap * 0.5 + thin);
            let (left, right) = (mx - gap * 0.5, mx + gap * 0.5 + thin);
            let s = h_line(shape, top, thin, left, x + cw);
            let s = h_line(s, bot, thin, right, x + cw);
            v_line(v_line(s, left, thin, top, h), right, thin, bot, h)
        }
        '╗' => {
            let (top, bot) = (my - gap * 0.5, my + gap * 0.5 + thin);
            let (left, right) = (mx - gap * 0.5, mx + gap * 0.5 + thin);
            let s = h_line(shape, top, thin, x, right + thin);
            let s = h_line(s, bot, thin, x, left + thin);
            v_line(v_line(s, right, thin, top, h), left, thin, bot, h)
        }
        '╚' => {
            let (top, bot) = (my - gap * 0.5, my + gap * 0.5 + thin);
            let (left, right) = (mx - gap * 0.5, mx + gap * 0.5 + thin);
            let s = h_line(shape, top, thin, right, x + cw);
            let s = h_line(s, bot, thin, left, x + cw);
            v_line(
                v_line(s, left, thin, 0.0, bot + thin),
                right,
                thin,
                0.0,
                top + thin,
            )
        }
        '╝' => {
            let (top, bot) = (my - gap * 0.5, my + gap * 0.5 + thin);
            let (left, right) = (mx - gap * 0.5, mx + gap * 0.5 + thin);
            let s = h_line(shape, top, thin, x, left + thin);
            let s = h_line(s, bot, thin, x, right + thin);
            v_line(
                v_line(s, right, thin, 0.0, bot + thin),
                left,
                thin,
                0.0,
                top + thin,
            )
        }
        '╠' => {
            let (top, bot) = (my - gap * 0.5, my + gap * 0.5 + thin);
            let (left, right) = (mx - gap * 0.5, mx + gap * 0.5 + thin);
            let s = v_line(shape, left, thin, 0.0, h);
            let s = v_line(s, right, thin, 0.0, top + thin);
            let s = v_line(s, right, thin, bot, h);
            h_line(
                h_line(s, top, thin, right, x + cw),
                bot,
                thin,
                right,
                x + cw,
            )
        }
        '╣' => {
            let (top, bot) = (my - gap * 0.5, my + gap * 0.5 + thin);
            let (left, right) = (mx - gap * 0.5, mx + gap * 0.5 + thin);
            let s = v_line(shape, right, thin, 0.0, h);
            let s = v_line(s, left, thin, 0.0, top + thin);
            let s = v_line(s, left, thin, bot, h);
            h_line(
                h_line(s, top, thin, x, left + thin),
                bot,
                thin,
                x,
                left + thin,
            )
        }
        '╦' => {
            let (top, bot) = (my - gap * 0.5, my + gap * 0.5 + thin);
            let (left, right) = (mx - gap * 0.5, mx + gap * 0.5 + thin);
            let s = h_line(shape, top, thin, x, x + cw);
            let s = h_line(s, bot, thin, x, left + thin);
            let s = h_line(s, bot, thin, right, x + cw);
            v_line(v_line(s, left, thin, bot, h), right, thin, bot, h)
        }
        '╩' => {
            let (top, bot) = (my - gap * 0.5, my + gap * 0.5 + thin);
            let (left, right) = (mx - gap * 0.5, mx + gap * 0.5 + thin);
            let s = h_line(shape, bot, thin, x, x + cw);
            let s = h_line(s, top, thin, x, left + thin);
            let s = h_line(s, top, thin, right, x + cw);
            v_line(
                v_line(s, left, thin, 0.0, top + thin),
                right,
                thin,
                0.0,
                top + thin,
            )
        }
        '╬' => {
            let (top, bot) = (my - gap * 0.5, my + gap * 0.5 + thin);
            let (left, right) = (mx - gap * 0.5, mx + gap * 0.5 + thin);
            let s = h_line(shape, top, thin, x, left + thin);
            let s = h_line(s, top, thin, right, x + cw);
            let s = h_line(s, bot, thin, x, left + thin);
            let s = h_line(s, bot, thin, right, x + cw);
            let s = v_line(s, left, thin, 0.0, top + thin);
            let s = v_line(s, left, thin, bot, h);
            v_line(v_line(s, right, thin, 0.0, top + thin), right, thin, bot, h)
        }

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
