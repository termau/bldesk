use std::time::Duration;

use serde_json::{Value, json};

use crate::backups::*;

fn none_ret() -> BackupRetention {
    BackupRetention {
        daily_backups: Some(0),
        weekly_backups: Some(0),
        monthly_backups: Some(0),
    }
}

fn img(id: i64, backup_type: &str, created_at: Option<&str>, locked: bool) -> ExistingBackup {
    ExistingBackup {
        id,
        created_at: created_at.map(ToOwned::to_owned),
        name: Some(format!("image-{id}")),
        backup_info: Some(BackupInfoLike {
            backup_type: Some(backup_type.to_string()),
            locked: Some(locked),
            iso: None,
        }),
    }
}

// ===========================================================================
// test-backup-slots.mjs
// ===========================================================================

#[test]
fn iso_flag_detection() {
    let iso = ExistingBackup {
        id: 1,
        created_at: None,
        name: None,
        backup_info: Some(BackupInfoLike {
            backup_type: None,
            locked: None,
            iso: Some(true),
        }),
    };
    assert!(is_iso_backup(Some(&iso)));
    assert!(!is_iso_backup(None));
    assert!(!is_iso_backup(Some(&img(2, "temporary", None, false))));
    let mut iso_false = iso;
    iso_false.backup_info.as_mut().unwrap().iso = Some(false);
    assert!(!is_iso_backup(Some(&iso_false)));
}

#[test]
fn slots_availability_and_free_capacity() {
    let none = none_ret();
    assert_eq!(
        available_backup_slots(Some(&none)),
        vec![BackupSlot::Temporary]
    );
    assert_eq!(
        free_backup_slots(Some(&none), &[]),
        vec![BackupSlot::Temporary]
    );

    let temp = vec![img(1, "temporary", None, false)];
    assert_eq!(
        available_backup_slots(Some(&none)),
        vec![BackupSlot::Temporary]
    );
    assert_eq!(
        free_backup_slots(Some(&none), &temp),
        Vec::<BackupSlot>::new()
    );

    let opts = BackupRetention {
        daily_backups: Some(2),
        weekly_backups: Some(1),
        monthly_backups: Some(1),
    };
    assert_eq!(
        free_backup_slots(
            Some(&opts),
            &[
                img(1, "temporary", None, false),
                img(2, "daily", None, false)
            ]
        ),
        vec![BackupSlot::Daily, BackupSlot::Weekly, BackupSlot::Monthly]
    );

    let opts2 = BackupRetention {
        daily_backups: Some(1),
        weekly_backups: Some(2),
        monthly_backups: Some(0),
    };
    assert_eq!(
        free_backup_slots(
            Some(&opts2),
            &[
                img(1, "daily", None, false),
                img(2, "weekly", None, false),
                img(3, "monthly", None, false)
            ]
        ),
        vec![BackupSlot::Temporary, BackupSlot::Weekly]
    );

    assert_eq!(free_backup_slots(None, &[]), vec![BackupSlot::Temporary]);
    assert_eq!(free_backup_slots(None, &temp), Vec::<BackupSlot>::new());
}

#[test]
fn replaceable_backups_excludes_locked_attached_unknown() {
    let existing = vec![
        img(1, "temporary", None, false),
        img(2, "daily", None, false),
        img(3, "weekly", None, true),
        img(4, "monthly", None, false),
        img(5, "unknown", None, false),
        ExistingBackup {
            id: 6,
            created_at: None,
            name: None,
            backup_info: None,
        },
    ];
    let rep = replaceable_backups(&existing, Some(4));
    assert_eq!(rep.iter().map(|b| b.id).collect::<Vec<_>>(), vec![1, 2]);
}

#[test]
fn replaced_by_oldest_rules() {
    let opts = BackupRetention {
        daily_backups: Some(1),
        weekly_backups: Some(0),
        monthly_backups: Some(0),
    };
    let existing = vec![
        img(1, "daily", Some("2026-01-01T00:00:00Z"), true),
        img(2, "daily", Some("2026-01-03T00:00:00Z"), false),
        img(3, "daily", Some("2026-01-02T00:00:00Z"), false),
    ];
    let r = replaced_by_oldest(BackupSlot::Daily, Some(&opts), &existing, None).unwrap();
    assert_eq!(r.backup.id, 3);
    assert!(r.certain);

    let temp_r = replaced_by_oldest(
        BackupSlot::Temporary,
        None,
        &[img(9, "temporary", Some("2026-01-01T00:00:00Z"), false)],
        None,
    )
    .unwrap();
    assert_eq!(temp_r.backup.id, 9);
    assert!(!temp_r.certain);
}

// ===========================================================================
// test-backup-retention.mjs
// ===========================================================================

