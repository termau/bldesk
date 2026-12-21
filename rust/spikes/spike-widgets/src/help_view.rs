//! Tab 5: Bundled Help Pages rendering real `docs/help/*.md` files with `rune_kit::Markdown`.
//!
//! Strips YAML front matter, renders headings/tables/code blocks/lists/cross-links,
//! provides stop-word-weighted search, `markdown::find` in-page highlights, and an outline.

use rune::{El, TextEdit, col, el, row, spacer, text};
use rune_kit::{
    Badge, BadgeVariant, Button, ButtonVariant, Callout, CalloutVariant, Case, ControlSize, Kit,
    Markdown, TextInput, markdown,
};

use crate::model::{HelpDoc, load_help_docs};

const STOP_WORDS: &[&str] = &[
    "a", "an", "and", "are", "can", "do", "does", "for", "has", "have", "how", "i", "in", "is",
    "it", "my", "of", "on", "or", "that", "the", "this", "to", "what", "where", "why", "with",
];

pub struct HelpState {
    pub docs: Vec<HelpDoc>,
    pub active_slug: String,
    pub query: TextEdit,
    pub last_link: Option<String>,
}

impl Default for HelpState {
    fn default() -> Self {
        Self {
            docs: load_help_docs(),
            active_slug: "firewall".to_owned(),
            query: TextEdit::new(""),
            last_link: None,
        }
    }
}

impl HelpState {
    pub fn active_doc(&self) -> Option<&HelpDoc> {
        self.docs.iter().find(|d| d.slug == self.active_slug)
    }

    pub fn search(&self) -> Vec<(&HelpDoc, usize)> {
        let raw = self.query.text.trim().to_ascii_lowercase();
        if raw.is_empty() {
            return Vec::new();
        }
        let all: Vec<&str> = raw.split_whitespace().collect();
        let meaningful: Vec<&str> = all
            .iter()
            .copied()
            .filter(|w| !STOP_WORDS.contains(w))
            .collect();
        let words = if meaningful.is_empty() {
            all
        } else {
            meaningful
        };
        let mut hits = Vec::new();
        for doc in &self.docs {
            let title = doc.title.to_ascii_lowercase();
            let kw = doc.keywords.join(" ").to_ascii_lowercase();
            let headings = doc
                .headings
                .iter()
                .map(|(_, h)| h.to_ascii_lowercase())
                .collect::<Vec<_>>()
                .join(" ");
            let summary = doc.summary.to_ascii_lowercase();
            let body = doc.body.to_ascii_lowercase();
            let score: usize = words
                .iter()
                .map(|w| {
                    (if title.contains(w) { 12 } else { 0 })
                        + (if kw.contains(w) { 8 } else { 0 })
                        + (if headings.contains(w) { 5 } else { 0 })
                        + (if summary.contains(w) { 3 } else { 0 })
                        + (if body.contains(w) { 1 } else { 0 })
                })
                .sum();
            if score > 0 {
                hits.push((doc, score));
            }
        }
        hits.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.title.cmp(&b.0.title)));
        hits
    }

    pub fn open_href(&mut self, href: &str) {
        if let Some(rest) = href.strip_prefix("help:") {
            let (slug, heading) = rest.split_once('#').unwrap_or((rest, ""));
            if self.docs.iter().any(|d| d.slug == slug) {
                self.active_slug = slug.to_owned();
                self.last_link = Some(if heading.is_empty() {
                    format!("Followed internal link → help:{slug}")
                } else {
                    format!(
                        "Followed internal link → help:{slug}#{heading} (note: anchor auto-scroll not wired in spike)"
                    )
                });
            } else {
                self.last_link = Some(format!("Cross-link target not bundled in spike: {href}"));
            }
        } else {
            self.last_link = Some(format!(
                "External/deep link clicked (no browser opened): {href}"
            ));
        }
    }
}

