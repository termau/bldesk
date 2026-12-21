//! `bldesk-rune://` deep link parser and canonical formatter.
//!
//! Matches BLDesk's `src/shared/deeplink.ts` grammar using the distinct `bldesk-rune` scheme so
//! this spike never collides with Electron BLDesk's `bldesk://` OS handler.

use bldesk_core::URL_SCHEME;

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

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DeepLink {
    Help {
        slug: String,
        heading: Option<String>,
    },
    Server {
        server_id: u64,
        sub_tab: Option<String>,
        account: Option<String>,
    },
    Console {
        server_id: u64,
        account: Option<String>,
    },
    Ssh {
        server_id: u64,
        account: Option<String>,
    },
    Tab {
        tab: String,
        account: Option<String>,
    },
    Home {
        account: Option<String>,
    },
}

impl DeepLink {
    pub fn summary(&self) -> String {
        match self {
            Self::Help { slug, heading } => match heading {
                Some(h) => format!("help/{slug}#{h}"),
                None => format!("help/{slug}"),
            },
            Self::Server {
                server_id,
                sub_tab,
                account,
            } => {
                let sub = sub_tab.as_deref().unwrap_or("overview");
                match account {
                    Some(a) => format!("server/{server_id}/{sub} (account={a})"),
                    None => format!("server/{server_id}/{sub}"),
                }
            }
            Self::Console { server_id, account } => match account {
                Some(a) => format!("console/{server_id} (account={a})"),
                None => format!("console/{server_id}"),
            },
            Self::Ssh { server_id, account } => match account {
                Some(a) => format!("ssh/{server_id} (account={a})"),
                None => format!("ssh/{server_id}"),
            },
            Self::Tab { tab, account } => match account {
                Some(a) => format!("tab/{tab} (account={a})"),
                None => format!("tab/{tab}"),
            },
            Self::Home { account } => match account {
                Some(a) => format!("home (account={a})"),
                None => "home".to_owned(),
            },
        }
    }
}

pub fn is_deep_link_url(raw: &str) -> bool {
    let trimmed = raw.trim();
    trimmed
        .get(..URL_SCHEME.len() + 1)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(&format!("{URL_SCHEME}:")))
}

fn is_slug(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn is_server_id(s: &str) -> Option<u64> {
    if s.is_empty() || s.len() > 12 || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse::<u64>().ok()
}

fn percent_decode(input: &str) -> Option<String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' => {
                if i + 2 >= bytes.len() {
                    return None;
                }
                let hi = (bytes[i + 1] as char).to_digit(16)?;
                let lo = (bytes[i + 2] as char).to_digit(16)?;
                out.push(((hi << 4) | lo) as u8);
                i += 3;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8(out).ok()
}

fn percent_encode_component(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for &b in input.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            use std::fmt::Write;
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

fn parse_query_account(query: &str) -> Option<String> {
    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=')
            && k == "account"
        {
            // Support '+' as space per application/x-www-form-urlencoded.
            let decoded = percent_decode(&v.replace('+', " "))?;
            let trimmed = decoded.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_owned());
            }
        }
    }
    None
}

