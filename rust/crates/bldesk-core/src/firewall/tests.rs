use std::collections::BTreeSet;

use serde_json::{Value, json};

use crate::firewall::*;

fn fw_rule(
    action: RuleAction,
    protocol: RuleProtocol,
    ports: Option<&[&str]>,
    src: &[&str],
    dst: &[&str],
    desc: Option<&str>,
) -> FirewallRule {
    FirewallRule {
        action,
        protocol,
        source_addresses: src.iter().map(|s| (*s).to_string()).collect(),
        destination_addresses: dst.iter().map(|s| (*s).to_string()).collect(),
        destination_ports: ports.map(|p| p.iter().map(|s| (*s).to_string()).collect()),
        description: desc.map(ToOwned::to_owned),
    }
}

fn any_rule(action: RuleAction, protocol: RuleProtocol, ports: Option<&[&str]>) -> FirewallRule {
    fw_rule(
        action,
        protocol,
        ports,
        &["0.0.0.0/0"],
        &["0.0.0.0/0"],
        None,
    )
}

fn read(v: Value, saved: usize, kept: &[FirewallRule]) -> Result<Vec<FirewallRule>, String> {
    read_imported_rules(&v, saved, kept)
}

fn empty_kept() -> &'static [FirewallRule] {
    &[]
}

// ===========================================================================
// test-firewall-rules.mjs
// ===========================================================================

#[test]
fn rules_count_is_singular_for_one() {
    assert_eq!(rule_count(0), "0 rules");
    assert_eq!(rule_count(1), "1 rule");
    assert_eq!(rule_count(2), "2 rules");
}

#[test]
fn rules_written_with_destination_and_existing_left_alone() {
    let bare = RuleDraft {
        action: RuleAction::Accept,
        protocol: RuleProtocol::Tcp,
        source_addresses: vec!["192.0.2.1/32".to_string()],
        destination_addresses: None,
        destination_ports: Some(vec!["22".to_string()]),
        description: None,
    };
    assert_eq!(
        to_rule_request(&bare).destination_addresses,
        vec![ANY_ADDRESS]
    );
    assert!(bare.destination_addresses.is_none());

    let mut empty = bare.clone();
    empty.destination_addresses = Some(vec![]);
    assert_eq!(
        to_rule_request(&empty).destination_addresses,
        vec![ANY_ADDRESS]
    );

    let mut named = bare;
    named.destination_addresses = Some(vec!["203.0.113.7".to_string()]);
    assert_eq!(
        to_rule_request(&named).destination_addresses,
        vec!["203.0.113.7"]
    );
}

#[test]
fn rules_imported_list_checked_and_gets_destination() {
    let ok = read(
        json!([{"action":"accept","protocol":"tcp","source_addresses":["0.0.0.0/0"],"destination_ports":["22"],"description":"ssh","extra":"dropped"}]),
        0,
        empty_kept(),
    )
    .unwrap();
    assert_eq!(
        ok,
        vec![fw_rule(
            RuleAction::Accept,
            RuleProtocol::Tcp,
            Some(&["22"]),
            &["0.0.0.0/0"],
            &[ANY_ADDRESS],
            Some("ssh"),
        )]
    );
    assert_eq!(
        read(json!([]), 0, empty_kept()).unwrap(),
        Vec::<FirewallRule>::new()
    );

    assert!(
        read(json!({}), 0, empty_kept())
            .unwrap_err()
            .contains("JSON array")
    );
    assert!(
        read(json!([1]), 0, empty_kept())
            .unwrap_err()
            .starts_with("Rule 1 is not a rule object")
    );
    assert!(read(
        json!([
            {"action":"accept","protocol":"tcp","source_addresses":["0.0.0.0/0"],"destination_ports":["22"]},
            {"action":"allow","protocol":"tcp","source_addresses":["0.0.0.0/0"]}
        ]),
        0,
        empty_kept()
    )
    .unwrap_err()
    .starts_with("Rule 2: \"action\""));
    assert!(
        read(
            json!([{"action":"accept","protocol":"gre","source_addresses":["0.0.0.0/0"]}]),
            0,
            empty_kept()
        )
        .unwrap_err()
        .contains("\"protocol\"")
    );
    assert!(
        read(
            json!([{"action":"accept","protocol":"tcp"}]),
            0,
            empty_kept()
        )
        .unwrap_err()
        .contains("\"source_addresses\"")
    );
    assert!(
        read(
            json!([{"action":"accept","protocol":"tcp","source_addresses":[]}]),
            0,
            empty_kept()
        )
        .unwrap_err()
        .contains("\"source_addresses\"")
    );
    assert!(read(json!([{"action":"accept","protocol":"tcp","source_addresses":["0.0.0.0/0"],"destination_ports":[22]}]), 0, empty_kept())
        .unwrap_err()
        .contains("\"destination_ports\""));
    assert!(read(json!([{"action":"accept","protocol":"tcp","source_addresses":["0.0.0.0/0"],"destination_addresses":"x"}]), 0, empty_kept())
        .unwrap_err()
        .contains("\"destination_addresses\""));
}

#[test]
fn rules_addresses_are_ipv4_or_range() {
    for ok in ["0.0.0.0/0", "192.0.2.1", "203.0.113.0/24", "10.0.0.1/32"] {
        assert!(is_ipv4_or_range(ok), "{ok}");
    }
    for bad in [
        "",
        "::/0",
        "2001:db8::/32",
        "256.0.0.1",
        "10.0.0.0/33",
        "10.0.0",
        "any",
        "10.0.0.1/",
    ] {
        assert!(!is_ipv4_or_range(bad), "{bad}");
    }
}

