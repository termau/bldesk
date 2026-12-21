//! Shared Light/Dark BinaryLane palette tokens and reusable UI primitives for `bldesk-app`.

use bldesk_core::confirm::Severity;
use rune::tok::{self, radius, type_};
use rune::{Color, Cursor, El, TextStyle, col, el, row, spacer, text};
use rune_kit::{Kit, PaletteSeed};

use crate::icons::{UiIcon, ui_icon};

/// Shared typography scale tuned to match BinaryLane BLDesk.
pub mod font {
    use rune::TextStyle;

    pub const PAGE_TITLE: TextStyle = TextStyle::new(20.0, 700.0);
    pub const CARD_TITLE: TextStyle = TextStyle::new(14.0, 600.0);
    pub const BRAND: TextStyle = TextStyle::new(14.0, 700.0);
    pub const NAV: TextStyle = TextStyle::new(13.0, 400.0);
    pub const NAV_ACTIVE: TextStyle = TextStyle::new(13.0, 500.0);
    pub const SUBNAV: TextStyle = TextStyle::new(12.0, 400.0);
    pub const SUBNAV_ACTIVE: TextStyle = TextStyle::new(12.0, 600.0);
    pub const BODY: TextStyle = TextStyle::new(13.0, 400.0);
    pub const LABEL: TextStyle = TextStyle::new(12.0, 500.0);
    pub const SMALL: TextStyle = TextStyle::new(11.5, 400.0);
    pub const BADGE: TextStyle = TextStyle::new(11.0, 600.0);
    pub const TINY: TextStyle = TextStyle::new(10.0, 500.0);
}

/// Semantic color palette shared across all views.
#[derive(Clone, Copy, Debug)]
pub struct ThemePalette {
    pub dark: bool,
    // Page & surface tokens (mode-aware)
    pub bg: Color,
    pub surface: Color,
    pub surface_alt: Color,
    pub sidebar: Color,
    pub subnav: Color,
    pub border: Color,
    pub border_subtle: Color,
    pub text: Color,
    pub text_muted: Color,
    pub text_dim: Color,
    pub accent: Color,
    pub accent_hover: Color,
    pub link: Color,
    pub accent_soft: Color,
    pub hover: Color,
    pub press: Color,
    pub success: Color,
    pub success_soft: Color,
    pub success_border: Color,
    pub warning: Color,
    pub warning_soft: Color,
    pub warning_border: Color,
    pub danger: Color,
    pub danger_soft: Color,
    pub danger_border: Color,
    pub info: Color,
    pub info_soft: Color,
    pub info_border: Color,
    // Shared dark chrome tokens (used in BOTH Dark and Light modes for TitleBar & Sidebar)
    pub chrome_bg: Color,
    pub chrome_text: Color,
    pub chrome_muted: Color,
    pub chrome_hover: Color,
    pub chrome_active_bg: Color,
    pub chrome_border: Color,
    pub chrome_divider: Color,
    // BinaryLane brand constants
    pub brand_blue: Color,
    pub brand_blue_hover: Color,
    pub brand_gold: Color,
    pub brand_gold_dark: Color,
}

