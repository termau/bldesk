//! Bundled offline help pages and Ask BinaryLane client (port of BLDesk's
//! `src/renderer/src/lib/help.ts`, `helpMarkdown.ts`, `src/shared/help-api.ts`,
//! and `src/main/help.ts`).
//!
//! Embeds ALL 34 real `docs/help/*.md` pages at compile time, strips YAML front matter,
//! performs stop-word-weighted search (initial cap 5), resolves `help:slug#heading`
//! cross-links, and exposes an Ask BinaryLane client targeting `https://uai.adamhomenet.com`
//! that sends ONLY visible search text (never tokens, profiles, servers, or History).

use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Ask BinaryLane service origin (no access to BinaryLane accounts).
pub const HELP_API_ORIGIN: &str = "https://uai.adamhomenet.com";

/// HTTP timeout for Ask BinaryLane requests.
pub const HELP_TIMEOUT_MS: u64 = 20_000;

/// Initial hit cap when searching help from the command palette.
pub const INITIAL_HELP_LIMIT: usize = 5;

/// Refusal message when text pasted into the help box resembles a token or private key.
pub const SECRET_NOT_SENT: &str =
    "That looks like a token or key, so it was not sent to the help service.";

/// Embedded raw Markdown sources for all 34 bundled help pages.
pub const RAW_HELP_PAGES: &[(&str, &str)] = &[
    ("account", include_str!("../../../../docs/help/account.md")),
    ("backups", include_str!("../../../../docs/help/backups.md")),
    ("billing", include_str!("../../../../docs/help/billing.md")),
    (
        "confirm-and-history",
        include_str!("../../../../docs/help/confirm-and-history.md"),
    ),
    (
        "deep-links",
        include_str!("../../../../docs/help/deep-links.md"),
    ),
    ("dns", include_str!("../../../../docs/help/dns.md")),
    (
        "firewall",
        include_str!("../../../../docs/help/firewall.md"),
    ),
    (
        "getting-started",
        include_str!("../../../../docs/help/getting-started.md"),
    ),
    ("heatmap", include_str!("../../../../docs/help/heatmap.md")),
    ("help", include_str!("../../../../docs/help/help.md")),
    ("history", include_str!("../../../../docs/help/history.md")),
    ("keys", include_str!("../../../../docs/help/keys.md")),
    (
        "loadbalancers",
        include_str!("../../../../docs/help/loadbalancers.md"),
    ),
    ("map", include_str!("../../../../docs/help/map.md")),
    ("palette", include_str!("../../../../docs/help/palette.md")),
    (
        "server-backups",
        include_str!("../../../../docs/help/server-backups.md"),
    ),
    (
        "server-cancel",
        include_str!("../../../../docs/help/server-cancel.md"),
    ),
    (
        "server-change-plan",
        include_str!("../../../../docs/help/server-change-plan.md"),
    ),
    (
        "server-cloud-init",
        include_str!("../../../../docs/help/server-cloud-init.md"),
    ),
    (
        "server-firewall",
        include_str!("../../../../docs/help/server-firewall.md"),
    ),
    (
        "server-network",
        include_str!("../../../../docs/help/server-network.md"),
    ),
    (
        "server-overview",
        include_str!("../../../../docs/help/server-overview.md"),
    ),
    (
        "server-recovery",
        include_str!("../../../../docs/help/server-recovery.md"),
    ),
    (
        "server-remote-access",
        include_str!("../../../../docs/help/server-remote-access.md"),
    ),
    (
        "server-settings",
        include_str!("../../../../docs/help/server-settings.md"),
    ),
    (
        "server-usage",
        include_str!("../../../../docs/help/server-usage.md"),
    ),
    ("servers", include_str!("../../../../docs/help/servers.md")),
    (
        "settings",
        include_str!("../../../../docs/help/settings.md"),
    ),
    (
        "shortcuts",
        include_str!("../../../../docs/help/shortcuts.md"),
    ),
    (
        "templates",
        include_str!("../../../../docs/help/templates.md"),
    ),
    (
        "terminal",
        include_str!("../../../../docs/help/terminal.md"),
    ),
    ("tray", include_str!("../../../../docs/help/tray.md")),
    (
        "troubleshooting",
        include_str!("../../../../docs/help/troubleshooting.md"),
    ),
    ("vpcs", include_str!("../../../../docs/help/vpcs.md")),
];