#[test]
fn rules_imported_bad_address_or_long_description_named() {
    assert!(read(
        json!([{"action":"accept","protocol":"tcp","source_addresses":["::/0"],"destination_ports":["22"]}]),
        0,
        empty_kept()
    )
    .unwrap_err()
    .starts_with("Rule 1: \"source_addresses\" must be IPv4"));
    assert!(read(
        json!([{"action":"accept","protocol":"tcp","source_addresses":[""],"destination_ports":["22"]}]),
        0,
        empty_kept()
    )
    .unwrap_err()
    .contains("\"source_addresses\""));
    assert!(read(
        json!([{"action":"accept","protocol":"tcp","source_addresses":["0.0.0.0/0"],"destination_addresses":["fe80::1"],"destination_ports":["22"]}]),
        0,
        empty_kept()
    )
    .unwrap_err()
    .contains("\"destination_addresses\""));
    assert!(read(
        json!([{"action":"accept","protocol":"tcp","source_addresses":["0.0.0.0/0"],"destination_ports":[" "]}]),
        0,
        empty_kept()
    )
    .unwrap_err()
    .contains("\"destination_ports\""));
    let long = "x".repeat(251);
    assert!(read(
        json!([{"action":"accept","protocol":"tcp","source_addresses":["0.0.0.0/0"],"destination_ports":["22"],"description":long}]),
        0,
        empty_kept()
    )
    .unwrap_err()
    .contains("251 characters"));
    let max_ok = "x".repeat(250);
    assert!(read(
        json!([{"action":"accept","protocol":"tcp","source_addresses":["0.0.0.0/0"],"destination_ports":["22"],"description":max_ok}]),
        0,
        empty_kept()
    )
    .is_ok());
}

#[test]
fn rules_swallows_logic() {
    let drop_all = any_rule(RuleAction::Drop, RuleProtocol::All, None);
    let ssh = any_rule(RuleAction::Accept, RuleProtocol::Tcp, Some(&["22"]));
    assert!(swallows(&drop_all, &ssh));
    assert!(!swallows(
        &any_rule(RuleAction::Accept, RuleProtocol::All, None),
        &ssh
    ));
    assert!(!swallows(
        &any_rule(RuleAction::Drop, RuleProtocol::Icmp, None),
        &ssh
    ));
    assert!(!swallows(
        &any_rule(RuleAction::Drop, RuleProtocol::Tcp, Some(&["23"])),
        &ssh
    ));
    assert!(swallows(
        &any_rule(RuleAction::Drop, RuleProtocol::Tcp, Some(&["22", "23"])),
        &ssh
    ));
    assert!(!swallows(
        &fw_rule(
            RuleAction::Drop,
            RuleProtocol::All,
            None,
            &["203.0.113.5/32"],
            &["0.0.0.0/0"],
            None
        ),
        &ssh
    ));
    assert!(swallows(
        &drop_all,
        &fw_rule(
            RuleAction::Accept,
            RuleProtocol::Tcp,
            Some(&["22"]),
            &["192.0.2.1/32"],
            &["0.0.0.0/0"],
            None
        )
    ));
}

#[test]
fn rules_insert_before_first_swallowing_drop() {
    let web = any_rule(RuleAction::Accept, RuleProtocol::Tcp, Some(&["443"]));
    let ssh = any_rule(RuleAction::Accept, RuleProtocol::Tcp, Some(&["22"]));
    let drop_all = any_rule(RuleAction::Drop, RuleProtocol::All, None);
    assert_eq!(
        insert_rule(std::slice::from_ref(&web), drop_all.clone()),
        vec![web.clone(), drop_all.clone()]
    );
    assert_eq!(
        insert_rule(&[web.clone(), drop_all.clone()], ssh.clone()),
        vec![web.clone(), ssh.clone(), drop_all.clone()]
    );
    let block = any_rule(RuleAction::Drop, RuleProtocol::Tcp, Some(&["23"]));
    assert_eq!(
        insert_rule(&[web.clone(), drop_all.clone()], block.clone()),
        vec![web.clone(), block, drop_all.clone()]
    );
    assert_eq!(
        insert_rule(std::slice::from_ref(&web), ssh.clone()),
        vec![web.clone(), ssh.clone()]
    );
    assert_eq!(insert_rule(&[], drop_all.clone()), vec![drop_all.clone()]);
    let block_ip = fw_rule(
        RuleAction::Drop,
        RuleProtocol::All,
        None,
        &["203.0.113.5/32"],
        &["0.0.0.0/0"],
        None,
    );
    assert_eq!(
        insert_rule(std::slice::from_ref(&block_ip), ssh.clone()),
        vec![block_ip.clone(), ssh.clone()]
    );
    assert_eq!(
        insert_rule(&[block_ip.clone(), drop_all.clone()], ssh.clone()),
        vec![block_ip, ssh.clone(), drop_all]
    );
    let drop_icmp = any_rule(RuleAction::Drop, RuleProtocol::Icmp, None);
    assert_eq!(
        insert_rule(&[web.clone(), drop_icmp.clone()], ssh.clone()),
        vec![web, drop_icmp, ssh]
    );
}

