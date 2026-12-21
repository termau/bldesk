//! Deep link parser and formatter for `bldesk-rune://` (and legacy `bldesk://` in
//! pure parser checks) — port of BLDesk's `src/shared/deeplink.ts`.
//!
//! Supported routes:
//! - `bldesk-rune://server/<id>[/<subtab>]`
//! - `bldesk-rune://console/<id>`
//! - `bldesk-rune://ssh/<id>`
//! - `bldesk-rune://tab/<name>`
//! - `bldesk-rune://help[/<slug>][#<heading>]`
//! - `bldesk-rune://home`
//!
//! Optional `?account=<profile name or email>` switches profile before routing.

use serde::{Deserialize, Serialize};

use crate::identity::URL_SCHEME;
use crate::ssh::percent_encode_component;

/// Primary URL scheme for BLDesk Rune (`bldesk-rune`).
pub const DEEP_LINK_SCHEME: &str = URL_SCHEME;

/// Electron BLDesk URL scheme accepted by the pure parser for compatibility tests.
pub const LEGACY_DEEP_LINK_SCHEME: &str = "bldesk";

/// All supported server detail sub-tabs.
pub const SERVER_SUB_TABS: &[&str] = &[
    "overview",
    "remote-access",
    "usage",
    "cloud-init",
    "network",
    "backups",
    "firewall",
    "settings",
    "recovery",
    "change-plan",
    "cancel",
];

/// All supported top-level tabs.
pub const TOP_TABS: &[&str] = &[
    "servers",
    "templates",
    "vpcs",
    "firewall",
    "loadbalancers",
    "dns",
    "backups",
    "keys",
    "billing",
    "account",
    "history",
    "help",
    "map",
    "heatmap",
    "terminal",
    "settings",
];

/// Parsed deep link route.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum DeepLink {
    Help {
        slug: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        heading: Option<String>,
    },
    Server {
        server_id: u64,
        #[serde(skip_serializing_if = "Option::is_none")]
        sub_tab: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        account: Option<String>,
    },
    Console {
        server_id: u64,
        #[serde(skip_serializing_if = "Option::is_none")]
        account: Option<String>,
    },
    Ssh {
        server_id: u64,
        #[serde(skip_serializing_if = "Option::is_none")]
        account: Option<String>,
    },
    Tab {
        tab: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        account: Option<String>,
    },
    Home {
        #[serde(skip_serializing_if = "Option::is_none")]
        account: Option<String>,
    },
}

/// Returns `true` if `value` starts with `bldesk-rune:` or `bldesk:` (case-insensitive).
pub fn is_deep_link_url(value: &str) -> bool {
    let trimmed = value.trim_start();
    let lower = trimmed.to_ascii_lowercase();
    lower.starts_with(&format!("{DEEP_LINK_SCHEME}:"))
        || lower.starts_with(&format!("{LEGACY_DEEP_LINK_SCHEME}:"))
}

/// Returns `true` if `value` specifically uses the `bldesk-rune:` scheme.
pub fn is_rune_deep_link_url(value: &str) -> bool {
    value
        .trim_start()
        .to_ascii_lowercase()
        .starts_with(&format!("{DEEP_LINK_SCHEME}:"))
}

/// Returns process arguments after the executable, dropping any deep link URL so
/// an update restart does not re-open the link that launched the app.
pub fn restart_arguments(argv: &[String]) -> Vec<String> {
    if argv.is_empty() {
        return Vec::new();
    }
    argv[1..]
        .iter()
        .filter(|arg| !is_deep_link_url(arg))
        .cloned()
        .collect()
}

/// Finds the first deep link argument in `argv`.
pub fn find_deep_link_in_argv(argv: &[String]) -> Option<&str> {
    argv.iter()
        .map(String::as_str)
        .find(|arg| is_deep_link_url(arg))
}

