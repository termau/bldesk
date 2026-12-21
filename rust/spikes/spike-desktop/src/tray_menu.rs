//! System tray builder matching BLDesk's `TrayManager::rebuild()` (`src/main/tray.ts`) over
//! Rune's Linux StatusNotifierItem + `com.canonical.dbusmenu` v3 backend (`dbus` feature).

use rune::{TrayIcon, TrayItem, TraySpec};

use crate::notifications::{NotificationKind, SPIKE_APP_ID, TraySettings};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FleetServer {
    pub id: u64,
    pub name: String,
    pub status: &'static str, // "active" | "off" | "other"
    pub ip: Option<String>,
    pub region: &'static str,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FleetSummary {
    pub account_name: String,
    pub running: usize,
    pub off: usize,
    pub other: usize,
    pub in_progress: usize,
    pub awaiting_answer: usize,
    pub failed_invoices: usize,
    pub servers: Vec<FleetServer>,
}

impl FleetSummary {
    /// Realistic fake fixture data (no real IPs, tokens, or prices).
    pub fn sample() -> Self {
        let servers = vec![
            FleetServer {
                id: 101,
                name: "web-01".into(),
                status: "active",
                ip: Some("203.0.113.10".into()),
                region: "syd",
            },
            FleetServer {
                id: 102,
                name: "api-01".into(),
                status: "active",
                ip: Some("203.0.113.20".into()),
                region: "mel",
            },
            FleetServer {
                id: 103,
                name: "batch-dev".into(),
                status: "off",
                ip: Some("203.0.113.30".into()),
                region: "bne",
            },
            FleetServer {
                id: 104,
                name: "edge-per".into(),
                status: "active",
                ip: Some("203.0.113.40".into()),
                region: "per",
            },
            FleetServer {
                id: 105,
                name: "db-standby".into(),
                status: "other",
                ip: None,
                region: "syd",
            },
        ];
        Self {
            account_name: "Demo Sandbox".into(),
            running: 3,
            off: 1,
            other: 1,
            in_progress: 1,
            awaiting_answer: 0,
            failed_invoices: 0,
            servers,
        }
    }

    pub fn tooltip(&self) -> String {
        let mut parts = vec![format!("{} running", self.running)];
        if self.off > 0 {
            parts.push(format!("{} off", self.off));
        }
        if self.other > 0 {
            parts.push(format!("{} other", self.other));
        }
        if self.in_progress > 0 {
            parts.push(format!("{} in progress", self.in_progress));
        }
        if self.awaiting_answer > 0 {
            parts.push(format!("{} awaiting your answer", self.awaiting_answer));
        }
        if self.failed_invoices > 0 {
            let plural = if self.failed_invoices == 1 { "" } else { "s" };
            parts.push(format!("{} failed payment{plural}", self.failed_invoices));
        }
        format!("BLDesk Spike — {}", parts.join(", "))
    }

    pub fn sorted_servers(&self) -> Vec<&FleetServer> {
        let mut sorted: Vec<&FleetServer> = self.servers.iter().collect();
        sorted.sort_by(|a, b| {
            if a.status == b.status {
                a.name.cmp(&b.name)
            } else if a.status == "active" {
                std::cmp::Ordering::Less
            } else if b.status == "active" {
                std::cmp::Ordering::Greater
            } else {
                a.name.cmp(&b.name)
            }
        });
        sorted
    }
}

/// Generates a crisp 32x32 RGBA tray icon with a rounded square badge and status dot.
pub fn make_tray_icon(alert: bool) -> TrayIcon {
    const SIDE: u32 = 32;
    let mut rgba = vec![0u8; (SIDE * SIDE * 4) as usize];
    let bg = if alert {
        [220u8, 76, 76, 255]
    } else {
        [45u8, 127, 249, 255]
    };
    let fg = [255u8, 255, 255, 255];

    for y in 0..SIDE {
        for x in 0..SIDE {
            let idx = ((y * SIDE + x) * 4) as usize;
            let in_pad = (3..SIDE - 3).contains(&x) && (3..SIDE - 3).contains(&y);
            // Cut corners for a rounded square.
            let corner = !(6..SIDE - 6).contains(&x) && !(6..SIDE - 6).contains(&y);
            if in_pad && !corner {
                // Simple stylized "B" / status bar inside the badge.
                let bar1 = (10..22).contains(&x) && (10..13).contains(&y);
                let bar2 = (10..19).contains(&x) && (15..18).contains(&y);
                let bar3 = (10..22).contains(&x) && (20..23).contains(&y);
                let px = if bar1 || bar2 || bar3 { fg } else { bg };
                rgba[idx..idx + 4].copy_from_slice(&px);
            }
        }
    }
    TrayIcon::rgba(SIDE, SIDE, rgba)
}