#[test]
fn rules_template_validation_and_ipv6_stripping() {
    let ok = read_template_rules(&json!([
        {"action":"accept","protocol":"tcp","destination_ports":["{{port}}"],"source_addresses":["{{admin_cidr}}"]}
    ]))
    .unwrap();
    assert_eq!(
        ok,
        vec![TemplateRule {
            action: RuleAction::Accept,
            protocol: RuleProtocol::Tcp,
            source_addresses: vec!["{{admin_cidr}}".to_string()],
            destination_addresses: vec![],
            destination_ports: Some(vec!["{{port}}".to_string()]),
            description: None,
        }]
    );
    assert_eq!(read_template_rules(&json!([])).unwrap().len(), 0);
    assert!(
        read_template_rules(&json!("x"))
            .unwrap_err()
            .contains("must be a list")
    );
    assert!(
        read_template_rules(&json!([null]))
            .unwrap_err()
            .starts_with("Firewall rule 1 is not a rule")
    );
    assert!(
        read_template_rules(&json!([{"action":"accept","protocol":"tcp"}]))
            .unwrap_err()
            .starts_with("Firewall rule 1: source_addresses")
    );
    assert!(
        read_template_rules(&json!([
            {"action":"accept","protocol":"tcp","source_addresses":[],"destination_ports":["22"]},
            {"action":"allow","protocol":"tcp","source_addresses":[]}
        ]))
        .unwrap_err()
        .starts_with("Firewall rule 2: action")
    );
    assert!(
        read_template_rules(&json!([{"action":"accept","protocol":"gre","source_addresses":[]}]))
            .unwrap_err()
            .contains("protocol")
    );
    assert!(read_template_rules(&json!([{"action":"accept","protocol":"tcp","source_addresses":[],"destination_ports":[22]}]))
        .unwrap_err()
        .contains("destination_ports"));

    assert!(is_ipv6("::/0"));
    assert!(is_ipv6("2001:db8::1"));
    assert!(!is_ipv6("0.0.0.0/0"));
    assert!(!is_ipv6("{{admin_cidr}}"));
    let both = TemplateRule {
        action: RuleAction::Accept,
        protocol: RuleProtocol::Tcp,
        source_addresses: vec!["0.0.0.0/0".to_string(), "::/0".to_string()],
        destination_addresses: vec!["0.0.0.0/0".to_string(), "::/0".to_string()],
        destination_ports: None,
        description: None,
    };
    let stripped = without_ipv6(&both).unwrap();
    assert_eq!(stripped.source_addresses, vec!["0.0.0.0/0"]);
    assert_eq!(stripped.destination_addresses, vec!["0.0.0.0/0"]);
    let mut only_v6_src = both.clone();
    only_v6_src.source_addresses = vec!["::/0".to_string()];
    assert!(without_ipv6(&only_v6_src).is_none());
    let mut only_v6_dst = both;
    only_v6_dst.destination_addresses = vec!["::/0".to_string()];
    assert_eq!(
        without_ipv6(&only_v6_dst).unwrap().destination_addresses,
        Vec::<String>::new()
    );
    let v4 = TemplateRule {
        action: RuleAction::Drop,
        protocol: RuleProtocol::All,
        source_addresses: vec!["203.0.113.5/32".to_string()],
        destination_addresses: vec![],
        destination_ports: None,
        description: None,
    };
    assert_eq!(without_ipv6(&v4).unwrap(), v4);
}

// ===========================================================================
// test-firewall-mpanel.mjs
// ===========================================================================

fn mp(src: &str, dst: &str, port: &str, action: &str, desc: &str, proto: &str) -> Value {
    json!({
        "sourceaddr": src,
        "destaddr": dst,
        "destport": port,
        "action": action,
        "description": desc,
        "protocol": proto,
    })
}

fn sample_mpanel() -> Value {
    json!([
        mp(
            "0.0.0.0/0",
            "224.0.0.0/4",
            "",
            "DROP",
            "Multicast and broadcast traffic",
            "ALL"
        ),
        mp(
            "192.0.2.10",
            "203.0.113.17",
            "22,80",
            "ACCEPT",
            "datacenter",
            "ALL"
        ),
        mp(
            "0.0.0.0/0",
            "203.0.113.17",
            "",
            "DROP",
            "block everything else",
            "ALL"
        ),
    ])
}

fn sample_rules() -> Vec<FirewallRule> {
    vec![
        fw_rule(
            RuleAction::Drop,
            RuleProtocol::All,
            None,
            &["0.0.0.0/0"],
            &["224.0.0.0/4"],
            Some("Multicast and broadcast traffic"),
        ),
        fw_rule(
            RuleAction::Accept,
            RuleProtocol::All,
            Some(&["22", "80"]),
            &["192.0.2.10"],
            &["203.0.113.17"],
            Some("datacenter"),
        ),
        fw_rule(
            RuleAction::Drop,
            RuleProtocol::All,
            None,
            &["0.0.0.0/0"],
            &["203.0.113.17"],
            Some("block everything else"),
        ),
    ]
}

#[test]
fn mpanel_text_imports_as_api_rules() {
    let r = read(sample_mpanel(), 0, empty_kept()).unwrap();
    assert_eq!(r, sample_rules());
}

#[test]
fn mpanel_passed_through_destination_kept_only_for_existing_exact_rules() {
    let masked = PASSED_THROUGH_DESTINATION;
    let as_pasted = json!([
        mp(
            "0.0.0.0/0",
            &format!("224.0.0.0/4,{masked}"),
            "",
            "DROP",
            "Multicast and broadcast traffic",
            "ALL"
        ),
        mp(
            "192.0.2.10",
            "203.0.113.17",
            "22,80",
            "ACCEPT",
            "datacenter",
            "ALL"
        ),
        mp(
            "0.0.0.0/0",
            "203.0.113.17",
            "",
            "DROP",
            "block everything else",
            "ALL"
        ),
    ]);
    let mut as_pasted_rules = sample_rules();
    as_pasted_rules[0].destination_addresses = vec!["224.0.0.0/4".to_string(), masked.to_string()];

    let r = read(as_pasted.clone(), 0, &as_pasted_rules).unwrap();
    assert_eq!(r, as_pasted_rules);
    assert_eq!(r[0].destination_addresses, vec!["224.0.0.0/4", masked]);

    // Refused when not in kept rules.
    let expected = format!(
        "Rule 1: \"destaddr\" has {masked}, which BLDesk keeps only in a rule this server already has, as it is, and does not add to a new or changed rule. Nothing was imported: remove that address from \"destaddr\" and import again."
    );
    assert_eq!(
        read(as_pasted.clone(), 0, empty_kept()).unwrap_err(),
        expected
    );
    assert_eq!(
        read(as_pasted.clone(), 0, &sample_rules()).unwrap_err(),
        expected
    );

    // One-for-one match: duplicate rejected when server has only one.
    let dup = json!([as_pasted[0].clone(), as_pasted[0].clone()]);
    assert!(
        read(dup.clone(), 0, &as_pasted_rules[..1])
            .unwrap_err()
            .starts_with("Rule 2: \"destaddr\" has 0.0.0.255/0.0.0.255")
    );
    assert_eq!(
        read(
            dup,
            0,
            &[as_pasted_rules[0].clone(), as_pasted_rules[0].clone()]
        )
        .unwrap()
        .len(),
        2
    );

    // Whitespace around description still matches.
    let spaced = json!([mp(
        "0.0.0.0/0",
        &format!("224.0.0.0/4,{masked}"),
        "",
        "DROP",
        " Multicast and broadcast traffic ",
        "ALL"
    )]);
    assert!(read(spaced, 0, &as_pasted_rules[..1]).is_ok());

    // Source address refused in both formats.
    let src_mp = json!([mp(masked, "203.0.113.17", "22", "ACCEPT", "", "ALL")]);
    assert_eq!(
        read(src_mp, 0, empty_kept()).unwrap_err(),
        format!(
            "Rule 1: \"sourceaddr\" has {masked}, which BLDesk accepts only as a destination address. Nothing was imported: remove that address from \"sourceaddr\" and import again."
        )
    );
    let src_api = json!([{"action":"accept","protocol":"all","source_addresses":[masked],"destination_addresses":["0.0.0.0/0"]}]);
    assert_eq!(
        read(src_api, 0, empty_kept()).unwrap_err(),
        format!(
            "Rule 1: \"source_addresses\" has {masked}, which BLDesk accepts only as a destination address. Nothing was imported: remove that address from \"source_addresses\" and import again."
        )
    );
}

