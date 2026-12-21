//! Fictional pricing fixtures ONLY inside `#[cfg(test)]`.

use serde_json::Value;

use crate::pricing::*;

fn gst() -> TaxCodeLike {
    TaxCodeLike {
        name: Some("GST".to_string()),
        tax_type: Some("scalar".to_string()),
        fixed_percent: Some(10.0),
    }
}

fn fixture_size() -> SizeLike {
    SizeLike {
        slug: "std-fixture".to_string(),
        memory: 2048,
        disk: 40,
        vcpus: 2,
        transfer: 2.0,
        price_monthly: Some(20.0), // fictional test fixture
        options: Some(SizeOptionsLike {
            ipv4_addresses_cost_per_address: Some(2.5),
            backups_cost_per_backup_per_gigabyte: Some(0.05),
            daily_backups: Some(0),
            disk_cost_per_additional_gigabyte: Some(0.1),
            offsite_backups_cost_per_gigabyte: Some(0.0),
            ..Default::default()
        }),
        ..Default::default()
    }
}

// ===========================================================================
// test-pricing.mjs
// ===========================================================================

#[test]
fn tax_basis_wording() {
    assert_eq!(tax_basis(Some(&gst())), "incl. GST");
    assert_eq!(
        tax_basis(Some(&TaxCodeLike {
            name: None,
            tax_type: Some("scalar".to_string()),
            fixed_percent: Some(10.0),
        })),
        "incl. tax"
    );
    assert_eq!(
        tax_basis(Some(&TaxCodeLike {
            name: Some("No tax".to_string()),
            tax_type: Some("none".to_string()),
            fixed_percent: None,
        })),
        ""
    );
    assert_eq!(tax_basis(None), "before tax");
    assert_eq!(
        tax_basis(Some(&TaxCodeLike {
            name: None,
            tax_type: Some("scalar".to_string()),
            fixed_percent: None,
        })),
        "before tax"
    );
    assert_eq!(
        tax_basis(Some(&TaxCodeLike {
            name: None,
            tax_type: Some("other".to_string()),
            fixed_percent: Some(10.0),
        })),
        "before tax"
    );
}

#[test]
fn retention_labels_and_inclusions() {
    let size = SizeLike {
        slug: "std-min".to_string(),
        disk: 20,
        options: Some(SizeOptionsLike {
            daily_backups: Some(0),
            backups_cost_per_backup_per_gigabyte: Some(0.05),
            ..Default::default()
        }),
        ..Default::default()
    };
    assert_eq!(
        retention_wording(RetentionFrequency::Daily, 1),
        "Take daily backups, stored for 1 day"
    );
    assert_eq!(
        retention_wording(RetentionFrequency::Weekly, 3),
        "Take weekly backups, stored for 3 weeks"
    );
    assert_eq!(
        retention_option_label(RetentionFrequency::Daily, 2, 20, Some(&size)),
        "Take daily backups, stored for 2 days (+$2.00 per month)"
    );
    assert_eq!(
        retention_option_label(RetentionFrequency::Daily, 0, 20, Some(&size)),
        "Do not take a daily backup"
    );
    let mut incl = size;
    incl.options.as_mut().unwrap().daily_backups = Some(2);
    assert!(
        retention_option_label(RetentionFrequency::Daily, 2, 20, Some(&incl))
            .contains("(+$0.00 per month)")
    );
}

#[test]
fn missing_pricing_never_becomes_zero() {
    let mut no_price = fixture_size();
    no_price.price_monthly = None;
    assert_eq!(plan_monthly_price(&no_price, None, 2048, 40), None);
    assert_eq!(
        current_monthly_cost(
            &BilledServer {
                size: Some(no_price),
                ..Default::default()
            },
            0.0
        ),
        None
    );
    assert_eq!(
        retention_option_label(RetentionFrequency::Daily, 2, 20, None),
        "Take daily backups, stored for 2 days (before tax)"
    );
}

