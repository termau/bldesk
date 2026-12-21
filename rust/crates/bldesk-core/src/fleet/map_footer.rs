//! What a Network Map server card's footer says so its two halves cannot collide.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FooterRole {
    Port,
    Address,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CardFooter {
    pub exposure: String,
    pub addresses: String,
}

/// Estimate width in pixels using the widest monospace fallback (Menlo, 0.602 em).
pub fn estimate_footer(text: &str, role: FooterRole) -> f64 {
    let per_char = match role {
        FooterRole::Port => 5.45,
        FooterRole::Address => 5.75,
    };
    text.chars().count() as f64 * per_char
}

const FOOTER_PAD: f64 = 12.0;
const FOOTER_GAP: f64 = 8.0;

pub fn card_footer(
    exposure: &str,
    public_ip: Option<&str>,
    private_ip: Option<&str>,
    width: f64,
) -> CardFooter {
    card_footer_with(exposure, public_ip, private_ip, width, estimate_footer)
}

pub fn card_footer_with<F>(
    exposure: &str,
    public_ip: Option<&str>,
    private_ip: Option<&str>,
    width: f64,
    measure: F,
) -> CardFooter
where
    F: Fn(&str, FooterRole) -> f64,
{
    let pub_addr = public_ip.unwrap_or("\u{2014}");
    let room = width - FOOTER_PAD * 2.0 - FOOTER_GAP;
    let both = match private_ip {
        Some(priv_addr) => format!("{pub_addr} \u{00b7} {priv_addr}"),
        None => pub_addr.to_string(),
    };
    let addresses =
        if measure(exposure, FooterRole::Port) + measure(&both, FooterRole::Address) <= room {
            both
        } else {
            pub_addr.to_string()
        };
    let left = room - measure(&addresses, FooterRole::Address);
    let mut label = exposure.to_string();
    while label.chars().count() > 1 && measure(&label, FooterRole::Port) > left {
        let chars: Vec<char> = label.chars().collect();
        if chars.last() == Some(&'\u{2026}') {
            let cut = chars.len().saturating_sub(2);
            label = chars[..cut].iter().collect::<String>() + "\u{2026}";
        } else {
            let cut = chars.len().saturating_sub(1);
            label = chars[..cut].iter().collect::<String>() + "\u{2026}";
        }
    }
    CardFooter {
        exposure: label,
        addresses,
    }
}