#[test]
fn retention_reductions_and_retained_types() {
    let none = none_ret();
    for (slot, set_ret) in [
        (
            BackupSlot::Daily,
            (|n| BackupRetention {
                daily_backups: Some(n),
                ..none_ret()
            }) as fn(u64) -> BackupRetention,
        ),
        (
            BackupSlot::Weekly,
            (|n| BackupRetention {
                weekly_backups: Some(n),
                ..none_ret()
            }) as fn(u64) -> BackupRetention,
        ),
        (
            BackupSlot::Monthly,
            (|n| BackupRetention {
                monthly_backups: Some(n),
                ..none_ret()
            }) as fn(u64) -> BackupRetention,
        ),
    ] {
        assert_eq!(
            retained_backup_types(Some(&set_ret(2)), Some(&none)),
            vec![BackupSlot::Temporary]
        );
        assert_eq!(
            reduced_backup_slots(Some(&set_ret(2)), Some(&none)),
            vec![slot]
        );
        assert_eq!(
            retained_backup_types(Some(&set_ret(3)), Some(&set_ret(1))),
            vec![BackupSlot::Temporary, slot]
        );
        assert_eq!(
            reduced_backup_slots(Some(&set_ret(3)), Some(&set_ret(1))),
            vec![slot]
        );
    }
    let pending = BackupRetention {
        daily_backups: Some(2),
        weekly_backups: Some(2),
        monthly_backups: Some(2),
    };
    assert_eq!(
        retained_backup_types(Some(&none), Some(&pending)),
        vec![BackupSlot::Temporary]
    );
    assert_eq!(
        reduced_backup_slots(Some(&none), Some(&pending)),
        Vec::<BackupSlot>::new()
    );
    assert_eq!(
        retained_backup_types(None, Some(&none)),
        vec![BackupSlot::Temporary]
    );
}

// ===========================================================================
// test-backup-import.mjs
// ===========================================================================

fn base_draft() -> ImportDraft {
    ImportDraft {
        url: "https://example.com/server.img.zst".to_string(),
        label: String::new(),
        slot: BackupSlot::Temporary,
        strategy: ImportStrategy::None,
        replacement_id: None,
    }
}

#[test]
fn import_url_validation_and_summary() {
    for ok in [
        "https://example.com/image.iso?download=1",
        "http://example.com/download/123",
        " https://example.com/a.zst ",
    ] {
        assert!(import_source(ok).is_ok(), "{ok}");
    }
    for bad in [
        "",
        "not a URL",
        "/local.img",
        "file:///disk.img",
        "ftp://example.com/a",
        "javascript:alert(1)",
        "https://",
        "http:example.com/a.iso",
        "https:example.com/a.iso",
    ] {
        assert!(
            import_source(bad).unwrap_err().contains("HTTP or HTTPS"),
            "{bad}"
        );
    }
    let secret = "https://user:secret@example.com/image.iso?signature=secret#fragment";
    assert_eq!(
        import_source_summary(secret).unwrap(),
        "https://example.com/image.iso (access details omitted)"
    );
    assert_eq!(
        plan_image_import(
            &ImportDraft {
                url: secret.to_string(),
                ..base_draft()
            },
            Some(&none_ret()),
            &[],
            None
        )
        .unwrap()
        .body
        .url,
        secret
    );
    assert_eq!(
        import_source_summary("https://example.com/image?").unwrap(),
        "https://example.com/image (access details omitted)"
    );
    assert_eq!(
        import_source_summary("https://example.com/image#").unwrap(),
        "https://example.com/image (access details omitted)"
    );
    assert_eq!(
        import_source_summary("https://user:secret@example.com/image").unwrap(),
        "https://example.com/image (access details omitted)"
    );
    assert_eq!(
        import_source_summary("HTTPS://EXAMPLE.com:443/a.iso").unwrap(),
        "https://example.com/a.iso"
    );
    assert_eq!(
        import_source_summary("https://example.com/a b.iso").unwrap(),
        "https://example.com/a%20b.iso"
    );
}