#[test]
fn mpanel_netmasks_whole_cidr_vs_gap() {
    for (mask, bits) in [
        ("255.255.255.255", 32),
        ("255.255.255.254", 31),
        ("255.255.255.128", 25),
        ("255.255.255.0", 24),
        ("255.255.254.0", 23),
        ("255.255.0.0", 16),
        ("255.0.0.0", 8),
        ("240.0.0.0", 4),
        ("128.0.0.0", 1),
        ("0.0.0.0", 0),
    ] {
        assert_eq!(
            read_netmask(&format!("192.0.2.0/{mask}")),
            NetmaskKind::Cidr(format!("192.0.2.0/{bits}")),
            "{mask}"
        );
    }
    for mask in [
        "0.0.0.255",
        "255.0.255.0",
        "255.255.255.1",
        "128.0.0.1",
        "0.255.255.255",
        "255.255.0.255",
        "1.1.1.1",
    ] {
        assert_eq!(
            read_netmask(&format!("192.0.2.0/{mask}")),
            NetmaskKind::Gap,
            "{mask}"
        );
    }
    for other in [
        "192.0.2.0/24",
        "192.0.2.1",
        "0.0.0.0/0",
        "",
        "any",
        "192.0.2.0/255.255.255",
        "192.0.2.0/255.255.255.256",
        "2001:db8::/32",
    ] {
        assert_eq!(read_netmask(other), NetmaskKind::None, "{other}");
    }

    let r = read(
        json!([mp(
            "192.0.2.0/255.255.255.0",
            "198.51.100.0/255.255.255.128, 203.0.113.17",
            "22",
            "ACCEPT",
            "",
            "ALL"
        )]),
        0,
        empty_kept(),
    )
    .unwrap();
    assert_eq!(r[0].source_addresses, vec!["192.0.2.0/24"]);
    assert_eq!(
        r[0].destination_addresses,
        vec!["198.51.100.0/25", "203.0.113.17"]
    );

    let gap_err = read(
        json!([mp(
            "192.0.2.1",
            "198.51.100.0/255.0.255.0",
            "22",
            "ACCEPT",
            "",
            "ALL"
        )]),
        0,
        empty_kept(),
    )
    .unwrap_err();
    assert!(gap_err.starts_with("Rule 1: \"destaddr\" has 198.51.100.0/255.0.255.0, an address with a netmask that is not a whole CIDR range"));
    assert!(gap_err.ends_with("import again."));
}

#[test]
fn mpanel_mixed_formats_unknown_keys_and_cases() {
    let mixed = json!([
        {"sourceaddr":"192.0.2.10","destaddr":"203.0.113.17","destport":"22","action":"ACCEPT","description":"","protocol":"ALL","destination_ports":["22"]}
    ]);
    assert!(read(mixed, 0, empty_kept()).unwrap_err().starts_with(
        "Rule 1 has both \"sourceaddr\", which is mPanel's format, and \"destination_ports\""
    ));

    let two_mixed = json!([
        mp("192.0.2.10", "203.0.113.17", "22", "ACCEPT", "", "ALL"),
        {"action":"accept","protocol":"tcp","source_addresses":["0.0.0.0/0"],"destination_addresses":["0.0.0.0/0"]}
    ]);
    assert!(
        read(two_mixed, 0, empty_kept())
            .unwrap_err()
            .starts_with("Rule 2 has \"source_addresses\"")
    );

    let unknown = json!([
        {"sourceaddr":"192.0.2.10","destaddr":"203.0.113.17","destport":"22","action":"ACCEPT","description":"","protocol":"ALL","enabled":true}
    ]);
    assert!(
        read(unknown, 0, empty_kept())
            .unwrap_err()
            .starts_with("Rule 1 has \"enabled\", which BLDesk does not know.")
    );

    // Case insensitive action/protocol in mPanel format.
    for (act, proto) in [
        ("DROP", "ALL"),
        ("drop", "all"),
        ("Drop", "All"),
        ("Accept", "Icmp"),
    ] {
        assert!(
            read(
                json!([mp("192.0.2.10", "", "", act, "", proto)]),
                0,
                empty_kept()
            )
            .is_ok()
        );
    }
    // Upper case rejected in BLDesk format.
    assert!(
        read(
            json!([{"action":"DROP","protocol":"all","source_addresses":["0.0.0.0/0"]}]),
            0,
            empty_kept()
        )
        .unwrap_err()
        .contains("\"action\" must be \"accept\" or \"drop\"")
    );
}

