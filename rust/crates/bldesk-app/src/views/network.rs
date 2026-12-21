//! Fleet Firewall, Network Map, VPCs, Load Balancers, DNS, SSH Keys, and Account/Billing views
//! (owned by `@app-network`).

pub mod account;
pub mod dns;
pub mod firewall;
pub mod firewall_matrix;
pub mod keys;
pub mod loadbalancers;
pub mod map;
pub mod vpcs;

use rune::El;
use rune_kit::Kit;

use crate::state::{AppIntent, AppState};
use crate::theme::ThemePalette;

pub use account::{BillingTab, BillingViewState};
pub use dns::DnsViewState;
pub use firewall::{FirewallMode, FirewallViewState};
pub use keys::SshKeysViewState;
pub use loadbalancers::LoadBalancersViewState;
pub use map::NetworkMapState;
pub use vpcs::VpcsViewState;

/// Combined UI state for all Phase 4 network, security, keys, account, and billing views.
#[derive(Default)]
pub struct NetworkState {
    pub firewall: FirewallViewState,
    pub map: NetworkMapState,
    pub vpcs: VpcsViewState,
    pub load_balancers: LoadBalancersViewState,
    pub dns: DnsViewState,
    pub keys: SshKeysViewState,
    pub billing: BillingViewState,
}

/// Messages routed to [`update`] for message-driven transitions and unit tests.
#[derive(Clone, Debug)]
pub enum NetworkMsg {
    SetFirewallMode(FirewallMode),
    SelectFirewallServer(i64),
    MoveFirewallRule { from: usize, to: usize },
    ToggleMatrixOnlyFlagged,
    ToggleMapPublicPaths,
    SelectMapNode(Option<String>),
    SelectDnsDomain(String),
    SetBillingTab(BillingTab),
    ScanLocalSshKeys,
    RefreshVpcMembers(i64),
    RefreshDomainRecords(String),
}

/// Pure state transition helper for `@app-network` sub-views.
pub fn update(state: &mut AppState, msg: NetworkMsg) -> Vec<AppIntent> {
    match msg {
        NetworkMsg::SetFirewallMode(mode) => {
            state.network.firewall.mode = mode;
            Vec::new()
        }
        NetworkMsg::SelectFirewallServer(id) => {
            let rules = state.fleet.server_firewalls.get(&id).cloned();
            state
                .network
                .firewall
                .sync_from_fleet(Some(id), rules.as_deref());
            vec![AppIntent::RefreshServer(id)]
        }
        NetworkMsg::MoveFirewallRule { from, to } => {
            state.network.firewall.move_row(from, to);
            Vec::new()
        }
        NetworkMsg::ToggleMatrixOnlyFlagged => {
            let mx = &mut state.network.firewall.matrix;
            mx.only_flagged = !mx.only_flagged;
            Vec::new()
        }
        NetworkMsg::ToggleMapPublicPaths => {
            state.network.map.show_public = !state.network.map.show_public;
            Vec::new()
        }
        NetworkMsg::SelectMapNode(node_id) => {
            state.network.map.selected = node_id;
            Vec::new()
        }
        NetworkMsg::SelectDnsDomain(domain) => {
            state.network.dns.selected_domain = Some(domain.clone());
            vec![AppIntent::LoadDomainRecords(domain)]
        }
        NetworkMsg::SetBillingTab(tab) => {
            state.network.billing.tab = tab;
            Vec::new()
        }
        NetworkMsg::ScanLocalSshKeys => {
            state.network.keys.scan_local_ssh_dir();
            Vec::new()
        }
        NetworkMsg::RefreshVpcMembers(vpc_id) => vec![AppIntent::LoadVpcMembers(vpc_id)],
        NetworkMsg::RefreshDomainRecords(domain) => vec![AppIntent::LoadDomainRecords(domain)],
    }
}

/// Ensures single-server firewall editor draft is synced with the selected server in `FleetData`.
pub fn sync_firewall(state: &mut AppState) {
    let sid = firewall::active_server_id(state);
    let rules = sid.and_then(|id| state.fleet.server_firewalls.get(&id).cloned());
    state
        .network
        .firewall
        .sync_from_fleet(sid, rules.as_deref());
}

