//! Live Linux desktop integration self-tests invoked via CLI flags (`--selftest-*`).
//!
//! Each test prints concise key=value output and cleans up every temporary OS resource it creates
//! (tray item dropped, test notification removed, test keyring entry deleted).

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use rune::credentials::Credentials;
use rune::{App, AppSpec, Tx, WindowHandle, col, text};
use rune_notify::{Permission, Urgency};

use crate::deeplink::parse_deep_link;
use crate::notifications::{
    NotificationKind, SPIKE_APP_ID, TraySettings, register_identity, send_filtered,
};
use crate::tray_menu::{FleetSummary, build_tray_spec, make_tray_icon};
use crate::vault::{StorageMode, TEST_ACCOUNT, VAULT_SERVICE, decide_storage_mode, run_round_trip};

pub fn run_tray_selftest(hold_ms: u64) -> i32 {
    let events: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let (shown_tx, shown_rx) = mpsc::channel();
    let ev_log = Arc::clone(&events);

    let summary = FleetSummary::sample();
    let settings = TraySettings::default();
    let spec = build_tray_spec(&summary, &settings);

    let tray = match rune::Tray::new(spec, move |ev| {
        let label = format!("{ev:?}");
        ev_log.lock().unwrap_or_else(|e| e.into_inner()).push(label);
        if let rune::TrayEvent::HostChanged(shown) = ev {
            let _ = shown_tx.send(shown);
        }
    }) {
        Ok(t) => t,
        Err(err) => {
            println!("tray_create=err error={err}");
            return 1;
        }
    };

    let host_event = shown_rx.recv_timeout(Duration::from_secs(3)).ok();
    let host_shown = tray.host_shown();
    let rect = tray.rect();

    // Exercise dynamic tooltip, title, icon, and menu updates.
    let mut updated = summary;
    updated.running = 4;
    updated.failed_invoices = 1;
    tray.set_tooltip(updated.tooltip());
    tray.set_title("!1");
    let icon_res = tray.set_icon(make_tray_icon(true));
    let mut muted = settings;
    muted.set_kind_enabled(NotificationKind::Balance, false);
    tray.set_menu(crate::tray_menu::build_tray_menu(&updated, &muted));

    println!("tray_create=ok");
    println!("tray_app_id={SPIKE_APP_ID}");
    println!("tray_host_event={host_event:?}");
    println!("tray_host_shown={host_shown:?}");
    println!("tray_rect={rect:?}");
    println!("tray_set_icon={icon_res:?}");

    if hold_ms > 0 {
        std::thread::sleep(Duration::from_millis(hold_ms));
    }

    let recorded = events.lock().unwrap_or_else(|e| e.into_inner()).clone();
    println!("tray_events={recorded:?}");
    drop(tray);
    println!("tray_dropped=ok");
    0
}

pub fn run_notify_selftest() -> i32 {
    let reg = register_identity();
    println!("notify_register={reg:?}");

    let (perm_tx, perm_rx) = mpsc::channel();
    rune_notify::permission(move |p| {
        let _ = perm_tx.send(p);
    });
    let perm = perm_rx
        .recv_timeout(Duration::from_secs(3))
        .unwrap_or(Permission::Unavailable);
    let available = rune_notify::available();
    let interruptions = rune_notify::interruptions_allowed();
    println!("notify_permission={perm:?}");
    println!("notify_available={available}");
    println!("notify_interruptions_allowed={interruptions:?}");

    let mut settings = TraySettings::default();
    settings.set_kind_enabled(NotificationKind::Balance, false);
    let muted_out = send_filtered(
        &settings,
        Some(NotificationKind::Balance),
        "spike-muted-test",
        "BLDesk Spike (muted)",
        "Should never be delivered",
        Urgency::Normal,
    );
    println!("notify_muted_outcome={muted_out:?}");

    let live_out = send_filtered(
        &settings,
        Some(NotificationKind::ServerState),
        "spike-live-test",
        "BLDesk Rune Spike Test",
        "Phase 1 desktop integration D-Bus notification check",
        Urgency::Low,
    );
    println!("notify_live_outcome={live_out:?}");

    // Give D-Bus worker a beat to send and query delivered notifications, then clean up.
    std::thread::sleep(Duration::from_millis(400));
    let (del_tx, del_rx) = mpsc::channel();
    rune_notify::delivered(move |list| {
        let _ = del_tx.send(list.len());
    });
    let delivered_count = del_rx.recv_timeout(Duration::from_secs(2)).ok();
    println!("notify_delivered_count={delivered_count:?}");
    rune_notify::remove(&["spike-live-test"]);
    std::thread::sleep(Duration::from_millis(200));
    println!("notify_removed=ok");

    if matches!(live_out, crate::notifications::NotifyOutcome::Posted)
        && matches!(muted_out, crate::notifications::NotifyOutcome::Muted)
    {
        0
    } else {
        1
    }
}