/// Builds the full BLDesk-parity `Vec<TrayItem>` menu exported via `com.canonical.dbusmenu`.
pub fn build_tray_menu(summary: &FleetSummary, settings: &TraySettings) -> Vec<TrayItem> {
    let mut items = Vec::new();
    items.push(TrayItem::Action {
        id: "header-account".into(),
        label: format!("BLDesk Spike — {}", summary.account_name),
        enabled: false,
    });
    let other_part = if summary.other > 0 {
        format!(" · ◌ {} other", summary.other)
    } else {
        String::new()
    };
    items.push(TrayItem::Action {
        id: "header-counts".into(),
        label: format!(
            "● {} running · ○ {} off{other_part}",
            summary.running, summary.off
        ),
        enabled: false,
    });
    if summary.in_progress > 0 {
        let s = if summary.in_progress == 1 { "" } else { "s" };
        items.push(TrayItem::Action {
            id: "header-progress".into(),
            label: format!("↻ {} action{s} in progress", summary.in_progress),
            enabled: false,
        });
    }
    if summary.failed_invoices > 0 {
        let s = if summary.failed_invoices == 1 {
            ""
        } else {
            "s"
        };
        items.push(TrayItem::Action {
            id: "open-billing".into(),
            label: format!("⚠ {} invoice payment{s} failed…", summary.failed_invoices),
            enabled: true,
        });
    }

    items.push(TrayItem::Separator);
    items.push(TrayItem::Action {
        id: "open-dashboard".into(),
        label: "Open Dashboard".into(),
        enabled: true,
    });

    if !summary.servers.is_empty() {
        let server_items = summary
            .sorted_servers()
            .into_iter()
            .map(|srv| {
                let dot = match srv.status {
                    "active" => "●",
                    "off" => "○",
                    _ => "◌",
                };
                let copy_label = match &srv.ip {
                    Some(ip) => format!("Copy IP  {ip}"),
                    None => "Copy IP".into(),
                };
                TrayItem::Submenu {
                    label: format!("{dot} {}", srv.name),
                    enabled: true,
                    items: vec![
                        TrayItem::Action {
                            id: format!("server-open:{}", srv.id),
                            label: "Open in BLDesk".into(),
                            enabled: true,
                        },
                        TrayItem::Action {
                            id: format!("server-copy-ip:{}", srv.id),
                            label: copy_label,
                            enabled: srv.ip.is_some(),
                        },
                        TrayItem::Action {
                            id: format!("server-ssh:{}", srv.id),
                            label: "SSH as root".into(),
                            enabled: srv.status == "active",
                        },
                    ],
                }
            })
            .collect();
        items.push(TrayItem::Submenu {
            label: "Servers".into(),
            enabled: true,
            items: server_items,
        });
    }

    items.push(TrayItem::Separator);

    let mut settings_items = vec![
        TrayItem::Check {
            id: "toggle-close-to-tray".into(),
            label: "Keep running in tray when window is closed".into(),
            enabled: true,
            checked: settings.close_to_tray,
        },
        TrayItem::Separator,
        TrayItem::Check {
            id: "toggle-notifications".into(),
            label: "Show notifications".into(),
            enabled: true,
            checked: settings.notifications_enabled,
        },
    ];
    for kind in NotificationKind::ALL {
        settings_items.push(TrayItem::Check {
            id: kind.id().into(),
            label: kind.label().into(),
            enabled: settings.notifications_enabled,
            checked: settings.kind_enabled(kind),
        });
    }
    settings_items.push(TrayItem::Separator);
    settings_items.push(TrayItem::Action {
        id: "open-settings".into(),
        label: "All settings…".into(),
        enabled: true,
    });

    items.push(TrayItem::Submenu {
        label: "Settings".into(),
        enabled: true,
        items: settings_items,
    });

    items.push(TrayItem::Action {
        id: "check-updates".into(),
        label: "Check for updates (dev)".into(),
        enabled: false,
    });
    items.push(TrayItem::Separator);
    items.push(TrayItem::Action {
        id: "quit".into(),
        label: "Quit BLDesk Spike".into(),
        enabled: true,
    });
    items
}

pub fn build_tray_spec(summary: &FleetSummary, settings: &TraySettings) -> TraySpec {
    let alert = summary.awaiting_answer > 0 || summary.failed_invoices > 0;
    TraySpec::new(SPIKE_APP_ID, "BLDesk Spike", make_tray_icon(alert))
        .tooltip(summary.tooltip())
        .menu(build_tray_menu(summary, settings))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tray_menu_sorts_running_servers_first_and_disables_ssh_when_off() {
        let summary = FleetSummary::sample();
        let settings = TraySettings::default();
        let menu = build_tray_menu(&summary, &settings);

        let servers = menu.iter().find_map(|item| match item {
            TrayItem::Submenu { label, items, .. } if label == "Servers" => Some(items),
            _ => None,
        });
        let servers = servers.expect("Servers submenu present");
        assert_eq!(servers.len(), 5);

        let labels: Vec<&str> = servers
            .iter()
            .filter_map(|i| match i {
                TrayItem::Submenu { label, .. } => Some(label.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(labels[0], "● api-01");
        assert_eq!(labels[1], "● edge-per");
        assert_eq!(labels[2], "● web-01");

        // Off server has SSH disabled.
        let batch_items = servers
            .iter()
            .find_map(|i| match i {
                TrayItem::Submenu { label, items, .. } if label.contains("batch-dev") => {
                    Some(items)
                }
                _ => None,
            })
            .unwrap();
        let ssh_enabled = batch_items.iter().find_map(|i| match i {
            TrayItem::Action { id, enabled, .. } if id == "server-ssh:103" => Some(*enabled),
            _ => None,
        });
        assert_eq!(ssh_enabled, Some(false));
    }

    #[test]
    fn tooltip_reflects_counts() {
        let mut summary = FleetSummary::sample();
        summary.failed_invoices = 1;
        assert_eq!(
            summary.tooltip(),
            "BLDesk Spike — 3 running, 1 off, 1 other, 1 in progress, 1 failed payment"
        );
    }

    #[test]
    fn icon_dimensions_are_valid_rgba() {
        let icon = make_tray_icon(false);
        assert_eq!(icon.width, 32);
        assert_eq!(icon.height, 32);
        assert_eq!(icon.rgba.len(), 32 * 32 * 4);
    }
}