pub fn view_firewall(
    state: &AppState,
    p: &ThemePalette,
    k: &Kit,
    layer: &mut Vec<El>,
    on_intent: fn(&mut AppState, AppIntent),
) -> El {
    firewall::view(state, p, k, layer, on_intent)
}

pub fn view_network_map(
    state: &AppState,
    p: &ThemePalette,
    k: &Kit,
    viewport_size: [f32; 2],
    on_intent: fn(&mut AppState, AppIntent),
) -> El {
    map::view(state, p, k, viewport_size, on_intent)
}

pub fn view_vpcs(
    state: &AppState,
    p: &ThemePalette,
    k: &Kit,
    layer: &mut Vec<El>,
    on_intent: fn(&mut AppState, AppIntent),
) -> El {
    vpcs::view(state, p, k, layer, on_intent)
}

pub fn view_load_balancers(
    state: &AppState,
    p: &ThemePalette,
    k: &Kit,
    layer: &mut Vec<El>,
    on_intent: fn(&mut AppState, AppIntent),
) -> El {
    loadbalancers::view(state, p, k, layer, on_intent)
}

pub fn view_dns(
    state: &AppState,
    p: &ThemePalette,
    k: &Kit,
    layer: &mut Vec<El>,
    on_intent: fn(&mut AppState, AppIntent),
) -> El {
    dns::view(state, p, k, layer, on_intent)
}

pub fn view_ssh_keys(
    state: &AppState,
    p: &ThemePalette,
    k: &Kit,
    on_intent: fn(&mut AppState, AppIntent),
) -> El {
    keys::view(state, p, k, on_intent)
}

pub fn view_account(
    state: &AppState,
    p: &ThemePalette,
    on_intent: fn(&mut AppState, AppIntent),
) -> El {
    account::view_account(state, p, on_intent)
}

pub fn view_billing(
    state: &AppState,
    p: &ThemePalette,
    on_intent: fn(&mut AppState, AppIntent),
) -> El {
    account::view_billing(state, p, on_intent)
}

#[cfg(test)]
mod tests {
    use super::*;
    use bldesk_core::api::schema::{
        Account, Balance, DomainRecord, Invoice, LoadBalancerAvailabilityOption,
    };
    use bldesk_core::confirm::{DiffLineKind, Severity};
    use bldesk_core::fleet::network_map::server_node_id;
    use rune::{App, AppSpec, Cx, Env, TextEdit, el};

    fn noop_intent(_: &mut AppState, _: AppIntent) {}

    fn demo_app() -> AppState {
        let mut s = AppState::new("http://127.0.0.1:1".to_owned(), None, true, true);
        s.load_demo_fixture();
        // Ensure realistic Account, Balance, LB availability, and Invoice fixtures for tests.
        s.fleet.account = serde_json::from_str::<Account>(
            r#"{"email":"demo@example.test","email_verified":false,"status":"active","tax_code":{"name":"GST","fixed_percent":10.0,"type":"gst"},"configured_payment_methods":["credit-card"],"additional_ipv4_limit":4,"two_factor_authentication_enabled":false}"#,
        )
        .ok();
        s.fleet.balance = serde_json::from_str::<Balance>(
            r#"{"available_credit":12.50,"unbilled_total":4.25,"generated_at":"2026-12-21T00:00:00Z","charges":[{"created":"2026-12-20T00:00:00Z","description":"Compute usage","ongoing":true,"total":4.25}]}"#,
        )
        .ok();
        s.fleet.lb_availability = vec![LoadBalancerAvailabilityOption {
            anycast: true,
            price_hourly: 0.01,
            price_monthly: 7.0,
            regions: None,
        }];
        s.fleet.invoices = serde_json::from_str::<Vec<Invoice>>(
            r#"[{"invoice_id":9001,"invoice_number":"INV-9001","amount":20.0,"tax":2.0,"tax_code":{"name":"GST","fixed_percent":10.0,"type":"gst"},"created":"2026-12-01T00:00:00Z","date_due":"2026-12-15T00:00:00Z","date_overdue":"2026-12-22T00:00:00Z","paid":true,"refunded":false,"invoice_items":[]}]"#,
        )
        .unwrap_or_default();
        s.fleet.unpaid_invoices = serde_json::from_str::<Vec<Invoice>>(
            r#"[{"invoice_id":9002,"invoice_number":"INV-9002","amount":15.0,"tax":1.5,"tax_code":{"name":"GST","fixed_percent":10.0,"type":"gst"},"created":"2026-12-05T00:00:00Z","date_due":"2026-12-10T00:00:00Z","date_overdue":"2026-12-17T00:00:00Z","paid":false,"refunded":false,"invoice_items":[]}]"#,
        )
        .unwrap_or_default();
        s.fleet.domain_records.insert(
            "example.test".to_owned(),
            serde_json::from_str::<Vec<DomainRecord>>(
                r#"[{"id":1,"type":"A","name":"@","data":"203.0.113.50","ttl":3600},{"id":2,"type":"TXT","name":"@","data":"v=spf1 -all","ttl":3600}]"#,
            )
            .unwrap_or_default(),
        );
        sync_firewall(&mut s);
        s
    }