#[test]
fn import_planning_and_strategies() {
    let none = none_ret();
    let plan = plan_image_import(&base_draft(), Some(&none), &[], None).unwrap();
    assert_eq!(plan.body.replacement_strategy, ImportStrategy::None);
    assert_eq!(plan.body.backup_type, Some(BackupSlot::Temporary));
    assert!(plan.replaced.is_none());

    assert_eq!(
        plan_image_import(
            &ImportDraft {
                label: " Example ".to_string(),
                ..base_draft()
            },
            Some(&none),
            &[],
            None
        )
        .unwrap()
        .body
        .label
        .as_deref(),
        Some("Example")
    );
    assert!(
        plan_image_import(
            &ImportDraft {
                label: "a".repeat(251),
                ..base_draft()
            },
            Some(&none),
            &[],
            None
        )
        .unwrap_err()
        .contains("250")
    );

    // Occupied temporary slot refused under none.
    assert!(
        plan_image_import(
            &base_draft(),
            Some(&none),
            &[img(1, "temporary", Some("2026-01-01T00:00:00Z"), false)],
            None
        )
        .unwrap_err()
        .contains("No free slot")
    );

    // Oldest/newest skip locked/attached.
    let existing = vec![
        img(1, "daily", Some("2026-01-01"), true),
        img(2, "daily", Some("2026-01-02"), false),
        img(3, "daily", Some("2026-01-03"), false),
        img(4, "daily", Some("2026-01-04"), false),
        img(5, "monthly", Some("2026-01-01"), false),
    ];
    let opts = BackupRetention {
        daily_backups: Some(4),
        ..none_ret()
    };
    assert_eq!(
        plan_image_import(
            &ImportDraft {
                slot: BackupSlot::Daily,
                strategy: ImportStrategy::Oldest,
                ..base_draft()
            },
            Some(&opts),
            &existing,
            Some(2)
        )
        .unwrap()
        .replaced
        .unwrap()
        .id,
        3
    );
    assert_eq!(
        plan_image_import(
            &ImportDraft {
                slot: BackupSlot::Daily,
                strategy: ImportStrategy::Newest,
                ..base_draft()
            },
            Some(&opts),
            &existing,
            Some(4)
        )
        .unwrap()
        .replaced
        .unwrap()
        .id,
        3
    );

    // Specified uses chosen image's type.
    let chosen = img(12, "weekly", Some("2026-01-01"), false);
    let sp = plan_image_import(
        &ImportDraft {
            strategy: ImportStrategy::Specified,
            replacement_id: Some(12),
            ..base_draft()
        },
        Some(&none),
        &[chosen],
        None,
    )
    .unwrap();
    assert_eq!(sp.body.backup_id_to_replace, Some(12));
    assert_eq!(sp.body.backup_type, Some(BackupSlot::Weekly));

    // Missing dates yield no named candidate.
    assert!(
        plan_image_import(
            &ImportDraft {
                strategy: ImportStrategy::Oldest,
                ..base_draft()
            },
            Some(&none),
            &[img(1, "temporary", None, false)],
            None
        )
        .unwrap()
        .replaced
        .is_none()
    );
}

#[test]
fn import_preflight_timeout_and_submission_classification() {
    assert_eq!(
        read_import_state(|| Ok(123), Duration::from_secs(1)).unwrap(),
        123
    );
    assert!(
        read_import_state(
            || -> Result<i32, String> { Err("Refused read".to_string()) },
            Duration::from_secs(1)
        )
        .unwrap_err()
        .contains("Refused read")
    );
    assert!(
        read_import_state(
            || {
                std::thread::sleep(Duration::from_millis(80));
                Ok(1)
            },
            Duration::from_millis(10)
        )
        .unwrap_err()
        .contains("Could not read the server")
    );

    assert_eq!(
        classify_import_submission(Ok(Some((42, Some(1))))),
        ImportSubmission::Queued { action: 42 }
    );
    assert_eq!(
        classify_import_submission::<i32>(Ok(None)),
        ImportSubmission::Unknown {
            detail: IMPORT_NO_ACTION.to_string()
        }
    );
    assert_eq!(
        classify_import_submission::<i32>(Err(ImportUploadError::TransportOrParse(
            "lost".to_string()
        ))),
        ImportSubmission::Unknown {
            detail: IMPORT_UNKNOWN_OUTCOME.to_string()
        }
    );
    for status in [500u16, 502, 503, 504, 599] {
        let res = classify_import_submission::<i32>(Err(ImportUploadError::Http {
            status,
            message: "err".to_string(),
        }));
        assert!(
            matches!(res, ImportSubmission::Unknown { detail } if detail.contains(&format!("HTTP {status}")))
        );
    }
    for status in [400u16, 401, 403, 404, 409, 422, 429] {
        let res = classify_import_submission::<i32>(Err(ImportUploadError::Http {
            status,
            message: "refused".to_string(),
        }));
        assert_eq!(
            res,
            ImportSubmission::Failed {
                message: "refused".to_string(),
                status: Some(status)
            }
        );
    }
}

// ===========================================================================
// test-backup-schedule.mjs
// ===========================================================================