impl ThemePalette {
    pub fn for_mode(dark: bool) -> Self {
        let chrome_bg = Color::srgb_u8(52, 58, 64); // #343a40
        let chrome_text = Color::srgb_u8(248, 249, 250); // #f8f9fa
        let chrome_muted = Color::srgb_u8(173, 181, 189); // #adb5bd
        let chrome_hover = Color::WHITE.alpha(0.07);
        let chrome_active_bg = Color::WHITE.alpha(0.10);
        let chrome_border = Color::BLACK.alpha(0.25);
        let chrome_divider = Color::WHITE.alpha(0.10);

        let brand_blue = Color::srgb_u8(1, 124, 182); // #017cb6
        let brand_blue_hover = Color::srgb_u8(1, 101, 148); // #016594
        let brand_gold = Color::srgb_u8(241, 202, 0); // #f1ca00
        let brand_gold_dark = Color::srgb_u8(216, 170, 0); // #d8aa00

        if dark {
            let success = Color::srgb_u8(0x34, 0xd3, 0x99); // emerald-400
            let warning = Color::srgb_u8(0xfb, 0xbf, 0x24); // amber-400
            let danger = Color::srgb_u8(0xfb, 0x71, 0x85); // rose-400
            let info = Color::srgb_u8(79, 179, 232); // #4fb3e8
            Self {
                dark: true,
                bg: Color::srgb_u8(33, 37, 41),            // #212529
                surface: Color::srgb_u8(43, 48, 53),       // #2b3035
                surface_alt: Color::srgb_u8(35, 39, 43),   // #23272b
                sidebar: chrome_bg,                        // #343a40
                subnav: Color::srgb_u8(43, 48, 53),        // #2b3035
                border: Color::srgb_u8(55, 59, 62),        // #373b3e
                border_subtle: Color::srgb_u8(49, 54, 58), // #31363a
                text: Color::srgb_u8(248, 249, 250),       // #f8f9fa
                text_muted: Color::srgb_u8(173, 181, 189), // #adb5bd
                text_dim: Color::srgb_u8(134, 142, 150),   // #868e96
                accent: brand_blue,
                accent_hover: brand_blue_hover,
                link: info, // 4.5:1+ contrast on #2b3035
                accent_soft: brand_blue.alpha(0.20),
                hover: Color::WHITE.alpha(0.06),
                press: Color::WHITE.alpha(0.10),
                success,
                success_soft: Color::srgb_u8(16, 185, 129).alpha(0.16),
                success_border: success.alpha(0.32),
                warning,
                warning_soft: Color::srgb_u8(245, 158, 11).alpha(0.16),
                warning_border: warning.alpha(0.32),
                danger,
                danger_soft: Color::srgb_u8(244, 63, 94).alpha(0.16),
                danger_border: danger.alpha(0.32),
                info,
                info_soft: info.alpha(0.16),
                info_border: info.alpha(0.32),
                chrome_bg,
                chrome_text,
                chrome_muted,
                chrome_hover,
                chrome_active_bg,
                chrome_border,
                chrome_divider,
                brand_blue,
                brand_blue_hover,
                brand_gold,
                brand_gold_dark,
            }
        } else {
            let success = Color::srgb_u8(0x04, 0x78, 0x57); // emerald-700
            let warning = Color::srgb_u8(0xb4, 0x53, 0x09); // amber-700
            let danger = Color::srgb_u8(0xbe, 0x12, 0x3c); // rose-700
            let info = brand_blue;
            Self {
                dark: false,
                bg: Color::srgb_u8(248, 249, 250), // #f8f9fa
                surface: Color::WHITE,             // #ffffff
                surface_alt: Color::srgb_u8(241, 243, 245), // #f1f3f5
                sidebar: chrome_bg,                // STILL DARK #343a40 in light mode!
                subnav: Color::srgb_u8(241, 241, 241), // #f1f1f1
                border: Color::srgb_u8(206, 212, 218), // #ced4da
                border_subtle: Color::srgb_u8(222, 226, 230), // #dee2e6
                text: Color::srgb_u8(33, 37, 41),  // #212529
                text_muted: Color::srgb_u8(108, 117, 125), // #6c757d
                text_dim: Color::srgb_u8(134, 142, 150), // #868e96
                accent: brand_blue,
                accent_hover: brand_blue_hover,
                link: brand_blue,
                accent_soft: brand_blue.alpha(0.12),
                hover: Color::BLACK.alpha(0.045),
                press: Color::BLACK.alpha(0.08),
                success,
                success_soft: Color::srgb_u8(0xec, 0xfd, 0xf5), // #ecfdf5
                success_border: Color::srgb_u8(0xa7, 0xf3, 0xd0), // emerald-200
                warning,
                warning_soft: Color::srgb_u8(0xff, 0xfb, 0xeb), // #fffbeb
                warning_border: Color::srgb_u8(0xfd, 0xe6, 0x8a), // amber-200
                danger,
                danger_soft: Color::srgb_u8(0xff, 0xf1, 0xf2), // #fff1f2
                danger_border: Color::srgb_u8(0xfe, 0xcd, 0xd3), // rose-200
                info,
                info_soft: brand_blue.alpha(0.10),
                info_border: brand_blue.alpha(0.28),
                chrome_bg,
                chrome_text,
                chrome_muted,
                chrome_hover,
                chrome_active_bg,
                chrome_border,
                chrome_divider,
                brand_blue,
                brand_blue_hover,
                brand_gold,
                brand_gold_dark,
            }
        }
    }