#[test]
fn mpanel_export_and_round_trip() {
    let rules = vec![fw_rule(
        RuleAction::Accept,
        RuleProtocol::Tcp,
        Some(&["22", "1000:2000", "1000-2000"]),
        &["192.0.2.10", "192.0.2.11"],
        &["203.0.113.17"],
        Some("ssh"),
    )];
    let text = mpanel_text(&rules);
    assert_eq!(
        text,
        "[\n  {\n    \"sourceaddr\": \"192.0.2.10,192.0.2.11\",\n    \"destaddr\": \"203.0.113.17\",\n    \"destport\": \"22,1000:2000,1000-2000\",\n    \"action\": \"ACCEPT\",\n    \"description\": \"ssh\",\n    \"protocol\": \"TCP\"\n  }\n]"
    );
    assert_eq!(mpanel_text::<FirewallRule>(&[]), "[]");

    let sample = sample_rules();
    let exported = mpanel_text(&sample);
    let parsed: Value = serde_json::from_str(&exported).unwrap();
    let back = read(parsed, 0, &sample).unwrap();
    assert_eq!(back, sample);
    assert_eq!(mpanel_text(&back), exported);
}

#[test]
fn mpanel_limits_and_comma_splitting() {
    assert_eq!(split_mpanel_list(" 22 , 80,443 "), vec!["22", "80", "443"]);
    assert_eq!(split_mpanel_list(""), Vec::<String>::new());
    assert_eq!(split_mpanel_list("22,,80"), vec!["22", "", "80"]);
    assert!(
        read(
            json!([mp(
                "192.0.2.1",
                "203.0.113.1",
                "22,,80",
                "ACCEPT",
                "",
                "TCP"
            )]),
            0,
            empty_kept()
        )
        .unwrap_err()
        .contains("empty item")
    );
    assert!(
        read(
            json!([mp("", "203.0.113.1", "", "ACCEPT", "", "ALL")]),
            0,
            empty_kept()
        )
        .unwrap_err()
        .contains("\"sourceaddr\" must list at least one address")
    );
    assert_eq!(
        read(
            json!(vec![
                mp("192.0.2.1", "203.0.113.1", "", "ACCEPT", "", "ALL");
                100
            ]),
            0,
            empty_kept()
        )
        .unwrap()
        .len(),
        100
    );
    assert_eq!(
        read(
            json!(vec![
                mp("192.0.2.1", "203.0.113.1", "", "ACCEPT", "", "ALL");
                101
            ]),
            0,
            empty_kept()
        )
        .unwrap_err(),
        "The file has 101 rules. Firewall rules are limited to 100 per server."
    );
    assert_eq!(
        read(
            json!(vec![
                mp("192.0.2.1", "203.0.113.1", "", "ACCEPT", "", "ALL");
                110
            ]),
            110,
            empty_kept()
        )
        .unwrap()
        .len(),
        110
    );
    assert_eq!(
        read(
            json!(vec![
                mp("192.0.2.1", "203.0.113.1", "", "ACCEPT", "", "ALL");
                111
            ]),
            110,
            empty_kept()
        )
        .unwrap_err(),
        "The file has 111 rules. Firewall rules are limited to 100 per server. This server has 110, so its rules can be kept, edited or removed but not added to."
    );
}

// ===========================================================================
// test-firewall-draft.mjs
// ===========================================================================

fn draft_list() -> Vec<FirewallRule> {
    vec![
        fw_rule(
            RuleAction::Accept,
            RuleProtocol::Tcp,
            Some(&["22"]),
            &["0.0.0.0/0"],
            &["0.0.0.0/0"],
            Some("SSH"),
        ),
        fw_rule(
            RuleAction::Accept,
            RuleProtocol::Tcp,
            Some(&["80", "443"]),
            &["0.0.0.0/0"],
            &["0.0.0.0/0"],
            Some("Web"),
        ),
        fw_rule(
            RuleAction::Accept,
            RuleProtocol::Icmp,
            None,
            &["0.0.0.0/0"],
            &["0.0.0.0/0"],
            Some("Ping"),
        ),
        fw_rule(
            RuleAction::Drop,
            RuleProtocol::All,
            None,
            &["0.0.0.0/0"],
            &["0.0.0.0/0"],
            Some("Drop all"),
        ),
    ]
}

#[test]
fn draft_split_join_and_unchanged_rows() {
    assert_eq!(split_list("80\n443"), vec!["80", "443"]);
    assert_eq!(
        split_list(" 80, 443  8000:9000 \n\n"),
        vec!["80", "443", "8000:9000"]
    );
    assert_eq!(split_list(" , \n "), Vec::<String>::new());
    assert_eq!(
        join_list(Some(&[
            "203.0.113.1".to_string(),
            "203.0.113.2".to_string()
        ])),
        "203.0.113.1\n203.0.113.2"
    );
    assert_eq!(join_list(None), "");

    let rules = draft_list();
    let rows = draft_from_rules(&rules);
    assert_eq!(rows.len(), 4);
    assert!(!has_pending_changes(&rows));
    assert_eq!(rules_to_write(&rows), rules);
}

#[test]
fn draft_layout_only_not_edit_and_each_cell_is_edit() {
    let mut rows = draft_from_rules(&[fw_rule(
        RuleAction::Accept,
        RuleProtocol::Tcp,
        Some(&["80", "443"]),
        &["192.0.2.1", "192.0.2.2"],
        &["0.0.0.0/0"],
        Some("Web"),
    )]);
    rows[0].ports = "80, 443".to_string();
    rows[0].sources = "192.0.2.1\n\n192.0.2.2 ".to_string();
    rows[0].description = "  Web ".to_string();
    assert!(!is_edited(&rows[0]));
    assert!(!has_pending_changes(&rows));

    let base = draft_from_rules(&[fw_rule(
        RuleAction::Accept,
        RuleProtocol::Tcp,
        Some(&["22"]),
        &["0.0.0.0/0"],
        &["0.0.0.0/0"],
        Some("SSH"),
    )]);
    for i in 0..6 {
        let mut r = base[0].clone();
        match i {
            0 => r.action = RuleAction::Drop,
            1 => r.protocol = RuleProtocol::Udp,
            2 => r.sources = "192.0.2.1".to_string(),
            3 => r.destinations = "203.0.113.5".to_string(),
            4 => r.ports = "23".to_string(),
            _ => r.description = "Other".to_string(),
        }
        assert!(is_edited(&r), "case {i}");
    }
}

