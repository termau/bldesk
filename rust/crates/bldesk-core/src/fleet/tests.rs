use std::collections::BTreeMap;

use crate::firewall::rules::{FirewallRule, RuleAction, RuleProtocol};
use crate::fleet::*;

const PUBLIC: &str = "203.0.113.20";
const VPC: &str = "10.21.0.0/16";

fn fw_rule(
    action: RuleAction,
    protocol: RuleProtocol,
    ports: Option<&[&str]>,
    src: &[&str],
    dst: &[&str],
) -> FirewallRule {
    FirewallRule {
        action,
        protocol,
        source_addresses: src.iter().map(|s| (*s).to_string()).collect(),
        destination_addresses: dst.iter().map(|s| (*s).to_string()).collect(),
        destination_ports: ports.map(|p| p.iter().map(|s| (*s).to_string()).collect()),
        description: None,
    }
}

// ===========================================================================
// test-network-map.mjs
// ===========================================================================

#[test]
fn map_footer_fits_and_ellipsises() {
    let f = card_footer("22", Some("203.0.113.20"), Some("10.21.0.100"), NODE_W);
    assert_eq!(f.exposure, "22");
    assert_eq!(f.addresses, "203.0.113.20 \u{00b7} 10.21.0.100");

    let f2 = card_footer(
        "80 443 9090 +3",
        Some("203.0.113.20"),
        Some("10.21.0.100"),
        NODE_W,
    );
    assert_eq!(f2.addresses, "203.0.113.20");
    assert_eq!(f2.exposure, "80 443 9090 +3");

    let long = card_footer(
        "1024-65535 2000-3000 4000-5000 6000-7000",
        Some("203.0.113.20"),
        Some("10.21.0.100"),
        NODE_W,
    );
    assert!(long.exposure.ends_with('\u{2026}'));

    let narrow = card_footer_with(
        "none",
        Some("203.0.113.20"),
        Some("10.21.0.100"),
        NODE_W,
        |t, _| t.len() as f64 * 5.0,
    );
    assert_eq!(narrow.addresses, "203.0.113.20 \u{00b7} 10.21.0.100");

    // Layout determinism & geometry.
    let servers = vec![MapServer {
        id: 1,
        name: "web-1".to_string(),
        status: "active".to_string(),
        power: PowerState::On,
        region: "Sydney".to_string(),
        region_slug: "syd".to_string(),
        vpc_id: Some(10),
        public_ip: Some(PUBLIC.to_string()),
        private_ip: Some("10.21.0.10".to_string()),
        exposure: "22 80 443".to_string(),
        exposure_level: Some(crate::firewall::matrix::AuditLevel::Red),
        flags: vec![],
    }];
    let vpcs = vec![MapVpc {
        id: 10,
        name: "prod".to_string(),
        cidr: VPC.to_string(),
    }];
    let lbs = vec![MapLb {
        id: 2,
        name: "lb-1".to_string(),
        ip: "198.51.100.1".to_string(),
        status: "active".to_string(),
        protocols: vec!["HTTPS".to_string()],
        server_ids: vec![1],
        region: "Sydney".to_string(),
        vpc_id: Some(10),
    }];
    let layout = layout_topology(&servers, &vpcs, &lbs);
    assert_eq!(layout.groups.len(), 1);
    assert!(layout.node_by_id.contains_key("internet"));
    assert!(layout.node_by_id.contains_key("lb2"));
    assert!(layout.node_by_id.contains_key("s1"));
    assert!(layout.edges.iter().any(|e| e.on_demand));
    let fit = fit_transform(layout.width, layout.height, 1280.0, 840.0, 24.0);
    assert!(fit.k > 0.0 && fit.k <= 1.6);

    // Exposure helper re-export matches.
    let pub_list = vec![PUBLIC.to_string()];
    assert!(network_map::exposes(
        Some(&[
            fw_rule(
                RuleAction::Accept,
                RuleProtocol::Tcp,
                Some(&["20:30"]),
                &["0.0.0.0/0"],
                &["0.0.0.0/0"]
            ),
            fw_rule(
                RuleAction::Drop,
                RuleProtocol::All,
                None,
                &["0.0.0.0/0"],
                &["0.0.0.0/0"]
            )
        ]),
        22,
        Some(&pub_list)
    ));
}

// ===========================================================================
// test-threshold-alerts.mjs
// ===========================================================================

fn alert_fixture(
    alert_type: &str,
    name: &str,
    unit: &str,
    enabled: bool,
    value: f64,
    current: Option<f64>,
) -> ThresholdAlert {
    ThresholdAlert {
        alert_type: alert_type.to_string(),
        name: name.to_string(),
        unit: unit.to_string(),
        description: String::new(),
        enabled,
        value,
        current_value: current,
        last_raised: None,
        last_cleared: None,
    }
}