/// Parses a `bldesk-rune://` (or `bldesk-rune:///...` / `bldesk-rune:...`) URL.
/// Returns `None` for unknown schemes, hosts, invalid server IDs, malformed percent escapes,
/// or unknown top-level tabs. Unknown server sub-tabs fall back to `None` (overview).
pub fn parse_deep_link(raw: &str) -> Option<DeepLink> {
    let trimmed = raw.trim();
    if !is_deep_link_url(trimmed) {
        return None;
    }
    let rest = trimmed.get(URL_SCHEME.len() + 1..)?;

    if rest.chars().any(char::is_control) {
        return None;
    }

    let (without_hash, raw_hash) = match rest.split_once('#') {
        Some((before, h)) => (before, Some(h)),
        None => (rest, None),
    };
    let (without_query, raw_query) = match without_hash.split_once('?') {
        Some((before, q)) => (before, Some(q)),
        None => (without_hash, None),
    };

    let path = without_query.strip_prefix("//").unwrap_or(without_query);
    let mut segments = Vec::new();
    for seg in path.split('/') {
        let decoded = percent_decode(seg)?;
        let normalized = decoded.trim().to_ascii_lowercase();
        if !normalized.is_empty() {
            segments.push(normalized);
        }
    }

    let heading = match raw_hash {
        Some(h) if !h.is_empty() => Some(percent_decode(h)?),
        _ => None,
    };
    let account = raw_query.and_then(parse_query_account);

    let head = segments.first().map(String::as_str);
    let a = segments.get(1).map(String::as_str);
    let b = segments.get(2).map(String::as_str);

    match head {
        Some("help") => {
            if segments.len() > 2 {
                return None;
            }
            if let Some(slug) = a
                && !is_slug(slug)
            {
                return None;
            }
            if let Some(h) = heading.as_deref()
                && !is_slug(h)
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
            let server_id = is_server_id(a?)?;
            let sub_tab = b.filter(|s| SERVER_SUB_TABS.contains(s)).map(str::to_owned);
            Some(DeepLink::Server {
                server_id,
                sub_tab,
                account,
            })
        }
        Some("console") => Some(DeepLink::Console {
            server_id: is_server_id(a?)?,
            account,
        }),
        Some("ssh") => Some(DeepLink::Ssh {
            server_id: is_server_id(a?)?,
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
        Some(_) => None,
    }
}

/// Formats a [`DeepLink`] back to its canonical `bldesk-rune://` URL.
pub fn format_deep_link(link: &DeepLink) -> String {
    match link {
        DeepLink::Help { slug, heading } => {
            let base = format!("{URL_SCHEME}://help/{}", percent_encode_component(slug));
            match heading {
                Some(h) => format!("{base}#{}", percent_encode_component(h)),
                None => base,
            }
        }
        DeepLink::Home { account } => with_account(format!("{URL_SCHEME}://home"), account),
        DeepLink::Server {
            server_id,
            sub_tab,
            account,
        } => {
            let path = match sub_tab.as_deref() {
                Some(sub) if sub != "overview" => {
                    format!("{URL_SCHEME}://server/{server_id}/{sub}")
                }
                _ => format!("{URL_SCHEME}://server/{server_id}"),
            };
            with_account(path, account)
        }
        DeepLink::Console { server_id, account } => {
            with_account(format!("{URL_SCHEME}://console/{server_id}"), account)
        }
        DeepLink::Ssh { server_id, account } => {
            with_account(format!("{URL_SCHEME}://ssh/{server_id}"), account)
        }
        DeepLink::Tab { tab, account } => {
            with_account(format!("{URL_SCHEME}://tab/{tab}"), account)
        }
    }
}

fn with_account(base: String, account: &Option<String>) -> String {
    match account.as_deref() {
        Some(a) if !a.is_empty() => format!("{base}?account={}", percent_encode_component(a)),
        _ => base,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_all_supported_link_kinds() {
        let cases = [
            "bldesk-rune://server/12345/firewall?account=test%40example.invalid",
            "bldesk-rune://server/42",
            "bldesk-rune://console/9001",
            "bldesk-rune://ssh/77?account=staging",
            "bldesk-rune://tab/dns",
            "bldesk-rune://help/getting-started#first-steps",
            "bldesk-rune://home",
        ];
        for raw in cases {
            let parsed = parse_deep_link(raw).unwrap_or_else(|| panic!("failed to parse {raw}"));
            assert_eq!(format_deep_link(&parsed), raw);
        }
    }

    #[test]
    fn accepts_triple_slash_and_schemeless_slashes_and_defaults() {
        assert_eq!(
            parse_deep_link("bldesk-rune:///server/123"),
            Some(DeepLink::Server {
                server_id: 123,
                sub_tab: None,
                account: None,
            })
        );
        assert_eq!(
            parse_deep_link("bldesk-rune:server/123/unknown-tab"),
            Some(DeepLink::Server {
                server_id: 123,
                sub_tab: None,
                account: None,
            })
        );
        assert_eq!(
            parse_deep_link("bldesk-rune://help?account=ignored"),
            Some(DeepLink::Help {
                slug: "getting-started".into(),
                heading: None,
            })
        );
        assert_eq!(
            parse_deep_link("bldesk-rune://"),
            Some(DeepLink::Home { account: None })
        );
    }

    #[test]
    fn rejects_invalid_schemes_ids_tabs_and_percent_escapes() {
        for bad in [
            "bldesk://server/123",
            "https://example.invalid/server/123",
            "bldesk-rune://unknown/123",
            "bldesk-rune://server/abc",
            "bldesk-rune://server/1234567890123",
            "bldesk-rune://tab/not-a-tab",
            "bldesk-rune://help/UPPER_BAD",
            "bldesk-rune://help/a/b",
            "bldesk-rune://server/%ZZ",
        ] {
            assert_eq!(parse_deep_link(bad), None, "expected rejection for {bad}");
        }
    }
}