    fn render_view(s: &AppState, cx: &mut Cx<AppState>, which: u8, size: [f32; 2]) -> El {
        let p = ThemePalette::for_mode(s.dark);
        let k = p.to_kit();
        let mut layer = Vec::new();
        let body = match which {
            0 => view_firewall(s, &p, &k, &mut layer, noop_intent),
            1 => view_network_map(s, &p, &k, size, noop_intent),
            2 => view_vpcs(s, &p, &k, &mut layer, noop_intent),
            3 => view_load_balancers(s, &p, &k, &mut layer, noop_intent),
            4 => view_dns(s, &p, &k, &mut layer, noop_intent),
            5 => view_ssh_keys(s, &p, &k, noop_intent),
            6 => view_account(s, &p, noop_intent),
            _ => view_billing(s, &p, noop_intent),
        };
        let mut root = el().w_full().h_full().child(body);
        for ov in layer {
            root = root.child(ov);
        }
        let _ = cx;
        root
    }

    #[test]
    fn firewall_reorder_insert_before_drop_diff_and_irreversible_disable() {
        let mut s = demo_app();
        assert_eq!(s.network.firewall.rows.len(), 3);
        assert!(!s.network.firewall.is_dirty());

        // Add rule inserts before catch-all drop (last row).
        s.network.firewall.apply_preset("http_https");
        let idx = s.network.firewall.stage_add_rule().unwrap();
        assert_eq!(idx, 2, "new rule must insert before default drop");
        assert!(s.network.firewall.is_dirty());

        // Reorder via move_row and verify LCS diff reports additions/removals.
        s.network.firewall.move_row(2, 0);
        let (req, outgoing) = s
            .network
            .firewall
            .build_save_confirm(1001, "web-syd-01", "default")
            .unwrap();
        assert_eq!(outgoing.len(), 4);
        assert!(req.diff.iter().any(|l| l.kind == DiffLineKind::Add));

        // Removing every rule upgrades severity to Irreversible.
        for r in &mut s.network.firewall.rows {
            r.removed = true;
        }
        let (req_empty, out_empty) = s
            .network
            .firewall
            .build_save_confirm(1001, "web-syd-01", "default")
            .unwrap();
        assert!(out_empty.is_empty());
        assert_eq!(req_empty.severity, Severity::Irreversible);

        // Explicit Disable Firewall is also Irreversible with typed target confirmation.
        s.network.firewall.discard();
        let disable_req = s
            .network
            .firewall
            .build_disable_confirm(1001, "web-syd-01", "default");
        assert_eq!(disable_req.severity, Severity::Irreversible);
        assert_eq!(disable_req.required_confirmation_text(), Some("web-syd-01"));
    }

