//! Shared Light/Dark palette tokens and reusable UI primitives for `bldesk-app`.

use bldesk_core::confirm::Severity;
use rune::tok::{self, radius, type_};
use rune::{Color, Cursor, El, col, el, row, text};
use rune_kit::{Kit, PaletteSeed};

/// Semantic color palette shared across all views.
#[derive(Clone, Copy, Debug)]
pub struct ThemePalette {
    pub dark: bool,
    pub bg: Color,
    pub surface: Color,
    pub surface_alt: Color,
    pub sidebar: Color,
    pub border: Color,
    pub border_subtle: Color,
    pub text: Color,
    pub text_muted: Color,
    pub text_dim: Color,
    pub accent: Color,
    pub accent_soft: Color,
    pub hover: Color,
    pub press: Color,
    pub success: Color,
    pub success_soft: Color,
    pub warning: Color,
    pub warning_soft: Color,
    pub danger: Color,
    pub danger_soft: Color,
    pub info: Color,
    pub info_soft: Color,
}

impl ThemePalette {
    pub fn for_mode(dark: bool) -> Self {
        if dark {
            let accent = Color::srgb_u8(0x3b, 0x82, 0xf6);
            let success = Color::srgb_u8(0x22, 0xc5, 0x5e);
            let warning = Color::srgb_u8(0xf5, 0x9e, 0x0b);
            let danger = Color::srgb_u8(0xef, 0x44, 0x44);
            let info = Color::srgb_u8(0x38, 0xbd, 0xf8);
            Self {
                dark: true,
                bg: Color::srgb_u8(0x0b, 0x10, 0x17),
                surface: Color::srgb_u8(0x13, 0x1a, 0x24),
                surface_alt: Color::srgb_u8(0x18, 0x21, 0x2e),
                sidebar: Color::srgb_u8(0x0e, 0x14, 0x1d),
                border: Color::srgb_u8(0x27, 0x33, 0x45),
                border_subtle: Color::srgb_u8(0x1d, 0x27, 0x36),
                text: Color::srgb_u8(0xec, 0xf2, 0xf9),
                text_muted: Color::srgb_u8(0x9a, 0xaa, 0xbf),
                text_dim: Color::srgb_u8(0x6b, 0x7c, 0x93),
                accent,
                accent_soft: accent.alpha(0.18),
                hover: Color::srgb_u8(0x1c, 0x26, 0x35),
                press: Color::srgb_u8(0x24, 0x30, 0x42),
                success,
                success_soft: success.alpha(0.16),
                warning,
                warning_soft: warning.alpha(0.18),
                danger,
                danger_soft: danger.alpha(0.18),
                info,
                info_soft: info.alpha(0.16),
            }
        } else {
            let accent = Color::srgb_u8(0x25, 0x63, 0xeb);
            let success = Color::srgb_u8(0x16, 0xa3, 0x4a);
            let warning = Color::srgb_u8(0xd9, 0x77, 0x06);
            let danger = Color::srgb_u8(0xdc, 0x26, 0x26);
            let info = Color::srgb_u8(0x02, 0x84, 0xc7);
            Self {
                dark: false,
                bg: Color::srgb_u8(0xf4, 0xf6, 0xfa),
                surface: Color::srgb_u8(0xff, 0xff, 0xff),
                surface_alt: Color::srgb_u8(0xf0, 0xf3, 0xf8),
                sidebar: Color::srgb_u8(0xf8, 0xfa, 0xfc),
                border: Color::srgb_u8(0xd6, 0xdd, 0xe8),
                border_subtle: Color::srgb_u8(0xe5, 0xea, 0xf2),
                text: Color::srgb_u8(0x0f, 0x17, 0x2a),
                text_muted: Color::srgb_u8(0x47, 0x55, 0x69),
                text_dim: Color::srgb_u8(0x64, 0x74, 0x8b),
                accent,
                accent_soft: accent.alpha(0.12),
                hover: Color::srgb_u8(0xea, 0xef, 0xf6),
                press: Color::srgb_u8(0xdf, 0xe6, 0xf0),
                success,
                success_soft: success.alpha(0.12),
                warning,
                warning_soft: warning.alpha(0.14),
                danger,
                danger_soft: danger.alpha(0.12),
                info,
                info_soft: info.alpha(0.12),
            }
        }
    }

    /// Builds a matching `rune_kit::Kit` for kit widgets (Table, SortableList, LineChart, Markdown, etc.).
    pub fn to_kit(&self) -> Kit {
        Kit::from_palette(PaletteSeed {
            bg: self.bg,
            fg: self.text,
            accent: self.accent,
        })
    }

    pub fn severity_colors(&self, severity: Severity) -> (Color, Color) {
        match severity {
            Severity::Normal => (self.accent, self.accent_soft),
            Severity::Destructive => (self.danger, self.danger_soft),
            Severity::Irreversible => (self.danger, self.danger_soft),
        }
    }
}

/// Standard bordered surface card.
pub fn card(p: &ThemePalette) -> El {
    col()
        .w_full()
        .gap(10.0)
        .padding(14.0)
        .radius(radius::MD)
        .fill(p.surface)
        .border(1.0, p.border)
}