    /// Builds a matching `rune_kit::Kit` for kit widgets (TextInput, Table, SortableList, LineChart, Markdown, etc.).
    pub fn to_kit(&self) -> Kit {
        let mut kit = Kit::from_palette(PaletteSeed {
            bg: self.bg,
            fg: self.text,
            accent: self.accent,
        });
        kit.c.page = self.bg;
        kit.c.bg_base = self.surface;
        kit.c.bg_deep = self.surface_alt;
        kit.c.layer_01 = self.surface;
        kit.c.layer_02 = self.surface_alt;
        kit.c.surface_base = self.surface_alt;
        kit.c.surface_weak = self.surface;
        kit.c.surface_raised = self.surface;
        kit.c.surface_raised_base = self.surface;
        kit.c.text_base = self.text;
        kit.c.text_strong = self.text;
        kit.c.std_text = self.text;
        kit.c.text_muted = self.text_muted;
        kit.c.text_weak = self.text_muted;
        kit.c.text_faint = self.text_dim;
        kit.c.text_accent = self.link;
        kit.c.icon_accent = self.link;
        kit.c.bg_accent = self.accent;
        kit.c.submit_fg = Color::WHITE;
        kit.c.submit_icon = Color::WHITE;
        kit.c.border_base = self.border;
        kit.c.border_muted = self.border_subtle;
        kit.c.std_border = self.border;
        kit.c.border_focus = self.link;
        kit.c.hover = self.hover;
        kit.c.pressed = self.press;
        kit.c.success.fg = self.success;
        kit.c.success.bg = self.success_soft;
        kit.c.success.border = self.success_border;
        kit.c.warning.fg = self.warning;
        kit.c.warning.bg = self.warning_soft;
        kit.c.warning.border = self.warning_border;
        kit.c.danger.fg = self.danger;
        kit.c.danger.bg = self.danger_soft;
        kit.c.danger.border = self.danger_border;
        kit.c.info.fg = self.info;
        kit.c.info.bg = self.info_soft;
        kit.c.info.border = self.info_border;
        kit
    }

    pub fn severity_colors(&self, severity: Severity) -> (Color, Color) {
        match severity {
            Severity::Normal => (self.link, self.accent_soft),
            Severity::Destructive => (self.danger, self.danger_soft),
            Severity::Irreversible => (self.danger, self.danger_soft),
        }
    }
}

/// Returns a themed `rune_kit::Kit` matching BLDesk's exact BinaryLane palette.
pub fn kit_for_mode(dark: bool) -> Kit {
    ThemePalette::for_mode(dark).to_kit()
}

/// Standard bordered surface card (`#2b3035` dark / `#ffffff` light, 1px `#373b3e`/`#ced4da`, 8px radius).
pub fn card(p: &ThemePalette) -> El {
    col()
        .w_full()
        .gap(10.0)
        .padding(16.0)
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
        .child(text(label.into()).font(font::BADGE).color(fg))
}