    #[test]
    fn firewall_matrix_snapshot_and_copy_plan() {
        let mut s = demo_app();
        update(&mut s, NetworkMsg::SetFirewallMode(FirewallMode::Matrix));
        let snap = firewall_matrix::build_snapshot(&s);
        assert_eq!(snap.scoped_ids.len(), 4);
        assert!(!snap.matrix.columns.is_empty());
        assert_eq!(snap.unreadable, 2); // demo fixture has fw rules on 1001 & 1002 only

        update(&mut s, NetworkMsg::ToggleMatrixOnlyFlagged);
        let flagged = firewall_matrix::build_snapshot(&s);
        assert!(flagged.scoped_ids.len() <= snap.scoped_ids.len());

        let src_rules = s.fleet.server_firewalls.get(&1001).unwrap().clone();
        let tgt_rules = s.fleet.server_firewalls.get(&1002).unwrap().clone();
        let (req, muts) = firewall_matrix::build_copy_plan(
            "web-syd-01",
            &src_rules,
            &[(1002, "db-syd-01".to_owned(), tgt_rules)],
            "default",
        )
        .unwrap();
        assert_eq!(muts.len(), 1);
        assert_eq!(req.severity, Severity::Destructive);
        assert!(req.diff.iter().any(|l| l.text.contains("db-syd-01")));
    }

    #[test]
    fn network_map_selection_and_bundled_font_svg_png_export() {
        let mut s = demo_app();
        let built = map::build_topology(&s);
        assert_eq!(built.server_count, 4);
        assert_eq!(built.vpc_count, 1);
        assert_eq!(built.lb_count, 1);

        update(
            &mut s,
            NetworkMsg::SelectMapNode(Some(server_node_id(1001))),
        );
        assert_eq!(s.network.map.selected.as_deref(), Some("s1001"));

        let svg = map::render_svg_document(&built.layout, true, true);
        assert!(svg.starts_with("<svg "));
        assert!(svg.contains("web-syd-01"));
        assert!(svg.contains("edge-lb-syd"));
        assert!(svg.contains("DejaVu Sans"));

        let (w, h, png) = map::rasterize_svg_to_png(&svg, 960).expect("bundled font PNG export");
        assert!(w > 0 && h > 0);
        assert!(png.len() > 1000);
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
    }

    #[test]
    fn dns_zone_export_and_ssh_key_validation() {
        let s = demo_app();
        let zone = dns::export_zone_file(&s, "example.test");
        assert!(zone.contains("$ORIGIN example.test."));
        assert!(zone.contains("203.0.113.50"));

        assert!(bldesk_core::ssh::validate_key_name("../bad").is_err());
        assert!(bldesk_core::ssh::validate_key_name("workstation-ed25519").is_ok());
    }

    fn render_fw(s: &AppState, cx: &mut Cx<AppState>) -> El {
        render_view(s, cx, 0, [cx.window_size().0, cx.window_size().1])
    }
    fn render_map(s: &AppState, cx: &mut Cx<AppState>) -> El {
        render_view(s, cx, 1, [cx.window_size().0, cx.window_size().1])
    }
    fn render_vpcs(s: &AppState, cx: &mut Cx<AppState>) -> El {
        render_view(s, cx, 2, [cx.window_size().0, cx.window_size().1])
    }
    fn render_lbs(s: &AppState, cx: &mut Cx<AppState>) -> El {
        render_view(s, cx, 3, [cx.window_size().0, cx.window_size().1])
    }
    fn render_dns(s: &AppState, cx: &mut Cx<AppState>) -> El {
        render_view(s, cx, 4, [cx.window_size().0, cx.window_size().1])
    }
    fn render_keys(s: &AppState, cx: &mut Cx<AppState>) -> El {
        render_view(s, cx, 5, [cx.window_size().0, cx.window_size().1])
    }
    fn render_acct(s: &AppState, cx: &mut Cx<AppState>) -> El {
        render_view(s, cx, 6, [cx.window_size().0, cx.window_size().1])
    }
    fn render_bill(s: &AppState, cx: &mut Cx<AppState>) -> El {
        render_view(s, cx, 7, [cx.window_size().0, cx.window_size().1])
    }