#[test]
fn billing_total_and_current_monthly_cost() {
    let g = gst();
    let delta = billing_total(10.0, Some(&g)).total - billing_total(8.0, Some(&g)).total;
    assert!((delta - 2.2).abs() < 1e-9);
    assert_eq!(billing_total(8.0, None).total, 8.0);
    assert_eq!(billing_total(8.0, None).tax, None);
    assert_eq!(billing_total(8.0, None).note, "before tax");

    let plan = fixture_size();
    let server = BilledServer {
        size: Some(plan.clone()),
        image: None,
        memory: Some(2048),
        disk: Some(60),
        selected_size_options: Some(SelectedSizeOptionsLike {
            ipv4_addresses: Some(3),
            daily_backups: Some(2),
            weekly_backups: Some(0),
            monthly_backups: Some(0),
            offsite_backups: Some(false),
            transfer: Some(2.0),
        }),
        public_v4_count: Some(3),
    };
    let cost = current_monthly_cost(&server, 7.0).unwrap();
    assert_eq!(cost.disk, 2.0);
    assert_eq!(cost.addresses, 5.0);
    assert_eq!(cost.backups, 6.0);
    assert_eq!(cost.licences, 7.0);
    assert!(((cost.total * 100.0).round() / 100.0 - 40.0).abs() < 1e-9);
    assert_eq!(
        current_monthly_cost(
            &BilledServer {
                size: None,
                ..Default::default()
            },
            0.0
        ),
        None
    );

    let mut no_opts = server;
    no_opts.selected_size_options = None;
    assert_eq!(current_monthly_cost(&no_opts, 0.0).unwrap().addresses, 5.0);
}

#[test]
fn choices_licences_versions_and_radio_name() {
    let mut size = fixture_size();
    size.options.as_mut().unwrap().memory_max = Some(16384);
    size.options.as_mut().unwrap().disk_min = Some(20);
    size.options.as_mut().unwrap().disk_max = Some(100);
    assert_eq!(
        memory_choices(&size, Some(6144)),
        vec![2048, 4096, 6144, 8192, 16384]
    );
    assert!(disk_choices(&size, None, None).contains(&40));
    assert_eq!(transfer_for_resize(&size, Some(5.0), true), 2.0);

    // Licences opt-out sentinel filtered out of payload.
    let offered = vec![
        SoftwareLike {
            id: 1,
            name: "Panel: Not required".to_string(),
            description: None,
            group: Some("Panel".to_string()),
            enabled: Some(true),
            cost_per_licence_per_month: 0.0,
            minimum_licence_count: 1,
            maximum_licence_count: 1,
            licence_step_count: -1,
            supported_operating_systems: None,
        },
        SoftwareLike {
            id: 2,
            name: "Panel: Standard".to_string(),
            description: None,
            group: Some("Panel".to_string()),
            enabled: Some(true),
            cost_per_licence_per_month: 15.0,
            minimum_licence_count: 1,
            maximum_licence_count: 1,
            licence_step_count: 1,
            supported_operating_systems: None,
        },
    ];
    let split = split_software(&offered);
    assert_eq!(split.groups.len(), 1);
    assert!(!split.groups[0].required);
    let mut sel = LicenceSelection::new();
    sel.insert(1, 1);
    assert!(to_licence_payload(&sel, &offered).is_empty());
    sel.insert(2, 1);
    assert_eq!(
        to_licence_payload(&sel, &offered),
        vec![LicencePayloadEntry {
            software_id: 2,
            count: 1
        }]
    );
    assert_eq!(short_name(&offered[1]), "Standard");
    assert_eq!(cost_label(&offered[0], 1), "included");
    assert_eq!(cost_label(&offered[1], 1), "+$15.00/mo");

    assert_eq!(
        compare_version_names("Ubuntu 24.04 LTS", "Ubuntu 22.04 LTS"),
        std::cmp::Ordering::Less
    );
    assert_eq!(
        plan_radio_name(2, None, 2.0, 4096, 40, Some(20.0)),
        "2 VCPUs, 4 GB memory, 40 GB storage, 2000 GB transfer, $20.00 a month"
    );
}

// ===========================================================================
// test-create-hostname.mjs
// ===========================================================================

#[test]
fn openapi_create_server_name_is_optional() {
    let raw = include_str!("../../../../../openapi.json");
    let spec: Value = serde_json::from_str(raw).unwrap();
    let create = &spec["components"]["schemas"]["CreateServerRequest"];
    let required = create["required"].as_array().unwrap();
    assert!(!required.iter().any(|v| v.as_str() == Some("name")));
    let desc = create["properties"]["name"]["description"]
        .as_str()
        .unwrap();
    assert!(desc.contains("If not provided, the server will be created with a random name"));
}