/// Bordered translucent status pill matching Electron BLDesk's `Running` / `Verified` / `Active` chips.
pub fn status_pill(label: impl Into<String>, fg: Color, bg: Color, border: Color) -> El {
    el().px(8.0)
        .py(2.0)
        .radius(999.0)
        .fill(bg)
        .border(1.0, border)
        .shrink()
        .child(text(label.into()).font(font::BADGE).color(fg))
}

/// Outlined pill chip.
pub fn pill(label: impl Into<String>, p: &ThemePalette) -> El {
    el().px(8.0)
        .py(2.0)
        .radius(999.0)
        .fill(p.surface_alt)
        .border(1.0, p.border_subtle)
        .shrink()
        .child(text(label.into()).font(font::BADGE).color(p.text_muted))
}

/// Small circular status dot.
pub fn status_dot(color: Color, size: f32) -> El {
    el().size(size, size)
        .radius(size * 0.5)
        .fill(color)
        .shrink()
}

/// BinaryLane page header bar with leading tinted icon, bold title, optional count pill, subtitle, and right controls.
pub fn page_header(
    icon: UiIcon,
    title: impl Into<String>,
    count_badge: Option<String>,
    subtitle: Option<&str>,
    right_controls: Option<El>,
    p: &ThemePalette,
) -> El {
    let mut left_title = row()
        .gap(8.0)
        .center_y()
        .shrink()
        .child(ui_icon(icon, 20.0, p.link))
        .child(
            text(title.into())
                .role("heading")
                .level(1)
                .font(font::PAGE_TITLE)
                .color(p.text),
        );
    if let Some(cnt) = count_badge {
        left_title = left_title.child(
            el().px(8.0)
                .py(2.0)
                .radius(999.0)
                .fill(p.surface_alt)
                .border(1.0, p.border)
                .shrink()
                .child(text(cnt).font(font::BADGE).color(p.text_muted)),
        );
    }

    let mut left = col().gap(3.0).shrink().child(left_title);
    if let Some(sub) = subtitle {
        left = left.child(
            text(sub.to_owned())
                .font(font::SMALL)
                .color(p.text_muted)
                .wrap(),
        );
    }

    let mut header = row()
        .w_full()
        .gap(12.0)
        .center_y()
        .child(left)
        .child(spacer());
    if let Some(rc) = right_controls {
        header = header.child(rc);
    }
    header
}