fn rules_fixture() -> Vec<ThresholdAlert> {
    vec![
        alert_fixture("cpu", "CPU Usage", "%", true, 80.0, Some(35.0)),
        alert_fixture(
            "storage-requests",
            "Disk I/O Requests",
            "requests/second",
            true,
            500.0,
            Some(100.0),
        ),
        alert_fixture(
            "network-outgoing",
            "Outgoing Network Traffic",
            "kilobytes/second",
            false,
            500.0,
            Some(100.0),
        ),
        alert_fixture(
            "memory-used",
            "Memory Consumption",
            "%",
            true,
            100.0,
            Some(40.0),
        ),
    ]
}

#[test]
fn threshold_alerts_formatting_and_exceeded_logic() {
    assert_eq!(format_alert_value(92.0, "%"), "92%");
    assert_eq!(
        format_alert_value(500.0, "requests/second"),
        "500 requests/second"
    );
    assert_eq!(format_alert_value(3.0, ""), "3");

    assert!(!is_alert_exceeded(&alert_fixture(
        "cpu",
        "CPU",
        "%",
        true,
        80.0,
        Some(79.0)
    )));
    assert!(is_alert_exceeded(&alert_fixture(
        "cpu",
        "CPU",
        "%",
        true,
        80.0,
        Some(80.0)
    )));
    assert!(!is_alert_exceeded(&alert_fixture(
        "cpu",
        "CPU",
        "%",
        false,
        80.0,
        Some(99.0)
    )));
    assert!(!is_alert_exceeded(&alert_fixture(
        "cpu", "CPU", "%", true, 0.0, None
    )));
    assert!(is_alert_exceeded(&alert_fixture(
        "cpu",
        "CPU",
        "%",
        true,
        0.0,
        Some(0.0)
    )));

    let raised = raised_alerts(&[
        alert_fixture("cpu", "CPU Usage", "%", true, 80.0, Some(92.0)),
        alert_fixture(
            "memory-used",
            "Memory Consumption",
            "%",
            true,
            100.0,
            Some(103.0),
        ),
    ]);
    assert_eq!(
        describe_raised_alert(&raised[0]),
        "CPU Usage 92% (alert at 80%)"
    );
    assert_eq!(
        describe_reached_alert(&raised[1]),
        "Memory Consumption has reached 103% (alert threshold is 100%)"
    );
    assert_eq!(alert_count_label(Some(&raised)), "2 alerts triggered");
    assert_eq!(alert_count_label(Some(&raised[..1])), "1 alert triggered");
    assert_eq!(alert_count_label(Some(&[])), "Alert triggered");
    assert_eq!(alert_count_label(None), "Alert triggered");
    assert_eq!(
        alert_summary(None),
        "BinaryLane reports a threshold alert on this server"
    );
    assert!(alert_summary(Some(&[])).contains("none of its enabled alerts is at its threshold"));
}

#[test]
fn threshold_alerts_limits_edits_and_refresh_safety() {
    assert_eq!(short_unit("requests/second"), "req/s");
    assert_eq!(short_unit("kilobytes/second"), "kB/s");
    assert_eq!(short_unit("widgets/day"), "widgets/day");
    assert_eq!(
        alert_value_limits("cpu", "%"),
        AlertValueLimits {
            min: 1,
            max: Some(100)
        }
    );
    assert_eq!(
        alert_value_limits("memory-used", "%"),
        AlertValueLimits { min: 1, max: None }
    );
    assert_eq!(
        describe_rule(true, 500.0, "requests/second"),
        "on at 500 req/s"
    );
    assert_eq!(describe_rule(false, 80.0, "%"), "off");

    let rules = rules_fixture();
    let mut edits = BTreeMap::new();
    edits = apply_alert_edit(
        &rules,
        &edits,
        "cpu",
        AlertEdit {
            enabled: Some(false),
            value: None,
        },
    );
    edits = apply_alert_edit(
        &rules,
        &edits,
        "cpu",
        AlertEdit {
            enabled: Some(true),
            value: None,
        },
    );
    assert!(edits.is_empty());

    edits = apply_alert_edit(
        &rules,
        &edits,
        "storage-requests",
        AlertEdit {
            enabled: None,
            value: Some(Some(700.0)),
        },
    );
    let mut refreshed = rules.clone();
    refreshed[0].enabled = false;
    let pending = pending_alert_changes(&refreshed, &edits);
    assert!(pending.invalid.is_empty());
    assert_eq!(pending.changes.len(), 1);
    assert_eq!(pending.changes[0].alert_type, "storage-requests");
    assert_eq!(pending.changes[0].request.value, Some(700.0));

    // Invalid values block only that rule.
    edits = apply_alert_edit(
        &rules,
        &edits,
        "cpu",
        AlertEdit {
            enabled: None,
            value: Some(Some(101.0)),
        },
    );
    let pending2 = pending_alert_changes(&rules, &edits);
    assert_eq!(pending2.invalid, vec!["cpu"]);
    assert_eq!(pending2.changes.len(), 1);
}