#[test]
fn draft_remove_reorder_and_move() {
    let mut rows = draft_from_rules(&draft_list());
    rows[1].removed = true;
    assert_eq!(
        pending_changes(&rows),
        PendingChanges {
            edited: 0,
            removed: 1,
            reordered: false
        }
    );
    rows[1].removed = false;
    assert!(!has_pending_changes(&rows));

    let moved = move_row(&rows, 3, 0);
    assert_eq!(
        moved.iter().map(|r| r.key).collect::<Vec<_>>(),
        vec![3, 0, 1, 2]
    );
    assert_eq!(describe_pending(pending_changes(&moved)), "order changed");
    assert_eq!(
        describe_pending(PendingChanges {
            edited: 2,
            removed: 1,
            reordered: true
        }),
        "2 rules edited, 1 removed, order changed"
    );
    assert_eq!(
        describe_pending(PendingChanges {
            edited: 1,
            removed: 0,
            reordered: false
        }),
        "1 rule edited"
    );
    let back = move_row(&moved, 0, 3);
    assert!(!has_pending_changes(&back));

    // Moving a removed row does not count as reordering kept rows.
    let mut rem = draft_from_rules(&draft_list());
    rem[3].removed = true;
    let rem_moved = move_row(&rem, 3, 0);
    assert_eq!(
        pending_changes(&rem_moved),
        PendingChanges {
            edited: 0,
            removed: 1,
            reordered: false
        }
    );
}

#[test]
fn draft_problems_shown_and_announced() {
    let mut rows = draft_from_rules(&draft_list());
    rows[0].sources = String::new();
    rows[0].destinations = " , ".to_string();
    let p = problems_of(&rows[0]);
    assert!(p.sources.unwrap().contains("0.0.0.0/0"));
    assert!(p.destinations.unwrap().contains("destination"));
    assert_eq!(rows_with_problems(&rows), 1);

    let mut tcp = draft_from_rules(&draft_list());
    tcp[0].ports = String::new();
    assert!(
        problems_of(&tcp[0])
            .ports
            .unwrap()
            .contains("required for TCP and UDP")
    );
    tcp[2].ports = "8".to_string();
    assert!(
        problems_of(&tcp[2])
            .ports
            .unwrap()
            .contains("ICMP rules have no ports")
    );
    tcp[2].ports = String::new();
    tcp[2].description = "x".repeat(251);
    assert!(
        problems_of(&tcp[2])
            .description
            .unwrap()
            .contains("251 characters")
    );

    // Untouched odd rule has no problems; removed rule has no problems.
    let mut odd = draft_from_rules(&[fw_rule(
        RuleAction::Accept,
        RuleProtocol::Tcp,
        Some(&["22"]),
        &["::/0"],
        &["0.0.0.0/0"],
        None,
    )]);
    assert!(problems_of(&odd[0]).is_empty());
    odd[0].description = "changed".to_string();
    assert!(problems_of(&odd[0]).sources.is_some());
    odd[0].removed = true;
    assert!(problems_of(&odd[0]).is_empty());

    // Hidden while typing.
    let mut typing = draft_from_rules(&[any_rule(
        RuleAction::Accept,
        RuleProtocol::Tcp,
        Some(&["22"]),
    )]);
    typing[0].sources = "10.0.".to_string();
    typing[0].ports = String::new();
    let tp = problems_of(&typing[0]);
    assert!(
        shown_problems(&tp, Some(RowField::Sources))
            .sources
            .is_none()
    );
    assert!(shown_problems(&tp, Some(RowField::Sources)).ports.is_some());
    assert!(problem_to_say(&typing, typing[0].key, RowField::Sources).is_some());
    typing[0].sources = "10.0.0.0/8".to_string();
    assert!(problem_to_say(&typing, typing[0].key, RowField::Sources).is_none());
}

#[test]
fn draft_drop_index_gap_edge_pull_and_scroll_speed() {
    let mids = [50.0, 150.0, 250.0, 350.0];
    assert_eq!(drop_index_at(900.0, &mids, 0), 3);
    assert_eq!(drop_index_at(-20.0, &mids, 3), 0);
    for from in 0..4 {
        assert_eq!(drop_index_at(mids[from], &mids, from), from);
    }
    assert_eq!(drop_index_at(300.0, &mids, 1), 2);
    assert_eq!(drop_index_at(100.0, &mids, 2), 1);
    assert_eq!(drop_index_at(10.0, &[], 0), 0);

    assert_eq!(drop_gap_at(0, 3), Some(0));
    assert_eq!(drop_gap_at(3, 0), Some(4));
    assert_eq!(drop_gap_at(1, 3), Some(1));
    assert_eq!(drop_gap_at(2, 0), Some(3));
    assert_eq!(drop_gap_at(2, 2), None);

    let (top, bottom) = (76.0, 787.0);
    let zone = edge_zone(bottom - top);
    assert!((72.0..=140.0).contains(&zone));
    assert_eq!(
        edge_pull(400.0, top, bottom),
        EdgePull { dir: 0, depth: 0.0 }
    );
    assert_eq!(edge_pull(bottom - zone + 1.0, top, bottom).dir, 1);
    assert_eq!(edge_pull(top + zone - 1.0, top, bottom).dir, -1);
    assert_eq!(edge_pull(bottom + 400.0, top, bottom).depth, 1.5);

    assert!((200.0..=300.0).contains(&edge_scroll_speed(0.0, 1.0)));
    assert!(edge_scroll_speed(2.0, 1.0) > 3.0 * edge_scroll_speed(0.0, 1.0));
    assert_eq!(edge_scroll_speed(60.0, 1.0), 6000.0);
    assert!(edge_scroll_speed(1.0, 1.0) > edge_scroll_speed(1.0, 0.5));
    assert_eq!(edge_scroll_speed(-3.0, 1.0), edge_scroll_speed(0.0, 1.0));

    let base = vec![fw_rule(
        RuleAction::Accept,
        RuleProtocol::Tcp,
        Some(&["22"]),
        &["0.0.0.0/0"],
        &["0.0.0.0/0"],
        Some("SSH"),
    )];
    let mut rows = draft_from_rules(&base);
    rows[0].description = "SSH ".to_string();
    assert!(draft_applies(&base, &rows, &base));
    let changed = vec![any_rule(RuleAction::Drop, RuleProtocol::Tcp, Some(&["22"]))];
    assert!(!draft_applies(&base, &rows, &changed));
    rows[0].description = "SSH updated".to_string();
    assert!(draft_applies(&base, &rows, &changed));
}