/// Section heading row with optional subtitle.
pub fn section_header(title: impl Into<String>, subtitle: Option<&str>, p: &ThemePalette) -> El {
    let mut c = col().gap(2.0).shrink().child(
        text(title.into())
            .role("heading")
            .level(2)
            .font(font::CARD_TITLE)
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
        .child(text(title.into()).font(font::CARD_TITLE).color(p.text))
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
        .border(1.0, p.danger_border)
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
        .px(12.0)
        .py(6.0)
        .radius(6.0)
        .fill(bg)
        .border(1.0, border)
        .center()
        .shrink()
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
    let label_str = label.into();
    el().key(key.into())
        .role("button")
        .label(label_str.clone())
        .px(12.0)
        .py(6.0)
        .radius(6.0)
        .fill(p.brand_blue)
        .border(1.0, p.brand_blue)
        .hover_fill(p.brand_blue_hover)
        .press_fill(p.brand_blue_hover.brightness(0.92))
        .focusable(true)
        .press_on_return()
        .cursor(Cursor::Pointer)
        .center()
        .shrink()
        .child(
            text(label_str)
                .font(TextStyle::new(12.0, 500.0))
                .color(Color::WHITE),
        )
}

pub fn secondary_btn(key: impl Into<String>, label: impl Into<String>, p: &ThemePalette) -> El {
    let label_str = label.into();
    el().key(key.into())
        .role("button")
        .label(label_str.clone())
        .px(10.0)
        .py(6.0)
        .radius(6.0)
        .fill(p.surface)
        .border(1.0, p.border)
        .hover_fill(if p.dark {
            Color::srgb_u8(53, 59, 65)
        } else {
            p.surface_alt
        })
        .press_fill(p.press)
        .focusable(true)
        .press_on_return()
        .cursor(Cursor::Pointer)
        .center()
        .shrink()
        .child(text(label_str).font(type_::LABEL).color(p.text))
}

pub fn danger_btn(key: impl Into<String>, label: impl Into<String>, p: &ThemePalette) -> El {
    action_btn(key, label, Color::WHITE, p.danger, p.danger, true)
}

/// Primary `#017cb6` action button with leading Lucide icon.
pub fn primary_icon_btn(
    key: impl Into<String>,
    icon: UiIcon,
    label: impl Into<String>,
    p: &ThemePalette,
) -> El {
    let label_str = label.into();
    el().key(key.into())
        .role("button")
        .label(label_str.clone())
        .px(12.0)
        .py(6.0)
        .radius(6.0)
        .fill(p.brand_blue)
        .border(1.0, p.brand_blue)
        .hover_fill(p.brand_blue_hover)
        .press_fill(p.brand_blue_hover.brightness(0.92))
        .focusable(true)
        .press_on_return()
        .cursor(Cursor::Pointer)
        .center()
        .shrink()
        .child(
            row()
                .gap(6.0)
                .center_y()
                .child(ui_icon(icon, 14.0, Color::WHITE))
                .child(
                    text(label_str)
                        .font(TextStyle::new(12.0, 500.0))
                        .color(Color::WHITE),
                ),
        )
}

/// Bordered surface button with leading Lucide icon.
pub fn secondary_icon_btn(
    key: impl Into<String>,
    icon: UiIcon,
    label: impl Into<String>,
    p: &ThemePalette,
) -> El {
    let label_str = label.into();
    el().key(key.into())
        .role("button")
        .label(label_str.clone())
        .px(10.0)
        .py(6.0)
        .radius(6.0)
        .fill(p.surface)
        .border(1.0, p.border)
        .hover_fill(if p.dark {
            Color::srgb_u8(53, 59, 65)
        } else {
            p.surface_alt
        })
        .press_fill(p.press)
        .focusable(true)
        .press_on_return()
        .cursor(Cursor::Pointer)
        .center()
        .shrink()
        .child(
            row()
                .gap(6.0)
                .center_y()
                .child(ui_icon(icon, 14.0, p.text_muted))
                .child(text(label_str).font(type_::LABEL).color(p.text)),
        )
}

/// Subtle dark-chrome button styled for the shared `#343a40` TitleBar and Sidebar.
pub fn chrome_btn(
    key: impl Into<String>,
    label: impl Into<String>,
    active: bool,
    p: &ThemePalette,
) -> El {
    let label_str = label.into();
    el().key(key.into())
        .role("button")
        .label(label_str.clone())
        .px(8.0)
        .py(4.0)
        .radius(6.0)
        .fill(if active {
            p.chrome_active_bg
        } else {
            Color::BLACK.alpha(0.25)
        })
        .border(1.0, p.chrome_divider)
        .hover_fill(Color::WHITE.alpha(0.10))
        .press_fill(Color::WHITE.alpha(0.14))
        .focusable(true)
        .press_on_return()
        .cursor(Cursor::Pointer)
        .center()
        .shrink()
        .child(text(label_str).font(type_::LABEL).color(if active {
            p.brand_gold
        } else {
            p.chrome_text
        }))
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
        .size(26.0, 26.0)
        .radius(13.0)
        .hover_fill(p.hover)
        .center()
        .shrink()
        .child(ui_icon(UiIcon::HelpCircle, 16.0, p.text_muted))
}

/// Fallback accent helper matching Rune's token palette.
pub fn system_accent(dark: bool) -> Color {
    tok::accent(0, dark)
}