pub fn view<S: 'static>(
    s: &S,
    get: fn(&S) -> &HelpState,
    get_mut: fn(&mut S) -> &mut HelpState,
    k: &Kit,
) -> El {
    let st = get(s);
    let c = &k.c;
    let query_str = st.query.text.trim().to_owned();
    let search_hits = st.search();
    let active = st.active_doc();

    // Left index column (scrollable)
    let mut index_col = col()
        .key("help-index-scroll")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(rune::ScrollSpec::default())
        .gap(4.0);

    if !query_str.is_empty() {
        index_col = index_col.child(
            text(format!("{} match(es)", search_hits.len()))
                .font(k.ty.small_medium)
                .color(c.text_muted),
        );
        for (doc, score) in &search_hits {
            let slug = doc.slug.to_owned();
            let active_now = st.active_slug == slug;
            index_col = index_col.child(
                Button::new(format!("{} ({score})", doc.title))
                    .variant(if active_now {
                        ButtonVariant::Contrast
                    } else {
                        ButtonVariant::Ghost
                    })
                    .control_size(ControlSize::Small)
                    .on_press(move |app: &mut S| {
                        get_mut(app).active_slug = slug.clone();
                    })
                    .build(k)
                    .w_full()
                    .key(format!("help-hit-{}", doc.slug)),
            );
        }
    } else {
        for group in ["Getting started", "Fleet", "Reference", "Spike check"] {
            index_col = index_col.child(
                text(group.to_ascii_uppercase())
                    .font(k.ty.small_medium)
                    .color(c.text_faint)
                    .pt(6.0),
            );
            for doc in st.docs.iter().filter(|d| d.group == group) {
                let slug = doc.slug.to_owned();
                let active_now = st.active_slug == slug;
                index_col = index_col.child(
                    Button::new(doc.title.clone())
                        .variant(if active_now {
                            ButtonVariant::Contrast
                        } else {
                            ButtonVariant::Ghost
                        })
                        .control_size(ControlSize::Small)
                        .on_press(move |app: &mut S| {
                            let h = get_mut(app);
                            h.active_slug = slug.clone();
                            h.last_link = None;
                        })
                        .build(k)
                        .w_full()
                        .key(format!("help-nav-{}", doc.slug)),
                );
            }
        }
    }

    let aside = col()
        .key("help-aside")
        .w(215.0)
        .h_full()
        .min_h(0.0)
        .padding(10.0)
        .gap(8.0)
        .radius(k.radius.md)
        .fill(c.layer_01)
        .border(1.0, c.border_base)
        .child(
            TextInput::new(&st.query)
                .placeholder("Search help pages…")
                .width(None)
                .on_edit(move |app: &mut S| &mut get_mut(app).query)
                .build(k)
                .key("help-search"),
        )
        .child(index_col);

    // Right rendered Markdown body
    let mut reader = col()
        .key("help-reader")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .min_h(0.0)
        .gap(8.0);

    if let Some(note) = &st.last_link {
        reader = reader.child(
            Callout::new()
                .variant(CalloutVariant::Info)
                .description(note.clone())
                .build(k)
                .key("help-link-banner"),
        );
    }

    if let Some(doc) = active {
        let highlights = if query_str.len() >= 2 {
            markdown::find(&doc.body, &query_str, Case::Insensitive)
        } else {
            Vec::new()
        };
        let match_count = highlights.len();

        let meta_bar = row()
            .w_full()
            .gap(8.0)
            .center_y()
            .flex_wrap()
            .child(
                Badge::new(format!("{} ({})", doc.title, doc.slug))
                    .variant(BadgeVariant::Accent)
                    .build(k),
            )
            .child(
                Badge::new(format!("{} headings", doc.headings.len()))
                    .variant(BadgeVariant::Neutral)
                    .build(k),
            )
            .child(if match_count > 0 {
                Badge::new(format!("{match_count} highlight(s)"))
                    .variant(BadgeVariant::Warning)
                    .build(k)
            } else {
                el()
            })
            .child(spacer())
            .child(
                Button::new("Table check")
                    .variant(ButtonVariant::Outline)
                    .control_size(ControlSize::Mini)
                    .on_press(move |app: &mut S| {
                        get_mut(app).active_slug = "table-demo".to_owned();
                    })
                    .build(k)
                    .key("help-jump-table-demo"),
            );

        let md = Markdown::new(&doc.body)
            .key(format!("md-{}", doc.slug))
            .highlights(highlights)
            .on_link(move |app: &mut S, url| {
                get_mut(app).open_href(url);
            })
            .build(k);

        let article = col()
            .key("help-article-scroll")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .scroll(rune::ScrollSpec::default())
            .padding(16.0)
            .gap(10.0)
            .radius(k.radius.md)
            .fill(c.layer_01)
            .border(1.0, c.border_base)
            .child(md);

        reader = reader.child(meta_bar).child(article);
    }

    let body = row()
        .key("help-body")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(12.0)
        .child(aside)
        .child(reader);

    col()
        .key("help-root")
        .w_full()
        .h_full()
        .min_h(0.0)
        .gap(8.0)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .flex_wrap()
                .child(
                    text("Bundled Help Pages — real docs/help/*.md")
                        .font(k.ty.body_medium)
                        .color(c.text_strong),
                )
                .child(spacer())
                .child(
                    text("rune_kit::Markdown · syntax · find")
                        .font(k.ty.small)
                        .color(c.text_faint),
                ),
        )
        .child(body)
}