/// Parses a `bldesk-rune://` or `bldesk://` URL into a [`DeepLink`], returning `None`
/// for anything malformed or unknown.
pub fn parse_deep_link(raw: &str) -> Option<DeepLink> {
    let trimmed = raw.trim();
    let (scheme, rest) = trimmed.split_once(':')?;
    let scheme_lower = scheme.to_ascii_lowercase();
    if scheme_lower != DEEP_LINK_SCHEME && scheme_lower != LEGACY_DEEP_LINK_SCHEME {
        return None;
    }

    // Split fragment (#heading) and query (?account=...) from path.
    let (before_hash, raw_hash) = match rest.split_once('#') {
        Some((b, h)) => (b, Some(h)),
        None => (rest, None),
    };
    let (authority_and_path, raw_query) = match before_hash.split_once('?') {
        Some((p, q)) => (p, Some(q)),
        None => (before_hash, None),
    };

    let without_slashes = authority_and_path
        .strip_prefix("//")
        .unwrap_or(authority_and_path);

    let mut segments = Vec::new();
    for seg in without_slashes.split('/') {
        let decoded = percent_decode(seg)?.trim().to_ascii_lowercase();
        if !decoded.is_empty() {
            segments.push(decoded);
        }
    }

    let heading = match raw_hash {
        Some(h) if !h.is_empty() => Some(percent_decode(h)?),
        _ => None,
    };

    let account = raw_query.and_then(|q| {
        q.split('&').find_map(|pair| {
            let (k, v) = pair.split_once('=')?;
            if k == "account" {
                let decoded = percent_decode_form(v)?;
                let t = decoded.trim();
                (!t.is_empty()).then(|| t.to_owned())
            } else {
                None
            }
        })
    });

    let head = segments.first().map(String::as_str);
    let a = segments.get(1).map(String::as_str);
    let b = segments.get(2).map(String::as_str);

    match head {
        Some("help") => {
            if segments.len() > 2 {
                return None;
            }
            if let Some(slug) = a
                && !is_slug_or_anchor(slug)
            {
                return None;
            }
            if let Some(h) = &heading
                && !is_slug_or_anchor(h)
            {
                return None;
            }
            Some(DeepLink::Help {
                slug: a.unwrap_or("getting-started").to_owned(),
                heading,
            })
        }
        None | Some("home") => Some(DeepLink::Home { account }),
        Some("server") | Some("servers") => {
            let id = parse_server_id(a?)?;
            let sub_tab = b.filter(|s| SERVER_SUB_TABS.contains(s)).map(str::to_owned);
            Some(DeepLink::Server {
                server_id: id,
                sub_tab,
                account,
            })
        }
        Some("console") => Some(DeepLink::Console {
            server_id: parse_server_id(a?)?,
            account,
        }),
        Some("ssh") => Some(DeepLink::Ssh {
            server_id: parse_server_id(a?)?,
            account,
        }),
        Some("tab") => {
            let tab = a?;
            if !TOP_TABS.contains(&tab) {
                return None;
            }
            Some(DeepLink::Tab {
                tab: tab.to_owned(),
                account,
            })
        }
        _ => None,
    }
}

/// Formats a [`DeepLink`] back to its canonical `bldesk-rune://` URL.
pub fn format_deep_link(link: &DeepLink) -> String {
    format_deep_link_with_scheme(link, DEEP_LINK_SCHEME)
}