const STOP_WORDS: &[&str] = &[
    "a", "an", "and", "are", "can", "do", "does", "for", "had", "has", "have", "how", "i", "in",
    "is", "it", "my", "of", "on", "or", "that", "the", "this", "to", "what", "where", "why",
    "with", "you", "your",
];

#[derive(Debug, Deserialize)]
struct FrontMatter {
    title: String,
    summary: String,
    keywords: Vec<String>,
}

/// Heading anchor extracted from a help page body.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HelpHeading {
    pub id: String,
    pub text: String,
    pub level: u8,
}

/// Parsed bundled help page with YAML front matter stripped.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HelpPage {
    pub slug: String,
    pub title: String,
    pub summary: String,
    pub keywords: Vec<String>,
    pub body: String,
    pub headings: Vec<HelpHeading>,
}

/// Search match returned by [`search_help`] / [`search_help_limited`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HelpHit {
    pub page: &'static HelpPage,
    pub score: u32,
    pub heading: Option<String>,
}

/// Parsed `help:slug#heading` cross-link target.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HelpLinkTarget {
    pub slug: String,
    pub heading: Option<String>,
}

/// Splits YAML front matter (`--- ... ---`) from the Markdown body.
pub fn strip_front_matter(raw: &str) -> Result<(&str, &str), String> {
    let normalized = raw
        .strip_prefix("---\r\n")
        .or_else(|| raw.strip_prefix("---\n"));
    let Some(rest) = normalized else {
        return Err("Help front matter missing".to_owned());
    };
    let end_idx = rest
        .find("\r\n---\r\n")
        .map(|i| (i, i + 7))
        .or_else(|| rest.find("\n---\n").map(|i| (i, i + 5)))
        .ok_or_else(|| "Help front matter closing delimiter missing".to_owned())?;
    Ok((&rest[..end_idx.0], &rest[end_idx.1..]))
}

/// Computes a URL-safe anchor id for a Markdown heading.
pub fn help_heading_id(text: &str) -> String {
    let cleaned: String = text
        .to_ascii_lowercase()
        .chars()
        .filter(|&c| c != '`' && c != '*')
        .collect();
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in cleaned.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch);
            prev_dash = false;
        } else if !out.is_empty() && !prev_dash {
            out.push('-');
            prev_dash = true;
        }
    }
    out.trim_matches('-').to_owned()
}

/// Extracts all level 1–3 Markdown headings outside fenced code blocks, appending `-2`, `-3` for duplicates.
pub fn extract_headings(body: &str) -> Vec<HelpHeading> {
    let mut fenced = false;
    let mut counts: HashMap<String, usize> = HashMap::new();
    let mut out = Vec::new();
    for line in body.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l)) {
        if line.starts_with("```") {
            fenced = !fenced;
            continue;
        }
        if fenced {
            continue;
        }
        let hashes = line.bytes().take_while(|&b| b == b'#').count();
        if (1..=3).contains(&hashes) && line.as_bytes().get(hashes) == Some(&b' ') {
            let text = line[hashes + 1..].trim().to_owned();
            if text.is_empty() {
                continue;
            }
            let base = help_heading_id(&text);
            let n = counts.entry(base.clone()).or_insert(0);
            *n += 1;
            let id = if *n > 1 { format!("{base}-{n}") } else { base };
            out.push(HelpHeading {
                id,
                text,
                level: hashes as u8,
            });
        }
    }
    out
}

/// Parses a single help Markdown document.
pub fn parse_help_page(slug: &str, raw: &str) -> Result<HelpPage, String> {
    let (front, body_raw) = strip_front_matter(raw)?;
    let meta: FrontMatter = serde_yaml_rust2::from_str(front)
        .map_err(|e| format!("Invalid front matter in {slug}: {e}"))?;
    if meta.title.trim().is_empty() || meta.summary.trim().is_empty() || meta.keywords.is_empty() {
        return Err(format!("Incomplete front matter in {slug}"));
    }
    let body = body_raw.trim().to_owned();
    let headings = extract_headings(&body);
    Ok(HelpPage {
        slug: slug.to_owned(),
        title: meta.title,
        summary: meta.summary,
        keywords: meta.keywords,
        body,
        headings,
    })
}