// ===========================================================================
// test-firewall-picks.mjs
// ===========================================================================

fn pick_net(ip: &str, t: &str) -> NetworkV4 {
    NetworkV4 {
        ip_address: ip.to_string(),
        network_type: t.to_string(),
    }
}

fn pick_srv(id: i64, name: &str, v4: Vec<NetworkV4>) -> PickServer {
    PickServer {
        id,
        name: name.to_string(),
        v4: Some(v4),
    }
}

#[test]
fn picks_address_order_and_with_choice() {
    let me = pick_srv(
        1,
        "web",
        vec![
            pick_net("198.51.100.10", "public"),
            pick_net("172.26.8.82", "private"),
        ],
    );
    let a = pick_srv(
        2,
        "alpha",
        vec![
            pick_net("198.51.100.20", "public"),
            pick_net("198.51.100.21", "public"),
            pick_net("172.26.8.20", "private"),
        ],
    );
    let b = pick_srv(
        3,
        "bravo",
        vec![
            pick_net("203.0.113.30", "public"),
            pick_net("10.240.0.30", "private"),
        ],
    );
    let c = pick_srv(4, "charlie", vec![pick_net("203.0.113.40", "public")]);
    let choices = address_choices_for(Some(&me), &[me.clone(), a, b, c]);
    let labels: Vec<&str> = choices.iter().map(|x| x.label.as_str()).collect();
    assert_eq!(
        labels,
        vec![
            "Any address",
            "My Other Addresses",
            "My Other Public Addresses",
            "My Other Private Addresses",
            "Server: alpha (198.51.100.20)",
            "Server: alpha (198.51.100.21)",
            "Server: alpha (172.26.8.20)",
            "Server: bravo (203.0.113.30)",
            "Server: bravo (10.240.0.30)",
            "Server: charlie (203.0.113.40)",
            "Server Public Addresses",
            "Server Private Addresses",
            "Server All Addresses",
            "Server Address: 198.51.100.10",
            "Server Address: 172.26.8.82",
        ]
    );

    assert_eq!(with_choice("", &["198.51.100.1"]), "198.51.100.1");
    assert_eq!(
        with_choice("203.0.113.9", &["198.51.100.1", "10.0.0.5"]),
        "203.0.113.9\n198.51.100.1\n10.0.0.5"
    );
    assert_eq!(
        with_choice("198.51.100.1\n203.0.113.9", &["203.0.113.9", "10.0.0.5"]),
        "198.51.100.1\n203.0.113.9\n10.0.0.5"
    );
    assert_eq!(
        with_choice("0.0.0.0/0", &["198.51.100.1"]),
        "0.0.0.0/0\n198.51.100.1"
    );
    assert_eq!(port_choices().len(), 9);
}

#[test]
fn picks_presets_drop_all_vs_accept() {
    let me = pick_srv(
        1,
        "web",
        vec![
            pick_net("198.51.100.20", "public"),
            pick_net("172.26.8.20", "private"),
        ],
    );
    let drop = preset_rule(PresetName::DropAll, Some(&me));
    assert_eq!(drop.destination, "0.0.0.0/0");
    assert_eq!(drop.action, RuleAction::Drop);
    assert_eq!(drop.protocol, RuleProtocol::All);

    let ssh = preset_rule(PresetName::Ssh, Some(&me));
    assert_eq!(ssh.destination, "198.51.100.20\n172.26.8.20");
    assert_eq!(ssh.ports, "22");
    assert_eq!(ssh.description, "Allow SSH");
    assert_eq!(preset_rule(PresetName::Ssh, None).destination, "0.0.0.0/0");
}

// ===========================================================================
// test-firewall-matrix.mjs & test-firewall-match.mjs
// ===========================================================================

const PUBLIC: &str = "203.0.113.20";
const PRIVATE: &str = "10.21.0.100";
const VPC: &str = "10.21.0.0/16";

fn audit_codes(rules: Option<&[FirewallRule]>, publics: Option<&[String]>) -> Vec<AuditCode> {
    audit_server(rules, &BTreeSet::new(), publics)
        .into_iter()
        .map(|f| f.code)
        .collect()
}

#[test]
fn matrix_ssh_rdp_db_flagged_and_vpc_destination_semantics() {
    let pub_list = vec![PUBLIC.to_string()];
    let rules = vec![
        any_rule(
            RuleAction::Accept,
            RuleProtocol::Tcp,
            Some(&["22", "3389", "5432"]),
        ),
        any_rule(RuleAction::Drop, RuleProtocol::All, None),
    ];
    let flags = audit_server(Some(&rules), &BTreeSet::new(), Some(&pub_list));
    assert_eq!(
        flags
            .iter()
            .map(|f| (f.code, f.level, f.text.as_str()))
            .collect::<Vec<_>>(),
        vec![
            (
                AuditCode::SshWorld,
                AuditLevel::Red,
                "SSH (22) open to the world"
            ),
            (
                AuditCode::AdminWorld,
                AuditLevel::Red,
                "RDP (3389) open to the world"
            ),
            (
                AuditCode::DbWorld,
                AuditLevel::Amber,
                "PostgreSQL (5432) open to the world"
            ),
        ]
    );
    assert_eq!(worst_level(&flags), Some(AuditLevel::Red));

    let allow_vpc = fw_rule(
        RuleAction::Accept,
        RuleProtocol::Tcp,
        None,
        &["0.0.0.0/0"],
        &[VPC],
        None,
    );
    let drop_all = any_rule(RuleAction::Drop, RuleProtocol::All, None);
    assert_eq!(
        audit_codes(
            Some(&[allow_vpc.clone(), drop_all.clone()]),
            Some(&pub_list)
        ),
        vec![]
    );
    assert!(!exposes(
        Some(&[allow_vpc.clone(), drop_all]),
        22,
        Some(&pub_list)
    ));
    // Without final drop, everything answers.
    assert!(exposes(Some(&[allow_vpc]), 22, Some(&pub_list)));
}