/// Formats a [`DeepLink`] using an explicit scheme (e.g. `bldesk-rune`).
pub fn format_deep_link_with_scheme(link: &DeepLink, scheme: &str) -> String {
    let (path, account) = match link {
        DeepLink::Help { slug, heading } => {
            let hash = heading
                .as_deref()
                .map(|h| format!("#{}", percent_encode_component(h)))
                .unwrap_or_default();
            return format!("{scheme}://help/{}{hash}", percent_encode_component(slug));
        }
        DeepLink::Home { account } => ("home".to_owned(), account.as_deref()),
        DeepLink::Server {
            server_id,
            sub_tab,
            account,
        } => {
            let p = match sub_tab.as_deref() {
                Some(st) if st != "overview" => format!("server/{server_id}/{st}"),
                _ => format!("server/{server_id}"),
            };
            (p, account.as_deref())
        }
        DeepLink::Console { server_id, account } => {
            (format!("console/{server_id}"), account.as_deref())
        }
        DeepLink::Ssh { server_id, account } => (format!("ssh/{server_id}"), account.as_deref()),
        DeepLink::Tab { tab, account } => (format!("tab/{tab}"), account.as_deref()),
    };

    match account {
        Some(acct) if !acct.is_empty() => {
            format!(
                "{scheme}://{path}?account={}",
                percent_encode_component(acct)
            )
        }
        _ => format!("{scheme}://{path}"),
    }
}

fn parse_server_id(s: &str) -> Option<u64> {
    if s.is_empty() || s.len() > 12 || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse::<u64>().ok()
}

fn is_slug_or_anchor(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn percent_decode(input: &str) -> Option<String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if i + 2 >= bytes.len() {
                return None;
            }
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok()?;
            let val = u8::from_str_radix(hex, 16).ok()?;
            out.push(val);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

fn percent_decode_form(input: &str) -> Option<String> {
    percent_decode(&input.replace('+', " "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restart_arguments_keep_flags_and_drop_links() {
        let argv = vec![
            "/opt/BLDesk/bldesk-rune".into(),
            "bldesk-rune://server/42?account=Work".into(),
            "--user-data-dir=/tmp/x".into(),
        ];
        assert_eq!(restart_arguments(&argv), vec!["--user-data-dir=/tmp/x"]);
        assert_eq!(
            restart_arguments(&["/opt/BLDesk/bldesk-rune".into()]),
            Vec::<String>::new()
        );
        let mixed = vec![
            "x".into(),
            "BLDESK://home".into(),
            "bldesk:tab/dns".into(),
            "bldesk-rune://tab/firewall".into(),
            "/home/me/bldesk:file".into(),
            "https://example.com".into(),
        ];
        assert_eq!(
            restart_arguments(&mixed),
            vec!["/home/me/bldesk:file", "https://example.com"]
        );
    }

    #[test]
    fn parses_and_formats_all_routes() {
        assert_eq!(
            parse_deep_link("bldesk-rune://server/42/backups?account=Work"),
            Some(DeepLink::Server {
                server_id: 42,
                sub_tab: Some("backups".into()),
                account: Some("Work".into()),
            })
        );
        assert_eq!(
            parse_deep_link("bldesk://server/42/backups?account=Work"),
            Some(DeepLink::Server {
                server_id: 42,
                sub_tab: Some("backups".into()),
                account: Some("Work".into()),
            })
        );
        assert_eq!(
            parse_deep_link("bldesk-rune://help/firewall#rules"),
            Some(DeepLink::Help {
                slug: "firewall".into(),
                heading: Some("rules".into()),
            })
        );
        assert_eq!(
            parse_deep_link("bldesk-rune://tab/dns"),
            Some(DeepLink::Tab {
                tab: "dns".into(),
                account: None,
            })
        );
        assert_eq!(
            parse_deep_link("bldesk-rune://ssh/101"),
            Some(DeepLink::Ssh {
                server_id: 101,
                account: None,
            })
        );
        assert_eq!(
            parse_deep_link("bldesk-rune://console/101"),
            Some(DeepLink::Console {
                server_id: 101,
                account: None,
            })
        );
        assert_eq!(parse_deep_link("bldesk-rune://tab/nope"), None);
        assert_eq!(parse_deep_link("bldesk-rune://server/notanid"), None);
        assert_eq!(parse_deep_link("https://example.com"), None);

        let link = DeepLink::Server {
            server_id: 42,
            sub_tab: Some("network".into()),
            account: Some("Work Org".into()),
        };
        assert_eq!(
            format_deep_link(&link),
            "bldesk-rune://server/42/network?account=Work%20Org"
        );
    }
}