    fn build_test_app(which: u8, size: [f32; 2]) -> App<AppState> {
        let view_fn: fn(&AppState, &mut Cx<AppState>) -> El = match which {
            0 => render_fw,
            1 => render_map,
            2 => render_vpcs,
            3 => render_lbs,
            4 => render_dns,
            5 => render_keys,
            6 => render_acct,
            _ => render_bill,
        };
        App::new(AppSpec::new(
            "BLDesk Network Test",
            (size[0], size[1]),
            demo_app,
            view_fn,
        ))
        .strict_keys(true)
    }

    #[test]
    fn headless_runtime_all_network_views_at_1024x680_and_1280x840() {
        let sizes = [[1024.0f32, 680.0], [1280.0, 840.0]];
        let expected_keys = [
            "fw-page",
            "map-page",
            "vpcs-page",
            "lbs-page",
            "dns-page",
            "keys-page",
            "account-page",
            "billing-page",
        ];
        for size in sizes {
            for which in 0u8..8 {
                let mut rt = build_test_app(which, size)
                    .headless_runtime((size[0], size[1]), Env::new(true, 1.0));
                rt.update(|state, _| {
                    if which == 0 {
                        state.network.firewall.adding = true;
                        state.network.firewall.show_diff = true;
                    } else if which == 4 {
                        state.network.dns.add_record_open = true;
                    } else if which == 7 {
                        state.network.billing.tab = BillingTab::Invoices;
                    }
                });
                rt.frame(1.0 / 60.0);
                assert!(
                    rt.duplicate_keys().is_empty(),
                    "duplicate keys on view {which} at {size:?}: {:?}",
                    rt.duplicate_keys()
                );
                assert!(
                    rt.find(expected_keys[which as usize]).is_some(),
                    "missing {} on view {which} at {size:?}",
                    expected_keys[which as usize]
                );
            }

            // Fleet Matrix mode renders cleanly with widened Audit column & zero duplicate keys.
            let mut rt =
                build_test_app(0, size).headless_runtime((size[0], size[1]), Env::new(true, 1.0));
            rt.update(|state, _| state.network.firewall.mode = FirewallMode::Matrix);
            rt.frame(1.0 / 60.0);
            assert!(rt.duplicate_keys().is_empty());
            assert!(rt.find("mx-root").is_some());

            // Network Map with selected server inspector + public paths renders cleanly.
            let mut rt =
                build_test_app(1, size).headless_runtime((size[0], size[1]), Env::new(true, 1.0));
            rt.update(|state, _| {
                state.network.map.selected = Some(server_node_id(1001));
                state.network.map.show_public = true;
            });
            rt.frame(1.0 / 60.0);
            assert!(rt.duplicate_keys().is_empty());
            assert!(rt.find("map-detail-panel").is_some());

            // SSH Keys generate dialog renders cleanly.
            let mut rt =
                build_test_app(5, size).headless_runtime((size[0], size[1]), Env::new(true, 1.0));
            rt.update(|state, _| {
                state.network.keys.gen_open = true;
                state.network.keys.gen_name = TextEdit::new("demo-key");
            });
            rt.frame(1.0 / 60.0);
            assert!(rt.duplicate_keys().is_empty());
            assert!(rt.find("keys-gen-dialog").is_some());

            // Verify DNS add record form has NO TTL/priority/weight/port inputs.
            let mut rt =
                build_test_app(4, size).headless_runtime((size[0], size[1]), Env::new(true, 1.0));
            rt.update(|state, _| state.network.dns.add_record_open = true);
            rt.frame(1.0 / 60.0);
            assert!(rt.find("dns-add-record-form").is_some());
            assert!(rt.find("dns-rec-ttl").is_none());
            assert!(rt.find("dns-rec-priority").is_none());
            assert!(rt.find("dns-rec-weight").is_none());
            assert!(rt.find("dns-rec-port").is_none());
        }
    }
}