/// Compact pill badge with foreground and tinted background colors.
pub fn badge(label: impl Into<String>, fg: Color, bg: Color) -> El {
    el().px(8.0)
        .py(2.0)
        .radius(999.0)
        .fill(bg)
        .child(text(label.into()).font(type_::LABEL).color(fg))
}

/// Outlined pill chip.
pub fn pill(label: impl Into<String>, p: &ThemePalette) -> El {
    el().px(8.0)
        .py(2.0)
        .radius(999.0)
        .fill(p.surface_alt)
        .border(1.0, p.border_subtle)
        .child(text(label.into()).font(type_::LABEL).color(p.text_muted))
}

/// Small circular status dot.
pub fn status_dot(color: Color, size: f32) -> El {
    el().size(size, size).radius(size * 0.5).fill(color)
}

/// Section heading row with optional trailing controls.
pub fn section_header(title: impl Into<String>, subtitle: Option<&str>, p: &ThemePalette) -> El {
    let mut c = col().gap(2.0).shrink().child(
        text(title.into())
            .role("heading")
            .level(2)
            .font(type_::TITLE)
            .color(p.text),
    );
    if let Some(sub) = subtitle {
        c = c.child(
            text(sub.to_owned())
                .font(type_::LABEL)
                .color(p.text_muted)
                .wrap(),
        );
    }
    c
}

/// Key/value metadata row for detail and account panels.
pub fn key_value_row(label: impl Into<String>, value: impl Into<String>, p: &ThemePalette) -> El {
    row()
        .w_full()
        .gap(12.0)
        .py(4.0)
        .center_y()
        .justify_between()
        .child(
            text(label.into())
                .font(type_::LABEL)
                .color(p.text_muted)
                .shrink(),
        )
        .child(
            text(value.into())
                .font(type_::BODY)
                .color(p.text)
                .shrink()
                .wrap(),
        )
}

/// Centered empty-state panel.
pub fn empty_state(title: impl Into<String>, detail: impl Into<String>, p: &ThemePalette) -> El {
    col()
        .w_full()
        .padding(28.0)
        .center()
        .gap(6.0)
        .radius(radius::MD)
        .fill(p.surface)
        .border(1.0, p.border_subtle)
        .child(text(title.into()).font(type_::TITLE).color(p.text))
        .child(
            text(detail.into())
                .font(type_::BODY)
                .color(p.text_muted)
                .wrap(),
        )
}

/// Tinted error/failure banner.
pub fn error_banner(title: impl Into<String>, detail: Option<&str>, p: &ThemePalette) -> El {
    let mut body = col()
        .grow(1.0)
        .shrink()
        .gap(2.0)
        .child(text(title.into()).font(type_::LABEL).color(p.danger).wrap());
    if let Some(d) = detail
        && !d.trim().is_empty()
    {
        body = body.child(text(d.to_owned()).font(type_::BODY).color(p.text).wrap());
    }
    row()
        .role("alert")
        .w_full()
        .padding(10.0)
        .gap(10.0)
        .radius(radius::SM)
        .fill(p.danger_soft)
        .border(1.0, p.danger.alpha(0.45))
        .child(body)
}

/// Base interactive button primitive with consistent focus/hover/press styling.
pub fn action_btn(
    key: impl Into<String>,
    label: impl Into<String>,
    fg: Color,
    bg: Color,
    border: Color,
    enabled: bool,
) -> El {
    let label_str = label.into();
    let base = el()
        .key(key.into())
        .role("button")
        .label(label_str.clone())
        .px(10.0)
        .py(6.0)
        .radius(radius::SM)
        .fill(bg)
        .border(1.0, border)
        .center()
        .child(text(label_str).font(type_::LABEL).color(fg));
    if enabled {
        base.focusable(true)
            .press_on_return()
            .cursor(Cursor::Pointer)
            .hover_fill(bg.brightness(1.08))
            .press_fill(bg.brightness(0.92))
    } else {
        base.opacity(0.5)
    }
}

pub fn primary_btn(key: impl Into<String>, label: impl Into<String>, p: &ThemePalette) -> El {
    action_btn(key, label, Color::WHITE, p.accent, p.accent, true)
}

pub fn secondary_btn(key: impl Into<String>, label: impl Into<String>, p: &ThemePalette) -> El {
    action_btn(key, label, p.text, p.surface_alt, p.border, true)
}

pub fn danger_btn(key: impl Into<String>, label: impl Into<String>, p: &ThemePalette) -> El {
    action_btn(key, label, Color::WHITE, p.danger, p.danger, true)
}

/// Small `?` contextual help trigger button (caller attaches `.on_press`).
pub fn help_link_btn(key: impl Into<String>, slug: &str, p: &ThemePalette) -> El {
    el().key(key.into())
        .role("button")
        .label(format!("Help: {slug}"))
        .help(format!("Open help page: {slug}"))
        .focusable(true)
        .press_on_return()
        .cursor(Cursor::Pointer)
        .size(22.0, 22.0)
        .radius(11.0)
        .fill(p.surface_alt)
        .border(1.0, p.border)
        .hover_fill(p.hover)
        .center()
        .child(text("?").font(type_::LABEL).color(p.text_muted))
}

/// Fallback accent helper matching Rune's token palette.
pub fn system_accent(dark: bool) -> Color {
    tok::accent(0, dark)
}