#[test]
fn schedule_ranges_match_openapi_spec() {
    let raw = include_str!("../../../../../openapi.json");
    let spec: Value = serde_json::from_str(raw).unwrap();
    let change = &spec["components"]["schemas"]["ChangeBackupSchedule"]["properties"];
    let settings = &spec["components"]["schemas"]["BackupSettings"]["properties"];

    for (field, prop) in [
        (ScheduleField::Hour, "backup_hour_of_day"),
        (ScheduleField::DayOfWeek, "backup_day_of_week"),
        (ScheduleField::DayOfMonth, "backup_day_of_month"),
    ] {
        let min = change[prop]["minimum"].as_i64().unwrap();
        let max = change[prop]["maximum"].as_i64().unwrap();
        let expected: Vec<i64> = (min..=max).collect();
        assert_eq!(options_for(field, min), expected);
        assert_eq!(options_for(field, max), expected);
        assert!(settings[prop].is_object());
    }
    assert_eq!(WEEKDAYS[0], "Sunday");
}

#[test]
fn schedule_reading_formatting_and_edits() {
    let good = json!({"backup_settings":{"backup_hour_of_day":2,"backup_day_of_week":0,"backup_day_of_month":1}});
    assert_eq!(
        read_backup_schedule(&good),
        Some(BackupSchedule {
            hour: 2,
            day_of_week: 0,
            day_of_month: 1
        })
    );
    assert_eq!(read_backup_schedule(&json!({})), None);
    assert_eq!(
        read_backup_schedule(
            &json!({"backup_settings":{"backup_hour_of_day":"2","backup_day_of_week":0,"backup_day_of_month":1}})
        ),
        None
    );

    assert_eq!(
        schedule_fields(Some(&none_ret())),
        Vec::<ScheduleField>::new()
    );
    assert_eq!(
        schedule_fields(Some(&BackupRetention {
            daily_backups: Some(2),
            ..none_ret()
        })),
        vec![ScheduleField::Hour]
    );
    assert_eq!(
        schedule_fields(Some(&BackupRetention {
            weekly_backups: Some(1),
            ..none_ret()
        })),
        vec![ScheduleField::Hour, ScheduleField::DayOfWeek]
    );
    assert_eq!(
        schedule_fields(Some(&BackupRetention {
            monthly_backups: Some(3),
            ..none_ret()
        })),
        vec![ScheduleField::Hour, ScheduleField::DayOfMonth]
    );
    assert_eq!(schedule_fields(None), vec![ScheduleField::Hour]);

    assert_eq!(format_hour(0), "midnight");
    assert_eq!(format_hour(12), "noon");
    assert_eq!(format_hour(1), "1 am");
    assert_eq!(format_hour(13), "1 pm");
    assert_eq!(format_weekday(0), "Sunday");
    assert_eq!(format_weekday(7), "day 7");
    assert_eq!(
        [1, 2, 3, 4, 10, 11, 12, 13, 14, 20, 21, 22, 23, 24, 28].map(format_day_of_month),
        [
            "1st", "2nd", "3rd", "4th", "10th", "11th", "12th", "13th", "14th", "20th", "21st",
            "22nd", "23rd", "24th", "28th"
        ]
    );

    let opened = BackupSchedule {
        hour: 2,
        day_of_week: 0,
        day_of_month: 1,
    };
    let edits = set_schedule_edit(&ScheduleEdits::default(), ScheduleField::Hour, 3, opened);
    let refreshed = BackupSchedule {
        day_of_week: 5,
        ..opened
    };
    let draft = schedule_draft(refreshed, &edits);
    assert_eq!(
        draft,
        BackupSchedule {
            hour: 3,
            day_of_week: 5,
            day_of_month: 1
        }
    );
    let changed = changed_fields(
        refreshed,
        draft,
        &[
            ScheduleField::Hour,
            ScheduleField::DayOfWeek,
            ScheduleField::DayOfMonth,
        ],
    );
    assert_eq!(changed, vec![ScheduleField::Hour]);
    assert_eq!(
        schedule_body_fields(draft, &changed),
        ScheduleBody {
            backup_hour_of_day: Some(3),
            ..Default::default()
        }
    );
    let cleared = set_schedule_edit(&edits, ScheduleField::Hour, 2, opened);
    assert_eq!(cleared, ScheduleEdits::default());
}

// ===========================================================================
// test-server-actions-refresh.mjs (pure contract)
// ===========================================================================

#[test]
fn all_backup_and_server_mutations_invalidate_server_actions() {
    for kind in [
        BackupMutationKind::TakeBackup,
        BackupMutationKind::RestoreBackup,
        BackupMutationKind::ToggleAutomatedBackups,
        BackupMutationKind::AttachBackup,
        BackupMutationKind::DetachBackup,
        BackupMutationKind::UpdateFirewallRules,
        BackupMutationKind::ServerAction,
        BackupMutationKind::NetworkAction,
        BackupMutationKind::ServerActionWithHandoff,
        BackupMutationKind::ServerDiagnostic,
    ] {
        assert!(invalidates_server_actions(kind));
    }
}