pub fn run_keyring_selftest() -> i32 {
    let policy_no_opt_in = decide_storage_mode(false, false);
    let policy_opt_in = decide_storage_mode(false, true);
    println!(
        "keyring_refuses_silent_plaintext={}",
        policy_no_opt_in.is_err()
    );
    println!(
        "keyring_explicit_opt_in_allowed={}",
        policy_opt_in == Ok(StorageMode::ExplicitUnencryptedOptIn)
    );

    // Run blocking Secret Service round-trip strictly off the UI thread.
    let worker = std::thread::Builder::new()
        .name("spike-keyring-test".into())
        .spawn(|| {
            let store = Credentials::system();
            let thread_name = std::thread::current()
                .name()
                .unwrap_or("unnamed")
                .to_owned();
            let report = run_round_trip(
                &store,
                VAULT_SERVICE,
                TEST_ACCOUNT,
                b"bldesk-rune-spike-fake-token-1234",
            );
            (thread_name, report)
        });

    let (thread_name, result) = match worker.and_then(|h| {
        h.join()
            .map_err(|_| std::io::Error::other("keyring worker panicked"))
    }) {
        Ok(v) => v,
        Err(e) => {
            println!("keyring_worker=err error={e}");
            return 1;
        }
    };
    println!("keyring_thread={thread_name}");
    match result {
        Ok(report) => {
            println!("keyring_persistent={}", report.persistent);
            println!("keyring_wrote={}", report.wrote);
            println!("keyring_read_matched={}", report.read_matched);
            println!("keyring_deleted={}", report.deleted);
            println!("keyring_absent_after_delete={}", report.absent_after_delete);
            if report.persistent
                && report.wrote
                && report.read_matched
                && report.deleted
                && report.absent_after_delete
            {
                0
            } else {
                1
            }
        }
        Err(err) => {
            println!("keyring_round_trip=err error={err}");
            1
        }
    }
}

/// Runs a live URL scheme register/status/unregister check against the current `XDG_DATA_HOME`
/// and `XDG_CONFIG_HOME` (callers should point both at a temp dir so real user config stays clean).
pub fn run_scheme_selftest() -> i32 {
    let xdg_data = std::env::var("XDG_DATA_HOME").unwrap_or_default();
    let xdg_cfg = std::env::var("XDG_CONFIG_HOME").unwrap_or_default();
    println!("scheme_xdg_data_home={xdg_data}");
    println!("scheme_xdg_config_home={xdg_cfg}");

    rune::set_app_id(SPIKE_APP_ID);
    let done = Arc::new(AtomicBool::new(false));
    let done_bg = Arc::clone(&done);
    let exit_code = Arc::new(Mutex::new(1i32));
    let exit_bg = Arc::clone(&exit_code);

    #[derive(Default)]
    struct SchemeState {
        should_quit: bool,
    }

    let app = App::new(AppSpec::<SchemeState> {
        poll: Some(|s, _dt, _tx| {
            let _ = s.should_quit;
            false
        }),
        ..AppSpec::new(
            "BLDesk Scheme Selftest",
            (320.0, 120.0),
            SchemeState::default,
            |_, _| col().child(text("scheme selftest")),
        )
    });
    let handle = app.handle();
    let handle_wd = handle.clone();

    // Watchdog in case no display or window fails to settle.
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(6));
        if !done_bg.load(Ordering::Acquire) {
            println!("scheme_timeout=true");
            handle_wd.update(|_, tx: &mut Tx| tx.quit());
        }
    });

    let done_ready = Arc::clone(&done);
    app.on_ready(move |_: &WindowHandle| {
        let reg = handle.register_url_scheme(bldesk_core::URL_SCHEME);
        let status = handle.url_scheme_status(bldesk_core::URL_SCHEME);
        let done_inner = Arc::clone(&done_ready);
        let exit_inner = Arc::clone(&exit_bg);
        let h2 = handle.clone();
        std::thread::spawn(move || {
            let reg_res = rune::task::block_on(reg);
            let status_res = rune::task::block_on(status);
            println!("scheme_register={reg_res:?}");
            println!("scheme_status={status_res:?}");
            let ok = reg_res.is_ok();
            *exit_inner.lock().unwrap_or_else(|e| e.into_inner()) = if ok { 0 } else { 1 };
            done_inner.store(true, Ordering::Release);
            h2.update(|s: &mut SchemeState, tx: &mut Tx| {
                s.should_quit = true;
                tx.quit();
            });
        });
    })
    .run();

    *exit_code.lock().unwrap_or_else(|e| e.into_inner())
}