/// Returns all 34 bundled help pages, parsed once and sorted alphabetically by title.
pub fn help_pages() -> &'static [HelpPage] {
    static PAGES: OnceLock<Vec<HelpPage>> = OnceLock::new();
    PAGES.get_or_init(|| {
        let mut pages: Vec<HelpPage> = RAW_HELP_PAGES
            .iter()
            .map(|(slug, raw)| {
                parse_help_page(slug, raw)
                    .unwrap_or_else(|e| panic!("bundled help page {slug} invalid: {e}"))
            })
            .collect();
        pages.sort_by(|a, b| a.title.cmp(&b.title));
        pages
    })
}

/// Looks up a bundled help page by slug.
pub fn find_help_page(slug: &str) -> Option<&'static HelpPage> {
    help_pages().iter().find(|p| p.slug == slug)
}

/// Resolves a `help:slug#heading` cross-link and verifies the target page (and heading if given) exists.
pub fn resolve_help_link(href: &str) -> Option<(&'static HelpPage, Option<&'static HelpHeading>)> {
    let target = parse_help_link(href)?;
    let page = find_help_page(&target.slug)?;
    let heading = match target.heading.as_deref() {
        Some(h) => Some(page.headings.iter().find(|hd| hd.id == h)?),
        None => None,
    };
    Some((page, heading))
}

/// Parses a `help:slug[#heading]` string without checking existence.
pub fn parse_help_link(href: &str) -> Option<HelpLinkTarget> {
    let rest = href.strip_prefix("help:")?;
    let (slug, heading) = match rest.split_once('#') {
        Some((s, h)) if !h.is_empty() => (s, Some(h.to_owned())),
        Some((s, _)) => (s, None),
        None => (rest, None),
    };
    if slug.is_empty() {
        return None;
    }
    Some(HelpLinkTarget {
        slug: slug.to_owned(),
        heading,
    })
}

/// Stop-word-weighted search over all bundled help pages.
pub fn search_help(query: &str) -> Vec<HelpHit> {
    let all: Vec<String> = query
        .to_ascii_lowercase()
        .split_whitespace()
        .map(str::to_owned)
        .collect();
    let stop: HashSet<&str> = STOP_WORDS.iter().copied().collect();
    let meaningful: Vec<String> = all
        .iter()
        .filter(|w| !stop.contains(w.as_str()))
        .cloned()
        .collect();
    let words = if meaningful.is_empty() {
        &all
    } else {
        &meaningful
    };
    if words.is_empty() {
        return Vec::new();
    }

    let mut hits: Vec<HelpHit> = help_pages()
        .iter()
        .filter_map(|page| {
            let title = page.title.to_ascii_lowercase();
            let keywords = page.keywords.join(" ").to_ascii_lowercase();
            let summary = page.summary.to_ascii_lowercase();
            let body = page.body.to_ascii_lowercase();
            let heading = page
                .headings
                .iter()
                .find(|h| {
                    words
                        .iter()
                        .all(|w| h.text.to_ascii_lowercase().contains(w))
                })
                .map(|h| h.id.clone());

            let score: u32 = words
                .iter()
                .map(|w| {
                    let mut s = 0u32;
                    if title.contains(w) {
                        s += 12;
                    }
                    if keywords.contains(w) {
                        s += 8;
                    }
                    if page
                        .headings
                        .iter()
                        .any(|h| h.text.to_ascii_lowercase().contains(w))
                    {
                        s += 5;
                    }
                    if summary.contains(w) {
                        s += 3;
                    }
                    if body.contains(w) {
                        s += 1;
                    }
                    s
                })
                .sum();

            if score > 0 && (words.len() < 2 || score > words.len() as u32) {
                Some(HelpHit {
                    page,
                    score,
                    heading,
                })
            } else {
                None
            }
        })
        .collect();

    hits.sort_by(|a, b| {
        b.score
            .cmp(&a.score)
            .then_with(|| a.page.title.cmp(&b.page.title))
    });
    hits
}

