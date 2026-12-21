//! Bundled Help Pages & Ask BinaryLane view (port of BLDesk's `HelpView.tsx`).
//!
//! Renders all 34 compiled `docs/help/*.md` pages from `bldesk_core::help` via
//! `rune_kit::Markdown` (front matter stripped), local stop-word-weighted search capped at
//! 5 initial hits, `help:slug#heading` cross-links with anchor jump, and Ask BinaryLane
//! talking to `https://uai.adamhomenet.com` with visible query text ONLY.

use bldesk_core::help::{
    HELP_API_ORIGIN, HelpAnswer, INITIAL_HELP_LIMIT, SECRET_NOT_SENT, find_help_page, help_pages,
    looks_like_secret, search_help,
};
use rune::tok::{radius, type_};
use rune::{Cursor, El, ScrollSpec, TextEdit, col, el, row, spacer, text};
use rune_kit::{Case, Kit, Markdown, SegmentedControl, TextInput, markdown};

use crate::icons::{UiIcon, ui_icon};
use crate::state::{AppIntent, AppState};
use crate::theme::{
    ThemePalette, badge, card, error_banner, help_link_btn, page_header, secondary_btn,
};

const ASK_ERROR: &str = "Couldn't reach BinaryLane help. Your local help results are below.";

const GROUPS: &[(&str, &[&str])] = &[
    ("Getting started", &["getting-started", "help"]),
    (
        "Servers",
        &[
            "servers",
            "server-overview",
            "server-remote-access",
            "server-usage",
            "server-cloud-init",
            "server-network",
            "server-backups",
            "server-firewall",
            "server-settings",
            "server-recovery",
            "server-change-plan",
            "server-cancel",
        ],
    ),
    (
        "Fleet",
        &[
            "templates",
            "vpcs",
            "firewall",
            "loadbalancers",
            "dns",
            "backups",
            "keys",
            "map",
            "heatmap",
            "terminal",
        ],
    ),
    ("Account", &["billing", "account", "history"]),
    (
        "Reference",
        &[
            "settings",
            "palette",
            "shortcuts",
            "confirm-and-history",
            "tray",
            "deep-links",
            "troubleshooting",
        ],
    ),
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HelpTab {
    #[default]
    Docs,
    Ask,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum AskStatus {
    #[default]
    Idle,
    Loading,
    Done,
    Error(String),
    SecretBlocked,
}

/// UI state owned by the Help view.
#[derive(Default)]
pub struct HelpUiState {
    pub query: TextEdit,
    pub tab: HelpTab,
    pub show_all_hits: bool,
    pub ask_status: AskStatus,
    pub ask_answer: Option<HelpAnswer>,
    pub suggestions: Vec<String>,
    pub recent: Vec<String>,
    pub last_link_note: Option<String>,
}

impl HelpUiState {
    pub fn record_recent(&mut self, q: &str) {
        let trimmed = q.trim();
        if trimmed.is_empty() || looks_like_secret(trimmed) {
            return;
        }
        self.recent.retain(|r| r != trimmed);
        self.recent.insert(0, trimmed.to_owned());
        self.recent.truncate(5);
    }
}

/// Resolves a `help:slug#heading` cross-link or opens an external URL via `AppIntent`.
pub fn open_href(s: &mut AppState, href: &str, on_intent: fn(&mut AppState, AppIntent)) {
    if let Some(target) = bldesk_core::help::parse_help_link(href) {
        if find_help_page(&target.slug).is_some() {
            s.nav.active_help_slug = target.slug.clone();
            s.nav.active_help_anchor = target.heading.clone();
            s.shell.help.tab = HelpTab::Docs;
            s.shell.help.query = TextEdit::new("");
            s.shell.help.last_link_note =
                target.heading.map(|h| format!("Jumped to section: #{h}"));
        } else {
            s.shell.help.last_link_note = Some(format!("Unknown help link: {href}"));
        }
    } else if href.starts_with("https://") || href.starts_with("http://") {
        on_intent(s, AppIntent::OpenExternalUrl(href.to_owned()));
    }
}

pub fn view(
    s: &AppState,
    p: &ThemePalette,
    k: &Kit,
    on_intent: fn(&mut AppState, AppIntent),
) -> El {
    let h = &s.shell.help;
    let query_str = h.query.text.trim().to_owned();
    let active_slug = if s.nav.active_help_slug.is_empty() {
        "getting-started"
    } else {
        s.nav.active_help_slug.as_str()
    };
    let active_page = find_help_page(active_slug).or_else(|| find_help_page("getting-started"));
    let all_pages = help_pages();
    let hits = if query_str.is_empty() {
        Vec::new()
    } else {
        search_help(&query_str)
    };

    // Header
    let tab_idx = match h.tab {
        HelpTab::Docs => 0,
        HelpTab::Ask => 1,
    };
    let right_controls = row()
        .gap(8.0)
        .center_y()
        .shrink()
        .child(
            SegmentedControl::new(&["Local Docs (34)", "Ask BinaryLane"], Some(tab_idx))
                .fit()
                .on_pick(|st: &mut AppState, idx: usize, _| {
                    st.shell.help.tab = if idx == 1 {
                        HelpTab::Ask
                    } else {
                        HelpTab::Docs
                    };
                })
                .build(k)
                .key("help-mode-tabs"),
        )
        .child(
            help_link_btn("help-self-btn", "help", p).on_press(move |st: &mut AppState| {
                st.nav.active_help_slug = "help".to_owned();
                st.shell.help.tab = HelpTab::Docs;
                st.shell.help.query = TextEdit::new("");
            }),
        );

    let header = page_header(
        UiIcon::HelpCircle,
        "Help & Ask BinaryLane",
        None,
        Some("Your guide to BLDesk, with answers from BinaryLane’s published articles."),
        Some(right_controls),
        p,
    );

    // Search + topic index sidebar
    let mut topic_scroll = col()
        .key("help-index-scroll")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec::default())
        .gap(4.0);

    for (group_name, slugs) in GROUPS {
        topic_scroll = topic_scroll.child(
            text(group_name.to_ascii_uppercase())
                .font(type_::SECTION)
                .color(p.text_dim)
                .pt(8.0)
                .px(6.0),
        );
        for &slug in *slugs {
            if let Some(page) = all_pages.iter().find(|pg| pg.slug == slug) {
                let is_cur =
                    h.tab == HelpTab::Docs && query_str.is_empty() && page.slug == active_slug;
                let target_slug = page.slug.clone();
                topic_scroll = topic_scroll.child(
                    el().key(format!("help-topic-{}", page.slug))
                        .role("button")
                        .label(page.title.clone())
                        .focusable(true)
                        .press_on_return()
                        .cursor(Cursor::Pointer)
                        .w_full()
                        .px(8.0)
                        .py(6.0)
                        .radius(radius::SM)
                        .fill(if is_cur {
                            p.accent
                        } else {
                            rune::Color::TRANSPARENT
                        })
                        .hover_fill(if is_cur { p.accent } else { p.hover })
                        .on_press(move |st: &mut AppState| {
                            st.nav.active_help_slug = target_slug.clone();
                            st.nav.active_help_anchor = None;
                            st.shell.help.tab = HelpTab::Docs;
                            st.shell.help.query = TextEdit::new("");
                            st.shell.help.last_link_note = None;
                        })
                        .child(
                            text(page.title.clone())
                                .font(type_::LABEL)
                                .color(if is_cur { rune::Color::WHITE } else { p.text }),
                        ),
                );
            }
        }
    }

    let aside = col()
        .key("help-aside")
        .w(230.0)
        .h_full()
        .min_h(0.0)
        .padding(10.0)
        .gap(8.0)
        .radius(radius::MD)
        .fill(p.surface)
        .border(1.0, p.border)
        .child(
            text("Search help")
                .font(crate::theme::font::LABEL)
                .color(p.text),
        )
        .child(
            row()
                .w_full()
                .gap(6.0)
                .center_y()
                .child(
                    TextInput::new(&h.query)
                        .placeholder("e.g. port 22 unreachable")
                        .width(None)
                        .on_edit(|st: &mut AppState| {
                            st.shell.help.show_all_hits = false;
                            &mut st.shell.help.query
                        })
                        .build(k)
                        .key("help-search-input")
                        .grow(1.0),
                )
                .child(
                    el().key("help-ask-submit")
                        .role("button")
                        .label("Search / Ask")
                        .focusable(true)
                        .press_on_return()
                        .cursor(Cursor::Pointer)
                        .size(30.0, 30.0)
                        .radius(6.0)
                        .fill(p.brand_blue)
                        .hover_fill(p.brand_blue_hover)
                        .center()
                        .shrink()
                        .on_press(move |st: &mut AppState| {
                            let q = st.shell.help.query.text.trim().to_owned();
                            if q.is_empty() {
                                return;
                            }
                            if looks_like_secret(&q) {
                                st.shell.help.ask_status = AskStatus::SecretBlocked;
                                st.shell.help.tab = HelpTab::Ask;
                                return;
                            }
                            st.shell.help.record_recent(&q);
                            st.shell.help.tab = HelpTab::Ask;
                            st.shell.help.ask_status = AskStatus::Loading;
                            on_intent(st, AppIntent::AskHelp(q));
                        })
                        .child(ui_icon(UiIcon::Search, 14.0, rune::Color::WHITE)),
                ),
        )
        .child(
            text("Search text goes to BinaryLane help. Leave out names, addresses, IDs, tokens and ticket text.")
                .font(crate::theme::font::TINY)
                .color(p.text_dim)
                .wrap(),
        )
        .child(el().w_full().h(1.0).fill(p.border_subtle))
        .child(topic_scroll);

    // Main content pane
    let mut reader = col()
        .key("help-reader-scroll")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .min_h(0.0)
        .scroll(ScrollSpec::default())
        .gap(12.0);

    if h.tab == HelpTab::Ask || !query_str.is_empty() {
        // Ask BinaryLane panel (visible search text only)
        let mut ask_card = card(p)
            .key("help-ask-card")
            .child(
                row()
                    .gap(8.0)
                    .center_y()
                    .child(text("Ask BinaryLane").font(type_::TITLE).color(p.text))
                    .child(badge("beta", p.accent, p.accent_soft))
                    .child(spacer())
                    .child(badge(HELP_API_ORIGIN, p.text_dim, p.surface_alt)),
            )
            .child(
                text("Answers are generated from published articles and may be incomplete or out of date; check the linked article.")
                    .font(type_::LABEL)
                    .color(p.text_muted)
                    .wrap(),
            );

        match &h.ask_status {
            AskStatus::Idle => {
                ask_card = ask_card.child(
                    text("Enter a question and click Search / Ask to query published BinaryLane articles. Only visible query text is sent.")
                        .font(type_::BODY)
                        .color(p.text_muted)
                        .wrap(),
                );
            }
            AskStatus::Loading => {
                ask_card = ask_card.child(
                    text("Searching BinaryLane articles…")
                        .role("status")
                        .font(type_::BODY)
                        .color(p.accent),
                );
            }
            AskStatus::SecretBlocked => {
                ask_card =
                    ask_card.child(error_banner("Question not sent", Some(SECRET_NOT_SENT), p));
            }
            AskStatus::Error(err) => {
                ask_card = ask_card.child(error_banner(ASK_ERROR, Some(err.as_str()), p));
            }
            AskStatus::Done => {
                if let Some(ans) = &h.ask_answer {
                    ask_card = ask_card.child(
                        Markdown::new(ans.answer.clone())
                            .on_link(move |st: &mut AppState, href: &str| {
                                open_href(st, href, on_intent);
                            })
                            .build(k)
                            .key("help-ask-markdown"),
                    );
                    if !ans.results.is_empty() {
                        let mut links = col()
                            .w_full()
                            .gap(4.0)
                            .pt(8.0)
                            .child(el().w_full().h(1.0).fill(p.border_subtle))
                            .child(
                                text("Source articles")
                                    .font(type_::LABEL)
                                    .color(p.text_muted),
                            );
                        for (idx, link) in ans.results.iter().enumerate() {
                            let url = link.url.clone();
                            links = links.child(
                                el().key(format!("help-ask-src-{idx}"))
                                    .role("link")
                                    .label(link.title.clone())
                                    .focusable(true)
                                    .press_on_return()
                                    .cursor(Cursor::Pointer)
                                    .on_press(move |st: &mut AppState| {
                                        on_intent(st, AppIntent::OpenExternalUrl(url.clone()));
                                    })
                                    .child(
                                        text(format!("↗ {}", link.title))
                                            .font(type_::LABEL)
                                            .color(p.accent),
                                    ),
                            );
                        }
                        ask_card = ask_card.child(links);
                    }
                }
            }
        }
        reader = reader.child(ask_card);

        // Local search hits capped at INITIAL_HELP_LIMIT (5)
        let mut hits_card = card(p)
            .key("help-local-hits")
            .child(text("Help for BLDesk").font(type_::TITLE).color(p.text));
        if hits.is_empty() {
            hits_card = hits_card.child(
                text("No local help matched. Try “firewall”, “backup” or “Change Plan”.")
                    .font(type_::BODY)
                    .color(p.text_muted),
            );
        } else {
            let cap = if h.show_all_hits {
                hits.len()
            } else {
                INITIAL_HELP_LIMIT.min(hits.len())
            };
            for hit in hits.iter().take(cap) {
                let slug = hit.page.slug.clone();
                let heading = hit.heading.clone();
                hits_card = hits_card.child(
                    el().key(format!("help-hit-{}", hit.page.slug))
                        .role("button")
                        .label(hit.page.title.clone())
                        .focusable(true)
                        .press_on_return()
                        .cursor(Cursor::Pointer)
                        .w_full()
                        .padding(10.0)
                        .radius(radius::SM)
                        .fill(p.surface_alt)
                        .border(1.0, p.border_subtle)
                        .hover_fill(p.hover)
                        .on_press(move |st: &mut AppState| {
                            st.nav.active_help_slug = slug.clone();
                            st.nav.active_help_anchor = heading.clone();
                            st.shell.help.tab = HelpTab::Docs;
                            st.shell.help.query = TextEdit::new("");
                        })
                        .child(
                            col()
                                .gap(2.0)
                                .child(
                                    text(hit.page.title.clone())
                                        .font(type_::LABEL)
                                        .color(p.accent),
                                )
                                .child(
                                    text(hit.page.summary.clone())
                                        .font(type_::LABEL)
                                        .color(p.text_muted)
                                        .wrap(),
                                ),
                        ),
                );
            }
            if hits.len() > INITIAL_HELP_LIMIT {
                let label = if h.show_all_hits {
                    "Show fewer".to_owned()
                } else {
                    format!("Show all {} topics", hits.len())
                };
                hits_card =
                    hits_card.child(secondary_btn("help-toggle-all-hits", label, p).on_press(
                        |st: &mut AppState| {
                            st.shell.help.show_all_hits = !st.shell.help.show_all_hits;
                        },
                    ));
            }
        }
        reader = reader.child(hits_card);
    } else if let Some(page) = active_page {
        if let Some(note) = &h.last_link_note {
            reader = reader.child(
                el().key("help-anchor-banner")
                    .w_full()
                    .px(10.0)
                    .py(6.0)
                    .radius(radius::SM)
                    .fill(p.accent_soft)
                    .border(1.0, p.accent.alpha(0.4))
                    .child(text(note.clone()).font(type_::LABEL).color(p.accent)),
            );
        }

        // Slice to anchor heading if requested (so jumping to #heading puts it immediately in view!)
        let display_body = if let Some(anchor) = s.nav.active_help_anchor.as_deref() {
            if let Some(hd) = page.headings.iter().find(|hd| hd.id == anchor) {
                let needle = format!("{} {}", "#".repeat(hd.level as usize), hd.text);
                if let Some(pos) = page.body.find(&needle) {
                    &page.body[pos..]
                } else {
                    page.body.as_str()
                }
            } else {
                page.body.as_str()
            }
        } else {
            page.body.as_str()
        };

        let highlights = if query_str.len() >= 2 {
            markdown::find(display_body, &query_str, Case::Insensitive)
        } else {
            Vec::new()
        };

        let mut meta = row()
            .w_full()
            .gap(8.0)
            .center_y()
            .flex_wrap()
            .child(badge(page.title.clone(), p.accent, p.accent_soft))
            .child(badge(
                format!("{} headings", page.headings.len()),
                p.text_muted,
                p.surface_alt,
            ));
        if !highlights.is_empty() {
            meta = meta.child(badge(
                format!("{} matches", highlights.len()),
                p.warning,
                p.warning_soft,
            ));
        }
        if s.nav.active_help_anchor.is_some() {
            meta = meta.child(
                secondary_btn("help-show-full-page", "Show full page", p).on_press(
                    |st: &mut AppState| {
                        st.nav.active_help_anchor = None;
                        st.shell.help.last_link_note = None;
                    },
                ),
            );
        }

        let article = card(p)
            .key(format!("help-article-{}", page.slug))
            .padding(24.0)
            .gap(12.0)
            .child(meta)
            .child(
                Markdown::new(display_body.to_owned())
                    .highlights(highlights)
                    .on_link(move |st: &mut AppState, href: &str| {
                        open_href(st, href, on_intent);
                    })
                    .build(k)
                    .key(format!("help-md-{}", page.slug)),
            );

        reader = reader.child(article);
    }

    let mut body_row = row()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(14.0)
        .child(aside)
        .child(reader);

    // Right-hand "On this page" TOC column matching help-light.png / help-dark.png
    if h.tab == HelpTab::Docs
        && query_str.is_empty()
        && let Some(page) = active_page
    {
        let mut toc = col()
            .key("help-toc-col")
            .w(176.0)
            .shrink()
            .pt(6.0)
            .gap(6.0)
            .child(
                text("On this page")
                    .font(crate::theme::font::LABEL)
                    .color(p.text),
            );
        for hd in page.headings.iter().filter(|hd| hd.level > 1) {
            let anchor_id = hd.id.clone();
            let hd_text = hd.text.clone();
            toc = toc.child(
                el().key(format!("help-anchor-{}", hd.id))
                    .role("link")
                    .label(hd_text.clone())
                    .focusable(true)
                    .press_on_return()
                    .cursor(Cursor::Pointer)
                    .on_press(move |st: &mut AppState| {
                        st.nav.active_help_anchor = Some(anchor_id.clone());
                        st.shell.help.last_link_note =
                            Some(format!("Jumped to section: #{anchor_id}"));
                    })
                    .child(
                        text(hd_text)
                            .font(crate::theme::font::SMALL)
                            .color(p.link)
                            .wrap(),
                    ),
            );
        }
        body_row = body_row.child(toc);
    }

    col()
        .key("help-view")
        .w_full()
        .h_full()
        .min_h(0.0)
        .padding(18.0)
        .gap(12.0)
        .fill(p.bg)
        .child(header)
        .child(body_row)
}