#[test]
fn matrix_world_ports_exposure_label_and_shadowed() {
    let pub_list = vec![PUBLIC.to_string()];
    let drop_all = any_rule(RuleAction::Drop, RuleProtocol::All, None);
    let web_ssh = any_rule(
        RuleAction::Accept,
        RuleProtocol::Tcp,
        Some(&["443", "80", "22"]),
    );
    assert_eq!(
        exposure_label(Some(&[web_ssh, drop_all.clone()]), Some(&pub_list)),
        "22 80 443"
    );
    assert_eq!(exposure_label::<FirewallRule>(None, Some(&pub_list)), "?");
    assert_eq!(
        exposure_label::<FirewallRule>(Some(&[]), Some(&pub_list)),
        "all"
    );
    assert_eq!(
        exposure_label(Some(std::slice::from_ref(&drop_all)), Some(&pub_list)),
        "none"
    );

    // Bare 0.0.0.0 is NOT any address.
    assert!(!is_world(Some(&["0.0.0.0".to_string()])));
    assert!(is_world(Some(&["0.0.0.0/0".to_string()])));
    assert!(!destination_applies(
        Some(&["0.0.0.0".to_string()]),
        Some(PUBLIC)
    ));

    // Range syntax and signature normalization.
    let sig = rule_signature(&any_rule(
        RuleAction::Accept,
        RuleProtocol::Tcp,
        Some(&["8000:9000", "443", "22", "80"]),
    ));
    assert_eq!(sig, "tcp 22,80,443,8000:9000 \u{2190} any");

    // Almost everything open.
    assert_eq!(
        exposure_label(
            Some(&[any_rule(
                RuleAction::Drop,
                RuleProtocol::All,
                Some(&["3389", "22"])
            )]),
            Some(&pub_list)
        ),
        "all but 22 3389"
    );
    assert_eq!(
        exposure_label(
            Some(&[any_rule(
                RuleAction::Drop,
                RuleProtocol::All,
                Some(&["0:1023"])
            )]),
            Some(&pub_list)
        ),
        "1024:65535"
    );
    // Shadowed rule.
    assert_eq!(
        audit_codes(
            Some(&[
                drop_all,
                any_rule(RuleAction::Accept, RuleProtocol::Tcp, Some(&["80"]))
            ]),
            Some(&pub_list)
        ),
        vec![AuditCode::Shadowed]
    );

    // Public addresses extraction excludes IPv6 and duplicates.
    let info = ServerNetworkInfo {
        v4: Some(vec![
            pick_net(PUBLIC, "public"),
            pick_net(PRIVATE, "private"),
        ]),
        failover_ips: vec![
            "203.0.113.30".to_string(),
            PUBLIC.to_string(),
            "2001:db8::5".to_string(),
        ],
    };
    assert_eq!(
        public_addresses_of(&info),
        Some(vec![PUBLIC.to_string(), "203.0.113.30".to_string()])
    );
}

#[test]
fn match_verdict_first_match_and_destination() {
    assert_eq!(
        explain_unreachable_port::<FirewallRule>(None, 22, Some(PUBLIC)),
        FirewallVerdict::Unknown
    );
    assert_eq!(
        explain_unreachable_port::<FirewallRule>(Some(&[]), 22, Some(PUBLIC)),
        FirewallVerdict::NoRules
    );

    let drop_vpc = fw_rule(
        RuleAction::Drop,
        RuleProtocol::Tcp,
        Some(&["22"]),
        &["0.0.0.0/0"],
        &[VPC],
        None,
    );
    let drop_pub = fw_rule(
        RuleAction::Drop,
        RuleProtocol::Tcp,
        Some(&["22"]),
        &["0.0.0.0/0"],
        &[PUBLIC],
        None,
    );
    assert_eq!(
        explain_unreachable_port(Some(std::slice::from_ref(&drop_vpc)), 22, Some(PUBLIC)),
        FirewallVerdict::NoMatchingRule
    );
    assert!(matches!(
        explain_unreachable_port(Some(std::slice::from_ref(&drop_vpc)), 22, Some(PRIVATE)),
        FirewallVerdict::Blocked { index: 0, .. }
    ));
    assert!(matches!(
        explain_unreachable_port(
            Some(&[drop_vpc.clone(), drop_pub.clone()]),
            22,
            Some(PUBLIC)
        ),
        FirewallVerdict::Blocked { index: 1, .. }
    ));

    // Source-scoped accept does NOT shadow later drop.
    let office = fw_rule(
        RuleAction::Accept,
        RuleProtocol::Tcp,
        Some(&["22"]),
        &["198.51.100.7"],
        &["0.0.0.0/0"],
        None,
    );
    let drop22 = any_rule(RuleAction::Drop, RuleProtocol::Tcp, Some(&["22"]));
    assert!(matches!(
        explain_unreachable_port(Some(&[office, drop22.clone()]), 22, Some(PUBLIC)),
        FirewallVerdict::Blocked { index: 1, .. }
    ));

    // Accept from bare 0.0.0.0 does NOT shadow later drop.
    let bare0 = fw_rule(
        RuleAction::Accept,
        RuleProtocol::Tcp,
        Some(&["22"]),
        &["0.0.0.0"],
        &["0.0.0.0/0"],
        None,
    );
    assert!(matches!(
        explain_unreachable_port(Some(&[bare0, drop22]), 22, Some(PUBLIC)),
        FirewallVerdict::Blocked { index: 1, .. }
    ));

    // Unknown destination ignores VPC-only drop.
    assert_eq!(
        explain_unreachable_port(Some(&[drop_vpc]), 22, None),
        FirewallVerdict::NoMatchingRule
    );
    assert!(describe_rule(&drop_pub).contains("drop tcp 22"));
}