// ===========================================================================
// test-restart-actions.mjs & actionLabels & fleet helpers
// ===========================================================================

#[test]
fn restart_actions_and_unpublished_rescue_mode() {
    for t in [
        "change_network",
        "change_separate_private_network_interface",
        "change_vpc_ipv4",
    ] {
        assert!(restarts_server(Some(t)), "{t}");
    }
    for t in [
        "change_ipv6",
        "reboot",
        "power_cycle",
        "shutdown",
        "power_on",
        "resize",
        "",
    ] {
        assert!(!restarts_server(Some(t)), "{t}");
    }
    assert!(!restarts_server(None));
    assert!(RESTART_NOTE.contains("restarted"));
    assert!(RESTART_NOTE.contains("everything running on it stops and starts again"));
    assert!(RESTART_TOAST.contains("A running server is restarted"));

    assert!(is_unpublished_action("enable_rescue_mode"));
    assert!(!is_unpublished_action("reboot"));
    assert_eq!(
        unpublished_action_notes("enable_rescue_mode"),
        Some(vec![UNPUBLISHED_ACTION_NOTE])
    );
    assert_eq!(describe_action_type("change_vpc_ipv4"), "Change VPC IPv4");
    assert_eq!(describe_action_type(""), "Server action");
    assert!(power_action_summary("power_off").contains("pulling the plug"));
}

#[test]
fn power_state_status_heatmap_features_watch_and_distro() {
    let now = 1_700_000_000_000i64;
    assert_eq!(infer_from_sample(None, now), PowerState::Unknown);
    assert_eq!(effective_status("new", Some(PowerState::Off)), "new");
    assert_eq!(effective_status("archive", Some(PowerState::On)), "archive");
    assert_eq!(effective_status("active", Some(PowerState::Off)), "off");

    assert_eq!(describe_status(Some("archive")).hint, Some(ARCHIVE_HINT));
    assert!(describe_status(Some("new")).busy);
    assert_eq!(
        compare_servers_for_list(
            Some("active"),
            Some("web-2"),
            Some("active"),
            Some("web-10")
        ),
        std::cmp::Ordering::Less
    );
    assert_eq!(
        compare_servers_for_list(Some("new"), Some("z"), Some("active"), Some("a")),
        std::cmp::Ordering::Less
    );

    assert_eq!(heat_bucket(0.49), 0);
    assert_eq!(heat_bucket(0.5), 1);
    assert_eq!(heat_bucket(0.95), 4);
    assert_eq!(format_rate(5.4), "5.4 KB/s");
    assert_eq!(format_rate(2048.0), "2.0 MB/s");

    let avail = vec!["emulated-hyperv".to_string(), "cloud-init".to_string()];
    let win = visible_features(&avail, Some("Windows"));
    assert_eq!(win.len(), 1);
    let linux = visible_features(&avail, Some("Ubuntu"));
    assert_eq!(linux.len(), 2);
    let merged = merge_hidden_features(
        &["emulated-hyperv".to_string()],
        &["local-rtc".to_string(), "cloud-init".to_string()],
        &win,
    );
    assert_eq!(merged, vec!["emulated-hyperv", "local-rtc", "cloud-init"]);
    assert_eq!(
        format_machine_type("pc_i440fx_7point2point1"),
        "pc-i440fx-7.2.1"
    );

    assert_eq!(logo_key_for_distribution(Some("AlmaLinux")), "alma");
    assert_eq!(logo_key_for_distribution(Some("cPanel+WHM")), "cpanel");
    assert_eq!(logo_key_for_distribution(Some("Unknown")), "byo");

    let mut watch = FleetWatchState::new();
    let srv = FleetWatchServer {
        id: 1,
        name: "web-1".to_string(),
        status: "active".to_string(),
        api_status: "active".to_string(),
        power_known: true,
        primary_ip: Some(PUBLIC.to_string()),
    };
    let (_, ev1) = watch.observe(&FleetWatchInput {
        servers: std::slice::from_ref(&srv),
        is_fetched_after_mount: true,
        in_progress: 0,
        awaiting_answer_ids: &[],
        tracked_ids: &[],
        failed_invoices: 0,
        account_name: Some("Acme"),
        available_credit: Some(25.0),
        profile_id: Some("p1"),
    });
    assert!(ev1.is_empty());

    let (_, ev2) = watch.observe(&FleetWatchInput {
        servers: &[FleetWatchServer {
            status: "off".to_string(),
            ..srv
        }],
        is_fetched_after_mount: true,
        in_progress: 0,
        awaiting_answer_ids: &[99],
        tracked_ids: &[],
        failed_invoices: 1,
        account_name: Some("Acme"),
        available_credit: Some(15.0),
        profile_id: Some("p1"),
    });
    assert_eq!(ev2.len(), 4);
}