/// Stop-word-weighted search capped at `limit` hits.
pub fn search_help_limited(query: &str, limit: usize) -> Vec<HelpHit> {
    let mut hits = search_help(query);
    hits.truncate(limit);
    hits
}

// ---------------------------------------------------------------------------
// Ask BinaryLane client (visible search text ONLY; never account context)
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HelpArticleLink {
    pub title: String,
    pub url: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HelpAnswer {
    pub answer: String,
    pub results: Vec<HelpArticleLink>,
    pub id: String,
}

/// Detects accidental tokens, hashes, or private-key blocks before sending text to the help API.
pub fn looks_like_secret(value: &str) -> bool {
    if value.contains("-----BEGIN ") && (value.contains("PRIVATE KEY") || value.contains("OPENSSH"))
    {
        return true;
    }
    value.split_whitespace().any(|word| {
        word.len() >= 32
            && word.bytes().all(|b| {
                b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'+' | b'/' | b'=' | b'.')
            })
            && word.bytes().any(|b| b.is_ascii_alphabetic())
            && word.bytes().any(|b| b.is_ascii_digit())
    })
}

/// Validates and trims visible help search text before transmitting it.
pub fn validate_help_question(value: &str) -> Result<String, String> {
    let trimmed = value.trim();
    if trimmed.is_empty() || value.len() > 1000 {
        return Err("Enter a question of 1–1000 characters.".to_owned());
    }
    if looks_like_secret(value) {
        return Err(SECRET_NOT_SENT.to_owned());
    }
    Ok(trimmed.to_owned())
}