#[test]
fn hostname_blank_vs_typed_and_cloud_init() {
    for raw in ["", " ", "   ", "\t", "\n", " \t\r\n ", "\u{00a0}"] {
        let f = hostname_fields(raw);
        assert!(f.blank);
        assert_eq!(f.name, "");
        assert_eq!(f.request_name, None);
        assert_eq!(f.history_target, BLANK_HOSTNAME_TARGET);
        assert_eq!(f.changes.len(), 1);
        assert_eq!(f.changes[0].label, "Hostname");
    }

    for (raw, want) in [
        ("web-01", "web-01"),
        ("  web-01", "web-01"),
        ("web-01  ", "web-01"),
        ("\tweb-01.example.com\n", "web-01.example.com"),
        (" my host ", "my host"),
    ] {
        let f = hostname_fields(raw);
        assert!(!f.blank);
        assert_eq!(f.name, want);
        assert_eq!(f.request_name.as_deref(), Some(want));
        assert_eq!(f.history_target, want);
        assert!(f.changes.is_empty());
    }

    assert_eq!(
        cloud_init_to_send(true, true, "#cloud-config\n"),
        Some("#cloud-config\n")
    );
    assert_eq!(
        cloud_init_to_send(true, true, "  #cloud-config  "),
        Some("  #cloud-config  ")
    );
    assert_eq!(cloud_init_to_send(true, true, " \n\t "), None);
    assert_eq!(cloud_init_to_send(true, false, "#cloud-config"), None);
    assert_eq!(cloud_init_to_send(false, true, "#cloud-config"), None);
}

#[test]
fn created_detail_target_and_name() {
    let blank = hostname_fields("");
    let typed = hostname_fields(" web-01 ");
    let c_named = CreatedServer {
        id: Some(7),
        name: Some("quiet-otter-7".to_string()),
    };
    let c_id = CreatedServer {
        id: Some(7),
        name: None,
    };
    let c_empty_name = CreatedServer {
        id: Some(7),
        name: Some(String::new()),
    };

    assert_eq!(
        created_detail(&blank, Some(&c_named)),
        "BinaryLane accepted the request; server #7 (quiet-otter-7) is being built."
    );
    assert_eq!(
        created_detail(&blank, Some(&c_id)),
        "BinaryLane accepted the request; server #7 is being built."
    );
    assert_eq!(
        created_detail(&typed, Some(&c_named)),
        "BinaryLane accepted the request; server #7 is being built."
    );
    assert_eq!(
        created_detail(&blank, None),
        "BinaryLane accepted the request."
    );
    assert_eq!(
        created_detail(&typed, Some(&CreatedServer::default())),
        "BinaryLane accepted the request."
    );

    assert_eq!(
        created_target(&blank, Some(&c_named)),
        Some(CreatedServerTarget {
            kind: "server".to_string(),
            id: 7,
            name: "quiet-otter-7".to_string()
        })
    );
    assert_eq!(
        created_target(&blank, Some(&c_id)),
        Some(CreatedServerTarget {
            kind: "server".to_string(),
            id: 7,
            name: "#7".to_string()
        })
    );
    assert_eq!(
        created_target(&blank, Some(&c_empty_name)),
        Some(CreatedServerTarget {
            kind: "server".to_string(),
            id: 7,
            name: "#7".to_string()
        })
    );
    assert_eq!(created_target(&blank, None), None);
    assert_eq!(created_target(&typed, Some(&c_named)), None);

    assert_eq!(created_name(&typed, Some(&c_named)), "web-01");
    assert_eq!(created_name(&typed, None), "web-01");
    assert_eq!(created_name(&blank, Some(&c_named)), "quiet-otter-7");
    assert_eq!(created_name(&blank, Some(&c_id)), "#7");
    assert_eq!(created_name(&blank, Some(&c_empty_name)), "#7");
    assert_eq!(created_name(&blank, None), BLANK_HOSTNAME_TARGET);
}