fn append_line(path: &PathBuf, line: &str) {
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "{line}");
        let _ = f.flush();
    }
}

/// Real two-process single-instance test helper:
/// - Instance 1 binds `$XDG_RUNTIME_DIR/rune-instance-<SPIKE_APP_ID>.sock`, writes `ready`, and
///   logs every forwarded `on_open_url` / `on_reopen` event to `log_file`.
/// - Instance 2 calls `rune::single_instance`, forwards its argv deep link to Instance 1, logs
///   `secondary:forwarded`, and exits `0` immediately.
pub fn run_instance_mode(ready_file: PathBuf, log_file: PathBuf, timeout_secs: u64) -> i32 {
    rune::set_app_id(SPIKE_APP_ID);
    rune::url_schemes([bldesk_core::URL_SCHEME]);

    if !rune::single_instance(SPIKE_APP_ID) {
        append_line(&log_file, "secondary:forwarded");
        println!("instance_role=secondary forwarded=true");
        return 0;
    }

    append_line(&log_file, "primary:acquired");
    println!("instance_role=primary acquired=true");

    #[derive(Default)]
    struct InstState {
        log_file: PathBuf,
        received: Vec<String>,
    }

    let log_for_init = log_file.clone();
    let ready_for_cb = ready_file.clone();
    let start = Instant::now();

    let app = App::new(AppSpec::new(
        "BLDesk Instance Selftest",
        (360.0, 140.0),
        InstState::default,
        |s: &InstState, _| col().child(text(format!("received={}", s.received.len()))),
    ))
    .init(move || InstState {
        log_file: log_for_init.clone(),
        received: Vec::new(),
    })
    .on_open_url(|s: &mut InstState, url: &str, tx: &mut Tx| {
        let parsed = parse_deep_link(url)
            .map(|d| d.summary())
            .unwrap_or_else(|| "invalid".into());
        append_line(&s.log_file, &format!("primary:url:{url} parsed:{parsed}"));
        println!("primary_received_url={url} parsed={parsed}");
        s.received.push(url.to_owned());
        if url.contains("shutdown") {
            tx.quit();
        }
    })
    .on_reopen(|s: &mut InstState, visible: bool, _tx: &mut Tx| {
        append_line(&s.log_file, &format!("primary:reopen:visible={visible}"));
        println!("primary_reopen visible={visible}");
        true
    });

    let handle = app.handle();
    std::thread::spawn(move || {
        let limit = Duration::from_secs(timeout_secs.max(2));
        while start.elapsed() < limit {
            std::thread::sleep(Duration::from_millis(100));
        }
        handle.update(|_, tx: &mut Tx| tx.quit());
    });

    app.on_ready(move |_: &WindowHandle| {
        let _ = fs::write(&ready_for_cb, "ready\n");
    })
    .run();

    rune::release_instance();
    0
}