/// Allow-list for links returned by Ask BinaryLane (official docs only).
pub fn is_help_article_url(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else {
        return false;
    };
    let (authority, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    // Reject embedded credentials or non-default ports.
    if authority.contains('@') || authority.contains(':') {
        return false;
    }
    let path_no_query = path.split(['?', '#']).next().unwrap_or(path);
    (authority == "support.binarylane.com.au" && path_no_query.starts_with("/support/solutions/"))
        || (authority == "api.binarylane.com.au"
            && (path_no_query == "/reference" || path_no_query.starts_with("/reference/")))
}

/// Parses and sanitises an Ask BinaryLane JSON response.
pub fn parse_help_answer(value: &Value) -> Result<HelpAnswer, String> {
    let obj = value
        .as_object()
        .ok_or_else(|| "Invalid help response.".to_owned())?;
    let answer = obj
        .get("answer")
        .and_then(Value::as_str)
        .ok_or_else(|| "Invalid help response.".to_owned())?
        .to_owned();
    let id = obj
        .get("id")
        .and_then(Value::as_str)
        .ok_or_else(|| "Invalid help response.".to_owned())?
        .to_owned();
    let raw_results = obj
        .get("results")
        .and_then(Value::as_array)
        .ok_or_else(|| "Invalid help response.".to_owned())?;
    let results = raw_results
        .iter()
        .filter_map(|r| {
            let ro = r.as_object()?;
            let title = ro.get("title")?.as_str()?;
            let url = ro.get("url")?.as_str()?;
            is_help_article_url(url).then(|| HelpArticleLink {
                title: title.to_owned(),
                url: url.to_owned(),
            })
        })
        .collect();
    Ok(HelpAnswer {
        answer,
        results,
        id,
    })
}

/// Parses and caps Ask BinaryLane query suggestions (at most 6 unique items).
pub fn parse_help_suggestions(value: &Value) -> Result<Vec<String>, String> {
    let arr = value
        .as_object()
        .and_then(|o| o.get("suggestions"))
        .and_then(Value::as_array)
        .ok_or_else(|| "Invalid help suggestions.".to_owned())?;
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for item in arr {
        if let Some(s) = item.as_str()
            && !s.trim().is_empty()
            && s.len() <= 1000
            && seen.insert(s.to_owned())
        {
            out.push(s.to_owned());
            if out.len() >= 6 {
                break;
            }
        }
    }
    Ok(out)
}

/// Minimal HTTP client for Ask BinaryLane (`https://uai.adamhomenet.com`).
///
/// Security invariant: accepts ONLY visible search text — never tokens, profile IDs,
/// server lists, or History.
#[derive(Clone, Debug)]
pub struct HelpApiClient {
    origin: String,
    agent: ureq::Agent,
}

impl Default for HelpApiClient {
    fn default() -> Self {
        Self::new(HELP_API_ORIGIN)
    }
}

impl HelpApiClient {
    pub fn new(origin: impl Into<String>) -> Self {
        #[allow(deprecated)] // ring is selected in Cargo.toml because aws-lc-rs needs cmake.
        let crypto = std::sync::Arc::new(rustls::crypto::ring::default_provider());
        let tls = ureq::tls::TlsConfig::builder()
            .provider(ureq::tls::TlsProvider::Rustls)
            .unversioned_rustls_crypto_provider(crypto)
            .build();
        let config = ureq::Agent::config_builder()
            .tls_config(tls)
            .timeout_global(Some(Duration::from_millis(HELP_TIMEOUT_MS)))
            .max_redirects(0)
            .build();
        Self {
            origin: origin.into().trim_end_matches('/').to_owned(),
            agent: ureq::Agent::new_with_config(config),
        }
    }

    pub fn ask(&self, visible_question: &str) -> Result<HelpAnswer, String> {
        let q = validate_help_question(visible_question)?;
        let encoded = crate::ssh::percent_encode_component(&q);
        let url = format!("{}/api/help?q={encoded}", self.origin);
        let body: Value = self
            .agent
            .get(&url)
            .header("Accept", "application/json")
            .call()
            .map_err(|_| "Could not reach BinaryLane help.".to_owned())?
            .body_mut()
            .read_json()
            .map_err(|_| "Invalid help response.".to_owned())?;
        parse_help_answer(&body)
    }

    pub fn suggest(&self, visible_prefix: &str) -> Result<Vec<String>, String> {
        let q = validate_help_question(visible_prefix)?;
        let encoded = crate::ssh::percent_encode_component(&q);
        let url = format!("{}/api/help/suggest?q={encoded}", self.origin);
        let body: Value = self
            .agent
            .get(&url)
            .header("Accept", "application/json")
            .call()
            .map_err(|_| "Could not reach BinaryLane help.".to_owned())?
            .body_mut()
            .read_json()
            .map_err(|_| "Invalid help suggestions.".to_owned())?;
        parse_help_suggestions(&body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embeds_all_34_real_help_pages_with_valid_front_matter() {
        assert_eq!(RAW_HELP_PAGES.len(), 34);
        assert_eq!(help_pages().len(), 34);
        for page in help_pages() {
            assert!(!page.title.is_empty());
            assert!(!page.summary.is_empty());
            assert!(!page.keywords.is_empty());
            assert!(
                !page.body.starts_with("---"),
                "front matter not stripped on {}",
                page.slug
            );
        }
    }

    #[test]
    fn search_strips_stop_words_and_caps_initial_hits() {
        let hits = search_help_limited("how do I configure the firewall", INITIAL_HELP_LIMIT);
        assert!(!hits.is_empty());
        assert!(hits.len() <= INITIAL_HELP_LIMIT);
        assert!(hits.iter().any(|h| h.page.slug == "firewall"));
    }

    #[test]
    fn secret_filter_and_article_url_allow_list() {
        assert!(looks_like_secret("-----BEGIN OPENSSH PRIVATE KEY-----"));
        assert!(looks_like_secret(
            "my token is abcdef0123456789abcdef0123456789abcd"
        ));
        assert!(!looks_like_secret("how do I add an IPv4 firewall rule"));
        assert_eq!(
            validate_help_question("abcdef0123456789abcdef0123456789abcd"),
            Err(SECRET_NOT_SENT.into())
        );

        assert!(is_help_article_url(
            "https://support.binarylane.com.au/support/solutions/articles/1"
        ));
        assert!(is_help_article_url(
            "https://api.binarylane.com.au/reference/"
        ));
        assert!(!is_help_article_url(
            "http://support.binarylane.com.au/support/solutions/articles/1"
        ));
        assert!(!is_help_article_url(
            "https://user@support.binarylane.com.au/support/solutions/1"
        ));
        assert!(!is_help_article_url(
            "https://evil.example/support/solutions/1"
        ));
    }
}
