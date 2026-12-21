use super::client::{
    BinaryLaneClient, ClientPolicy, Clock, HttpMethod, RawRequest, RawResponse,
    SharedTransportState, Transport, sha256_hex,
};
use super::endpoints::{
    PollActionOptions, SettledAction, action_failure_message, classify_action,
    describe_action_failure, read_queued_action,
};
use super::errors::{
    ApiError, NULL_BODY_STATUSES, PageResult, api_failure, clean_ipc_error, describe_api_error,
    fetch_all_pages, is_final_failure, is_null_body_status, parse_retry_after_ms, refuses_token,
};
use super::schema::{
    Action, ActionProgress, ActionStatus, AdvancedFirewallRuleAction, AdvancedFirewallRuleProtocol,
    AdvancedFirewallRuleRequest, DiagnosticAction, IntOrString, SERVER_ACTION_VARIANT_COUNT,
    SampleSetsQuery, ServerActionBody, SizesFilter, SubmittableActionBody, UnpublishedActionBody,
};
use parking_lot::Mutex;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::thread;
use std::time::Duration;

// ---------------------------------------------------------------------------
// Test helpers: controllable clock, barrier/gate, scripted transport
// ---------------------------------------------------------------------------

struct FakeClock {
    now_ms: AtomicU64,
    sleeps: Mutex<Vec<Duration>>,
}

impl FakeClock {
    fn new(start_ms: u64) -> Arc<Self> {
        Arc::new(Self {
            now_ms: AtomicU64::new(start_ms),
            sleeps: Mutex::new(Vec::new()),
        })
    }

    fn advance(&self, ms: u64) {
        self.now_ms.fetch_add(ms, Ordering::SeqCst);
    }

    fn sleeps(&self) -> Vec<Duration> {
        self.sleeps.lock().clone()
    }
}

impl Clock for FakeClock {
    fn now_ms(&self) -> u64 {
        self.now_ms.load(Ordering::SeqCst)
    }

    fn sleep(&self, duration: Duration) {
        self.sleeps.lock().push(duration);
        self.advance(duration.as_millis() as u64);
    }
}

#[derive(Clone)]
struct RecordedCall {
    method: HttpMethod,
    auth: Option<String>,
    body: Option<String>,
}

type ReplyFn = dyn Fn(&RecordedCall, usize) -> Result<RawResponse, ApiError> + Send + Sync;

struct FakeTransport {
    calls: Mutex<Vec<RecordedCall>>,
    reply: Mutex<Arc<ReplyFn>>,
}

impl FakeTransport {
    fn new(
        reply: impl Fn(&RecordedCall, usize) -> Result<RawResponse, ApiError> + Send + Sync + 'static,
    ) -> Arc<Self> {
        Arc::new(Self {
            calls: Mutex::new(Vec::new()),
            reply: Mutex::new(Arc::new(reply)),
        })
    }

    fn set_reply(
        &self,
        reply: impl Fn(&RecordedCall, usize) -> Result<RawResponse, ApiError> + Send + Sync + 'static,
    ) {
        *self.reply.lock() = Arc::new(reply);
    }

    fn call_count(&self) -> usize {
        self.calls.lock().len()
    }
}

impl Transport for FakeTransport {
    fn execute(&self, request: &RawRequest) -> Result<RawResponse, ApiError> {
        let call = RecordedCall {
            method: request.method,
            auth: request.headers.get("authorization").cloned(),
            body: request.body.clone(),
        };
        let idx = {
            let mut guard = self.calls.lock();
            let idx = guard.len();
            guard.push(call.clone());
            idx
        };
        let f = Arc::clone(&self.reply.lock());
        f(&call, idx)
    }
}

fn json_resp(status: u16, body: Option<Value>) -> RawResponse {
    let text = match body {
        Some(v) => v.to_string(),
        None => String::new(),
    };
    let mut headers = BTreeMap::new();
    headers.insert("content-type".to_owned(), "application/json".to_owned());
    RawResponse {
        status,
        status_text: String::new(),
        headers,
        body: text,
        url: String::new(),
        redirected: false,
    }
}

fn wait_until(mut cond: impl FnMut() -> bool) {
    for _ in 0..400 {
        if cond() {
            return;
        }
        thread::sleep(Duration::from_millis(2));
    }
    panic!("condition not reached within timeout");
}

struct Gate {
    open: Mutex<bool>,
    cv: parking_lot::Condvar,
}

impl Gate {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            open: Mutex::new(false),
            cv: parking_lot::Condvar::new(),
        })
    }

    fn open(&self) {
        *self.open.lock() = true;
        self.cv.notify_all();
    }

    fn wait(&self) {
        let mut g = self.open.lock();
        while !*g {
            self.cv.wait(&mut g);
        }
    }
}

fn make_client(
    token: &str,
    transport: Arc<FakeTransport>,
    clock: Arc<FakeClock>,
    state: Arc<SharedTransportState>,
) -> BinaryLaneClient {
    BinaryLaneClient::new(token)
        .with_base_url("https://fixture.invalid")
        .with_transport(transport)
        .with_clock(clock)
        .with_shared_state(state)
}

fn sample_action(id: i64, status: ActionStatus) -> Action {
    Action {
        id,
        status,
        r#type: "reboot".to_owned(),
        started_at: "2026-11-02T00:00:00Z".to_owned(),
        completed_at: None,
        resource_type: None,
        resource_id: Some(1),
        region: None,
        region_slug: None,
        title: "Reboot".to_owned(),
        reason: "Your server is being rebooted".to_owned(),
        progress: ActionProgress {
            current_step: None,
            current_step_detail: None,
            completed_steps: vec![],
            percent_complete: 0,
        },
        result_data: None,
        blocking_invoice_id: None,
        user_interaction_required: None,
        error_message: None,
    }
}

// ---------------------------------------------------------------------------
// SHA-256 test vectors (FIPS 180-4)
// ---------------------------------------------------------------------------

#[test]
fn sha256_matches_standard_vectors() {
    assert_eq!(
        sha256_hex(b""),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    assert_eq!(
        sha256_hex(b"abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert_eq!(
        sha256_hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
        "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
    );
}

// ---------------------------------------------------------------------------
// Ported from scripts/test-api-errors.mjs
// ---------------------------------------------------------------------------

#[test]
fn describe_api_error_gives_reason_in_words_never_raw_json() {
    assert_eq!(
        describe_api_error(Some(
            &json!({ "id": "not_found", "message": "Server not found" })
        )),
        "Server not found"
    );
    assert_eq!(
        describe_api_error(Some(
            &json!({ "title": "Bad Request", "detail": "name is required" })
        )),
        "name is required"
    );
    let err = describe_api_error(Some(&json!({
        "errors": { "name": ["is required", "is too long"], "size": ["is unknown"] }
    })));
    assert!(
        err.contains("name: is required, is too long") && err.contains("size: is unknown"),
        "{err}"
    );
    assert_eq!(
        describe_api_error(Some(&json!({ "title": "Conflict" }))),
        "Conflict"
    );
    let unknown = describe_api_error(Some(&json!({ "code": 42, "data": { "deep": [1, 2, 3] } })));
    assert!(
        !unknown.contains('{') && !unknown.contains("42"),
        "{unknown}"
    );
    assert_eq!(describe_api_error(None), "Unknown error");
    assert_eq!(
        describe_api_error(Some(&json!("  plain text  "))),
        "plain text"
    );
    assert!(
        describe_api_error(Some(&json!("x".repeat(1000))))
            .chars()
            .count()
            <= 301
    );
}

#[test]
fn describe_api_error_keeps_field_reasons_with_generic_summary() {
    let generic = "Validation of the request failed.";
    assert_eq!(
        describe_api_error(Some(&json!({
            "message": generic,
            "errors": { "backup_type": ["There are no free slots of that kind."] }
        }))),
        "Validation of the request failed. backup_type: There are no free slots of that kind."
    );
    assert_eq!(
        describe_api_error(Some(&json!({
            "detail": generic,
            "errors": { "name": ["is required"] }
        }))),
        "Validation of the request failed. name: is required"
    );
    assert_eq!(
        describe_api_error(Some(&json!({
            "message": "The request was refused",
            "errors": { "size": ["is unknown"] }
        }))),
        "The request was refused. size: is unknown"
    );
}

#[test]
fn describe_api_error_handles_single_and_array_field_reasons() {
    let body = json!({
        "message": "Validation failed.",
        "errors": {
            "name": ["is required", "is too long"],
            "pre_action_backup.backup_type": ["has no free slot"],
            "size": "is unknown"
        }
    });
    let out = describe_api_error(Some(&body));
    assert!(out.starts_with("Validation failed. "));
    assert!(out.contains("name: is required, is too long"), "{out}");
    assert!(
        out.contains("pre_action_backup.backup_type: has no free slot"),
        "{out}"
    );
    assert!(out.contains("size: is unknown"), "{out}");
}

#[test]
fn describe_api_error_avoids_duplicating_reasons_already_in_summary() {
    let limit = "A limit of 2 per 7 day period has been reached.";
    assert_eq!(
        describe_api_error(Some(
            &json!({ "message": limit, "errors": { "backup_type": [limit] } })
        )),
        limit
    );
    assert_eq!(
        describe_api_error(Some(&json!({
            "message": limit,
            "errors": { "backup_type": [limit.to_uppercase()] }
        }))),
        limit
    );
    assert_eq!(
        describe_api_error(Some(&json!({
            "message": limit,
            "errors": { "backup_type": [limit], "size": ["is unknown"] }
        }))),
        format!("{limit} backup_type: {limit}; size: is unknown")
    );
}

#[test]
fn describe_api_error_merges_fields_sharing_identical_reasons() {
    let same = "must not be specified if the strategy is not specified.";
    let out = describe_api_error(Some(&json!({
        "message": "Validation failed.",
        "errors": { "replace_id": [same], "strategy": [same] }
    })));
    assert_eq!(
        out,
        format!("Validation failed. replace_id, strategy: {same}")
    );
    // Deduplicated groups count once towards MAX_FIELDS (5).
    let mut many = serde_json::Map::new();
    for i in 0..8 {
        many.insert(format!("field{i}"), json!(["is wrong"]));
    }
    let out_many = describe_api_error(Some(&json!({ "message": "Failed.", "errors": many })));
    assert!(
        out_many.contains("is wrong") && out_many.contains("field0") && out_many.contains("field7"),
        "{out_many}"
    );
    assert!(!out_many.contains("more"), "{out_many}");
}

#[test]
fn describe_api_error_ignores_malformed_errors_shapes() {
    let odds = vec![
        json!(null),
        json!("a string"),
        json!(7),
        json!(true),
        json!([]),
        json!(["x", "y"]),
        json!({}),
        json!({ "name": [] }),
        json!({ "name": [""] }),
        json!({ "name": ["   "] }),
        json!({ "name": null }),
        json!({ "name": 7 }),
        json!({ "name": { "deep": ["x"] } }),
        json!({ "name": [{ "a": 1 }, 7, null] }),
    ];
    for errors in &odds {
        assert_eq!(
            describe_api_error(Some(
                &json!({ "message": "Server not found", "errors": errors })
            )),
            "Server not found"
        );
        assert_eq!(
            describe_api_error(Some(&json!({ "title": "Conflict", "errors": errors }))),
            "Conflict"
        );
        assert_eq!(
            describe_api_error(Some(&json!({ "errors": errors }))),
            "BinaryLane returned an error without a reason."
        );
        let text = describe_api_error(Some(&json!({ "message": "Failed.", "errors": errors })));
        assert!(!text.contains('{') && !text.contains("null"), "{text}");
    }
    assert_eq!(
        describe_api_error(Some(&json!({
            "message": "Failed.",
            "errors": { "name": [{ "a": 1 }, "is required", 7, null], "size": { "deep": ["x"] } }
        }))),
        "Failed. name: is required"
    );
}

#[test]
fn describe_api_error_bounds_length_and_normalizes_whitespace() {
    let mut many = serde_json::Map::new();
    for i in 0..20 {
        many.insert(format!("field{i:02}"), json!([format!("is wrong {i:02}")]));
    }
    let text = describe_api_error(Some(&json!({ "message": "Failed.", "errors": many })));
    assert!(text.contains("and 15 more"), "{text}");
    assert!(!text.contains("field05:"), "{text}");

    let long = describe_api_error(Some(&json!({
        "message": "Failed.",
        "errors": { "name": ["x".repeat(2000)] }
    })));
    assert!(long.chars().count() <= "Failed. ".len() + 301);
    assert!(long.ends_with('…'));

    assert_eq!(
        describe_api_error(Some(&json!({
            "message": "Failed.",
            "errors": { "name": ["is\nrequired \t here"] }
        }))),
        "Failed. name: is required here"
    );
    assert!(
        describe_api_error(Some(&json!({ "errors": many })))
            .chars()
            .count()
            <= 301
    );
}

#[test]
fn api_failure_carries_status_including_empty_body() {
    let with_body = api_failure(Some(&json!({ "message": "No such key" })), Some(404));
    assert_eq!(with_body.message, "No such key");
    assert_eq!(with_body.status, Some(404));

    let empty = api_failure(Some(&json!("")), Some(502));
    assert_eq!(empty.status, Some(502));
    assert!(empty.message.contains("HTTP 502"), "{}", empty.message);

    assert_eq!(api_failure(None, None).status, None);
}

#[test]
fn final_failure_classification_matches_spec() {
    for status in [401, 403, 404] {
        assert!(is_final_failure(&api_failure(
            Some(&json!({ "message": "x" })),
            Some(status)
        )));
    }
    for status in [429, 500, 502, 503] {
        assert!(!is_final_failure(&api_failure(
            Some(&json!({ "message": "x" })),
            Some(status)
        )));
    }
    assert!(!is_final_failure(&ApiError::new("plain", None)));
}

#[test]
fn refuses_token_matches_vpc_delete_exception() {
    let api = "https://api.binarylane.com.au";
    assert!(refuses_token("GET", &format!("{api}/v2/servers"), 401));
    assert!(refuses_token("DELETE", &format!("{api}/v2/vpcs/12"), 401));
    assert!(refuses_token("GET", &format!("{api}/v2/servers"), 403));
    assert!(refuses_token(
        "POST",
        &format!("{api}/v2/servers/5/actions"),
        403
    ));
    assert!(refuses_token("GET", &format!("{api}/v2/vpcs/12"), 403));
    assert!(!refuses_token("DELETE", &format!("{api}/v2/vpcs/12"), 403));
    assert!(!refuses_token("delete", &format!("{api}/v2/vpcs/12/"), 403));
    assert!(!refuses_token(
        "DELETE",
        &format!("{api}/v2/vpcs/12?x=1"),
        403
    ));
    assert!(refuses_token(
        "DELETE",
        &format!("{api}/v2/domains/example.com"),
        403
    ));
    for status in [200, 204, 400, 404, 429, 500] {
        assert!(!refuses_token("GET", &format!("{api}/v2/servers"), status));
    }
}

#[test]
fn null_body_statuses_and_clean_ipc_error() {
    assert_eq!(NULL_BODY_STATUSES, &[204, 205, 304]);
    for &s in NULL_BODY_STATUSES {
        assert!(is_null_body_status(s));
    }
    assert!(!is_null_body_status(200));
    assert_eq!(
        clean_ipc_error(
            "Error invoking remote method 'templates:save': Error: EPERM: operation not permitted, fsync"
        ),
        "EPERM: operation not permitted, fsync"
    );
    assert_eq!(
        clean_ipc_error("Error invoking remote method 'vault:saveProfile': TypeError: bad input"),
        "bad input"
    );
    assert_eq!(
        clean_ipc_error(
            "Error invoking remote method 'x:y': Key generation is restricted to the main window."
        ),
        "Key generation is restricted to the main window."
    );
    assert_eq!(
        clean_ipc_error("Not a wrapped message"),
        "Not a wrapped message"
    );
    assert_eq!(
        clean_ipc_error("Error invoking remote method 'a:b': "),
        "Error invoking remote method 'a:b': "
    );
}

#[test]
fn fetch_all_pages_loads_all_and_fails_on_any_bad_page() {
    let mut calls = Vec::new();
    let all = fetch_all_pages(|page, per_page| {
        calls.push(page);
        let start = ((page - 1) * per_page) as usize;
        let total = 450usize;
        let end = (start + per_page as usize).min(total);
        Ok(PageResult {
            items: (start..end).collect(),
            total: Some(total),
        })
    })
    .unwrap();
    assert_eq!(all.len(), 450);
    assert_eq!(calls, vec![1, 2, 3]);

    let empty: Vec<usize> = fetch_all_pages(|_, _| {
        Ok(PageResult {
            items: vec![],
            total: Some(0),
        })
    })
    .unwrap();
    assert!(empty.is_empty());

    for (fail_page, status) in [(2, 500), (3, 429), (1, 404)] {
        let err = fetch_all_pages(|page, per_page| {
            if page == fail_page {
                return Err(api_failure(
                    Some(&json!({ "message": "boom" })),
                    Some(status),
                ));
            }
            let start = ((page - 1) * per_page) as usize;
            let total = 450usize;
            let end = (start + per_page as usize).min(total);
            Ok(PageResult {
                items: (start..end).collect(),
                total: Some(total),
            })
        })
        .unwrap_err();
        assert_eq!(err.status, Some(status));
    }
}

// ---------------------------------------------------------------------------
// Ported from scripts/test-mutation-isolation.mjs & test-mutation-responses.mjs
// ---------------------------------------------------------------------------

const TOKEN_A: &str = "fictitious-mutation-account-a";
const TOKEN_B: &str = "fictitious-mutation-account-b";
const REFRESH: &str = "/v2/domains/refresh_nameserver_cache";

#[test]
fn mutation_different_credentials_execute_separately_inside_cooldown() {
    let gate = Gate::new();
    let g = Arc::clone(&gate);
    let tr = FakeTransport::new(move |_, _| {
        g.wait();
        Ok(json_resp(204, None))
    });
    let clock = FakeClock::new(10_000);
    let state = SharedTransportState::new();
    let a = make_client(
        TOKEN_A,
        Arc::clone(&tr),
        Arc::clone(&clock),
        Arc::clone(&state),
    );
    let b = make_client(
        TOKEN_B,
        Arc::clone(&tr),
        Arc::clone(&clock),
        Arc::clone(&state),
    );

    let t1 = thread::spawn(move || a.send_raw(HttpMethod::Post, REFRESH, None, None, None));
    wait_until(|| tr.call_count() == 1);
    let tr2 = Arc::clone(&tr);
    let t2 = thread::spawn(move || b.send_raw(HttpMethod::Post, REFRESH, None, None, None));
    wait_until(|| tr2.call_count() == 2);

    gate.open();
    assert_eq!(t1.join().unwrap().unwrap().status, 204);
    assert_eq!(t2.join().unwrap().unwrap().status, 204);
}

#[test]
fn mutation_b_delayed_429_not_replaced_by_a_204() {
    let gate_a = Gate::new();
    let gate_b = Gate::new();
    let ga = Arc::clone(&gate_a);
    let gb = Arc::clone(&gate_b);
    let tr = FakeTransport::new(move |call, _| {
        if call.auth.as_deref() == Some("Bearer fictitious-mutation-account-a") {
            ga.wait();
            Ok(json_resp(204, None))
        } else {
            gb.wait();
            Ok(json_resp(
                429,
                Some(
                    json!({ "title": "Too Many Requests", "status": 429, "detail": "Fixture B refusal" }),
                ),
            ))
        }
    });
    let clock = FakeClock::new(10_000);
    let state = SharedTransportState::new();
    let a = make_client(
        TOKEN_A,
        Arc::clone(&tr),
        Arc::clone(&clock),
        Arc::clone(&state),
    );
    let b = make_client(
        TOKEN_B,
        Arc::clone(&tr),
        Arc::clone(&clock),
        Arc::clone(&state),
    );

    let t1 = thread::spawn(move || a.send_raw(HttpMethod::Post, REFRESH, None, None, None));
    wait_until(|| tr.call_count() == 1);
    clock.advance(1650);
    let t2 = thread::spawn(move || b.send_raw(HttpMethod::Post, REFRESH, None, None, None));
    wait_until(|| tr.call_count() == 2);

    gate_b.open();
    let rb = t2.join().unwrap().unwrap();
    assert_eq!(rb.status, 429);
    assert!(rb.body.contains("Fixture B refusal"));

    gate_a.open();
    assert_eq!(t1.join().unwrap().unwrap().status, 204);
}

#[test]
fn mutation_recreated_clients_retain_cooldown_and_no_raw_tokens_in_keys() {
    let tr = FakeTransport::new(|_, _| Ok(json_resp(204, None)));
    let clock = FakeClock::new(10_000);
    let state = SharedTransportState::new();

    let a1 = make_client(
        TOKEN_A,
        Arc::clone(&tr),
        Arc::clone(&clock),
        Arc::clone(&state),
    );
    assert_eq!(a1.refresh_nameserver_cache(), Ok(()));

    let a2 = make_client(
        &format!("  {TOKEN_A}  "),
        Arc::clone(&tr),
        Arc::clone(&clock),
        Arc::clone(&state),
    );
    let err = a2.refresh_nameserver_cache().unwrap_err();
    assert!(err.is_cooldown_blocked);
    assert_eq!(tr.call_count(), 1);

    let keys = state.mutation_tracking_keys();
    assert!(!keys.is_empty());
    for k in &keys {
        assert!(
            !k.contains(TOKEN_A),
            "raw token leaked into tracking key: {k}"
        );
        assert!(k.split(':').next().unwrap().len() == 64);
    }

    clock.advance(1500);
    assert_eq!(a2.refresh_nameserver_cache(), Ok(()));
    assert_eq!(tr.call_count(), 2);
}

#[test]
fn mutation_pending_requests_coalesce_after_cooldown_and_deliver_independent_responses() {
    let gate = Gate::new();
    let g = Arc::clone(&gate);
    let tr = FakeTransport::new(move |_, _| {
        g.wait();
        Ok(json_resp(200, Some(json!({ "domain": { "id": 9101 } }))))
    });
    let clock = FakeClock::new(10_000);
    let state = SharedTransportState::new();
    let c = make_client(
        TOKEN_A,
        Arc::clone(&tr),
        Arc::clone(&clock),
        Arc::clone(&state),
    );

    let c1 = c.clone();
    let t1 = thread::spawn(move || {
        c1.send_raw(
            HttpMethod::Post,
            "/v2/domains",
            Some("{\"name\":\"a\"}".into()),
            None,
            None,
        )
    });
    wait_until(|| tr.call_count() == 1);

    // After cooldown expires, new identical callers coalesce onto the in-flight leader.
    clock.advance(1650);
    let mut waiters = vec![t1];
    for _ in 0..3 {
        let cx = c.clone();
        waiters.push(thread::spawn(move || {
            cx.send_raw(
                HttpMethod::Post,
                "/v2/domains",
                Some("{\"name\":\"a\"}".into()),
                None,
                None,
            )
        }));
    }
    thread::sleep(Duration::from_millis(20));
    assert_eq!(tr.call_count(), 1);

    gate.open();
    for h in waiters {
        let mut r = h.join().unwrap().unwrap();
        assert_eq!(r.status, 200);
        assert!(r.body.contains("9101"));
        r.headers.insert("x-mutated".to_owned(), "yes".to_owned());
    }
    assert_eq!(state.in_flight_mutation_count(), 0);
    assert_eq!(tr.call_count(), 1);

    // Settled response is NOT cached for the next mutation.
    tr.set_reply(|_, _| Ok(json_resp(200, Some(json!({ "domain": { "id": 9102 } })))));
    clock.advance(1650);
    let next = c
        .send_raw(
            HttpMethod::Post,
            "/v2/domains",
            Some("{\"name\":\"a\"}".into()),
            None,
            None,
        )
        .unwrap();
    assert!(next.body.contains("9102"));
    assert_eq!(tr.call_count(), 2);
}

#[test]
fn mutation_transport_failure_reaches_all_waiters_without_retry() {
    let gate = Gate::new();
    let g = Arc::clone(&gate);
    let tr = FakeTransport::new(move |_, _| {
        g.wait();
        Err(ApiError::transport("Fixture connection lost"))
    });
    let clock = FakeClock::new(10_000);
    let state = SharedTransportState::new();
    let a = make_client(
        TOKEN_A,
        Arc::clone(&tr),
        Arc::clone(&clock),
        Arc::clone(&state),
    );
    let b = make_client(
        TOKEN_B,
        Arc::clone(&tr),
        Arc::clone(&clock),
        Arc::clone(&state),
    );

    let a1 = a.clone();
    let t1 = thread::spawn(move || a1.send_raw(HttpMethod::Post, REFRESH, None, None, None));
    wait_until(|| tr.call_count() == 1);
    clock.advance(1650);
    let a2 = a.clone();
    let t2 = thread::spawn(move || a2.send_raw(HttpMethod::Post, REFRESH, None, None, None));
    thread::sleep(Duration::from_millis(15));
    gate.open();

    assert!(t1.join().unwrap().unwrap_err().is_transport);
    assert!(t2.join().unwrap().unwrap_err().is_transport);
    assert_eq!(tr.call_count(), 1, "failed mutation must never be retried");
    assert_eq!(state.in_flight_mutation_count(), 0);

    // Another credential is never suppressed.
    tr.set_reply(|_, _| Ok(json_resp(204, None)));
    assert_eq!(b.refresh_nameserver_cache(), Ok(()));
    assert_eq!(tr.call_count(), 2);
}

#[test]
fn mutation_auth_header_override_isolates_credentials() {
    let gate = Gate::new();
    let g = Arc::clone(&gate);
    let tr = FakeTransport::new(move |_, _| {
        g.wait();
        Ok(json_resp(204, None))
    });
    let clock = FakeClock::new(10_000);
    let state = SharedTransportState::new();
    let a = make_client(
        TOKEN_A,
        Arc::clone(&tr),
        Arc::clone(&clock),
        Arc::clone(&state),
    );

    let a1 = a.clone();
    let t1 = thread::spawn(move || a1.send_raw(HttpMethod::Post, REFRESH, None, None, None));
    wait_until(|| tr.call_count() == 1);
    let a2 = a.clone();
    let t2 = thread::spawn(move || {
        let mut extra = BTreeMap::new();
        extra.insert("Authorization".to_owned(), format!("Bearer {TOKEN_B}"));
        a2.send_raw(HttpMethod::Post, REFRESH, None, Some(extra), None)
    });
    wait_until(|| tr.call_count() == 2);
    gate.open();
    assert_eq!(t1.join().unwrap().unwrap().status, 204);
    assert_eq!(t2.join().unwrap().unwrap().status, 204);
}

#[test]
fn empty_credentials_fail_locally_with_401_and_no_network_calls() {
    let tr = FakeTransport::new(|_, _| panic!("must not execute"));
    let clock = FakeClock::new(10_000);
    let state = SharedTransportState::new();
    let empty = make_client(
        "   ",
        Arc::clone(&tr),
        Arc::clone(&clock),
        Arc::clone(&state),
    );
    let r = empty
        .send_raw(HttpMethod::Post, REFRESH, None, None, None)
        .unwrap();
    assert_eq!(r.status, 401);
    assert_eq!(tr.call_count(), 0);
    assert!(state.mutation_tracking_keys().is_empty());
}

// ---------------------------------------------------------------------------
// Ported from scripts/test-dns-cache-refresh.mjs
// ---------------------------------------------------------------------------

#[test]
fn dns_cache_refresh_error_statuses_fail_once_and_allow_later_request() {
    for (status, body, needle) in [
        (
            400,
            Some(
                json!({ "title": "Bad Request", "detail": "Fixture validation failed.", "errors": { "domain": ["Fixture domain unavailable."] } }),
            ),
            "Fixture domain unavailable.",
        ),
        (
            429,
            Some(json!({ "detail": "Fixture refresh already in progress." })),
            "Fixture refresh already in progress.",
        ),
        (400, None, "HTTP 400"),
        (429, None, "HTTP 429"),
    ] {
        let tr = FakeTransport::new(move |_, _| Ok(json_resp(status, body.clone())));
        let clock = FakeClock::new(10_000);
        let state = SharedTransportState::new();
        let c = make_client(
            TOKEN_A,
            Arc::clone(&tr),
            Arc::clone(&clock),
            Arc::clone(&state),
        );

        let err = c.refresh_nameserver_cache().unwrap_err();
        assert_eq!(tr.call_count(), 1, "status {status} must not auto-retry");
        assert_eq!(err.status, Some(status));
        assert!(
            err.message.contains(needle),
            "expected {needle:?} in {:?}",
            err.message
        );

        tr.set_reply(|_, _| Ok(json_resp(204, None)));
        clock.advance(1600);
        assert_eq!(c.refresh_nameserver_cache(), Ok(()));
        assert_eq!(tr.call_count(), 2);
    }
}

// ---------------------------------------------------------------------------
// GET deduplication, 429 Retry-After, and transient 5xx backoff
// ---------------------------------------------------------------------------

#[test]
fn concurrent_identical_get_requests_share_one_upstream_call() {
    let gate = Gate::new();
    let g = Arc::clone(&gate);
    let tr = FakeTransport::new(move |_, _| {
        g.wait();
        Ok(json_resp(200, Some(json!({ "regions": [] }))))
    });
    let clock = FakeClock::new(10_000);
    let state = SharedTransportState::new();
    let c = make_client(
        TOKEN_A,
        Arc::clone(&tr),
        Arc::clone(&clock),
        Arc::clone(&state),
    );

    let mut handles = Vec::new();
    for _ in 0..5 {
        let cx = c.clone();
        handles.push(thread::spawn(move || {
            cx.send_raw(HttpMethod::Get, "/v2/regions", None, None, None)
        }));
    }
    wait_until(|| tr.call_count() == 1);
    thread::sleep(Duration::from_millis(25));
    assert_eq!(
        tr.call_count(),
        1,
        "all 5 concurrent GETs must dedup to 1 upstream call"
    );
    gate.open();
    for h in handles {
        assert_eq!(h.join().unwrap().unwrap().status, 200);
    }
    assert_eq!(state.in_flight_read_count(), 0);
}

#[test]
fn get_honors_429_retry_after_and_retries_transient_5xx_only() {
    let tr = FakeTransport::new(|_, idx| match idx {
        0 => {
            let mut r = json_resp(429, Some(json!({ "message": "Rate limited" })));
            r.headers.insert("retry-after".to_owned(), "2".to_owned());
            Ok(r)
        }
        1 => Ok(json_resp(
            503,
            Some(json!({ "message": "Temporarily unavailable" })),
        )),
        _ => Ok(json_resp(200, Some(json!({ "ok": true })))),
    });
    let clock = FakeClock::new(10_000);
    let state = SharedTransportState::new();
    let c = make_client(
        TOKEN_A,
        Arc::clone(&tr),
        Arc::clone(&clock),
        Arc::clone(&state),
    )
    .with_policy(ClientPolicy {
        max_get_retries: 2,
        backoff_base: Duration::from_millis(100),
        max_retry_after: Duration::from_secs(5),
        ..ClientPolicy::default()
    });

    let r = c
        .send_raw(HttpMethod::Get, "/v2/regions", None, None, None)
        .unwrap();
    assert_eq!(r.status, 200);
    assert_eq!(tr.call_count(), 3);
    let sleeps = clock.sleeps();
    assert_eq!(
        sleeps,
        vec![Duration::from_secs(2), Duration::from_millis(200)]
    );

    // 401/403/404 are NEVER retried on GET, and auth callback fires for 401/403.
    let auth_events = Arc::new(Mutex::new(Vec::new()));
    for status in [401, 403, 404] {
        let ae = Arc::clone(&auth_events);
        let tr2 = FakeTransport::new(move |_, _| {
            Ok(json_resp(status, Some(json!({ "message": "nope" }))))
        });
        let c2 = make_client(
            TOKEN_A,
            Arc::clone(&tr2),
            FakeClock::new(0),
            SharedTransportState::new(),
        )
        .on_auth_error(Arc::new(move |s| ae.lock().push(s)));
        let res = c2
            .send_raw(HttpMethod::Get, "/v2/servers", None, None, None)
            .unwrap();
        assert_eq!(res.status, status);
        assert_eq!(tr2.call_count(), 1, "status {status} must not retry");
    }
    assert_eq!(*auth_events.lock(), vec![401, 403]);
    assert_eq!(parse_retry_after_ms("3"), Some(3000));
    assert_eq!(parse_retry_after_ms("0.5"), Some(500));
    assert_eq!(parse_retry_after_ms("invalid"), None);
}

#[test]
fn non_json_response_is_normalized_to_json_message() {
    let tr = FakeTransport::new(|_, _| {
        let mut headers = BTreeMap::new();
        headers.insert("content-type".to_owned(), "text/plain".to_owned());
        Ok(RawResponse {
            status: 502,
            status_text: "Bad Gateway".to_owned(),
            headers,
            body: "Upstream error".to_owned(),
            url: String::new(),
            redirected: false,
        })
    });
    let c = make_client(TOKEN_A, tr, FakeClock::new(0), SharedTransportState::new()).with_policy(
        ClientPolicy {
            max_get_retries: 0,
            ..ClientPolicy::default()
        },
    );
    let r = c
        .send_raw(HttpMethod::Get, "/v2/regions", None, None, None)
        .unwrap();
    assert_eq!(r.header("content-type"), Some("application/json"));
    assert_eq!(r.json_value().unwrap()["message"], "Upstream error");
}

// ---------------------------------------------------------------------------
// Ported from scripts/gui-test/http-retry-fixture.test.mjs (real loopback TCP)
// ---------------------------------------------------------------------------

#[test]
fn loopback_dropped_post_after_execution_is_never_auto_retried() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let executions = Arc::new(AtomicUsize::new(0));
    let drop_first = Arc::new(AtomicBool::new(true));
    let ex = Arc::clone(&executions);
    let df = Arc::clone(&drop_first);

    let srv = thread::spawn(move || {
        for stream in listener.incoming().take(2) {
            let mut s = stream.unwrap();
            let mut buf = [0u8; 4096];
            let _ = s.read(&mut buf);
            ex.fetch_add(1, Ordering::SeqCst);
            if df.swap(false, Ordering::SeqCst) {
                // Simulate lost answer after the backend already executed the request.
                drop(s);
            } else {
                let resp =
                    "HTTP/1.1 204 No Content\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                let _ = s.write_all(resp.as_bytes());
            }
        }
    });

    let c = BinaryLaneClient::new(TOKEN_A)
        .with_base_url(format!("http://{addr}"))
        .with_shared_state(SharedTransportState::new())
        .with_policy(ClientPolicy {
            mutation_cooldown: Duration::from_millis(0),
            ..ClientPolicy::default()
        });

    let first = c.refresh_nameserver_cache();
    assert!(first.is_err());
    assert!(first.unwrap_err().is_transport);
    assert_eq!(
        executions.load(Ordering::SeqCst),
        1,
        "must NOT auto-retry dropped POST"
    );

    // Only a second explicit call creates a second execution.
    assert_eq!(c.refresh_nameserver_cache(), Ok(()));
    assert_eq!(executions.load(Ordering::SeqCst), 2);
    srv.join().unwrap();
}

#[test]
fn loopback_redirect_preserves_final_url_and_coalesces_callers() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let gets = Arc::new(AtomicUsize::new(0));
    let g_count = Arc::clone(&gets);

    let srv = thread::spawn(move || {
        for stream in listener.incoming().take(2) {
            let mut s = stream.unwrap();
            let mut buf = [0u8; 2048];
            let n = s.read(&mut buf).unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]);
            if req.starts_with("GET /redirect ") {
                let resp = "HTTP/1.1 302 Found\r\nLocation: /result\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                let _ = s.write_all(resp.as_bytes());
            } else {
                g_count.fetch_add(1, Ordering::SeqCst);
                thread::sleep(Duration::from_millis(40));
                let body = r#"{"ok":true}"#;
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nX-Fixture: yes\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = s.write_all(resp.as_bytes());
            }
        }
    });

    let c = BinaryLaneClient::new(TOKEN_A)
        .with_base_url(format!("http://{addr}"))
        .with_shared_state(SharedTransportState::new());

    let c1 = c.clone();
    let t1 = thread::spawn(move || c1.send_raw(HttpMethod::Get, "/redirect", None, None, None));
    thread::sleep(Duration::from_millis(10));
    let t2 = thread::spawn(move || c.send_raw(HttpMethod::Get, "/redirect", None, None, None));

    for h in [t1, t2] {
        let r = h.join().unwrap().unwrap();
        assert_eq!(r.status, 200);
        assert!(r.redirected);
        assert!(r.url.ends_with("/result"), "got url={}", r.url);
        assert_eq!(r.header("x-fixture"), Some("yes"));
    }
    assert_eq!(gets.load(Ordering::SeqCst), 1);
    srv.join().unwrap();
}

// ---------------------------------------------------------------------------
// OpenAPI generated schema invariants & action helpers
// ---------------------------------------------------------------------------

#[test]
fn openapi_codegen_covers_all_42_server_actions_and_enforces_strict_fields() {
    assert_eq!(SERVER_ACTION_VARIANT_COUNT, 42);

    // Clearable nullable fields serialize explicit JSON `null`.
    let clear_vpc = serde_json::to_value(ServerActionBody::ChangeNetwork { vpc_id: None }).unwrap();
    assert_eq!(
        clear_vpc,
        json!({ "type": "change_network", "vpc_id": null })
    );

    let clear_partner = serde_json::to_value(ServerActionBody::ChangePartner {
        partner_server_id: None,
    })
    .unwrap();
    assert_eq!(
        clear_partner,
        json!({ "type": "change_partner", "partner_server_id": null })
    );

    let clear_rdns = serde_json::to_value(ServerActionBody::ChangeReverseName {
        ipv4_address: "203.0.113.1".to_owned(),
        reverse_name: None,
    })
    .unwrap();
    assert_eq!(
        clear_rdns,
        json!({ "type": "change_reverse_name", "ipv4_address": "203.0.113.1", "reverse_name": null })
    );

    // Optional keep-current fields omit `None`.
    let sched = serde_json::to_value(ServerActionBody::ChangeBackupSchedule {
        backup_hour_of_day: Some(3),
        backup_day_of_week: None,
        backup_day_of_month: None,
    })
    .unwrap();
    assert_eq!(
        sched,
        json!({ "type": "change_backup_schedule", "backup_hour_of_day": 3 })
    );

    // Unknown fields and unknown actions are rejected on deserialization.
    assert!(
        serde_json::from_value::<ServerActionBody>(
            json!({ "type": "change_partner", "partner_id": 12 })
        )
        .is_err()
    );
    assert!(
        serde_json::from_value::<ServerActionBody>(json!({ "type": "add_disk", "size": 20 }))
            .is_err()
    );
    assert!(
        serde_json::from_value::<ServerActionBody>(json!({ "type": "not_a_real_action" })).is_err()
    );
    assert!(
        serde_json::from_value::<ServerActionBody>(json!({ "type": "enable_rescue_mode" }))
            .is_err()
    );

    // Accepted exception works through UnpublishedActionBody / SubmittableActionBody.
    let rescue = UnpublishedActionBody::EnableRescueMode;
    assert_eq!(
        serde_json::to_value(rescue).unwrap(),
        json!({ "type": "enable_rescue_mode" })
    );
    let sub: SubmittableActionBody = rescue.into();
    assert_eq!(sub.action_type(), "enable_rescue_mode");

    // Firewall request rejects misspelled fields.
    assert!(
        serde_json::from_value::<AdvancedFirewallRuleRequest>(json!({
            "source_address": ["0.0.0.0/0"],
            "destination_addresses": ["0.0.0.0/0"],
            "protocol": "tcp",
            "action": "accept"
        }))
        .is_err()
    );
    let valid_rule = AdvancedFirewallRuleRequest {
        source_addresses: vec!["0.0.0.0/0".into()],
        destination_addresses: vec!["0.0.0.0/0".into()],
        destination_ports: Some(vec!["443".into()]),
        protocol: AdvancedFirewallRuleProtocol::Tcp,
        action: AdvancedFirewallRuleAction::Accept,
        description: Some("HTTPS".into()),
    };
    assert!(serde_json::to_value(valid_rule).is_ok());

    // IntOrString round-trips ints and strings.
    assert_eq!(
        serde_json::from_value::<IntOrString>(json!(101)).unwrap(),
        IntOrString::Int(101)
    );
    assert_eq!(
        serde_json::from_value::<IntOrString>(json!("ubuntu-24.04")).unwrap(),
        IntOrString::String("ubuntu-24.04".into())
    );
}

#[test]
fn read_queued_action_and_action_failure_helpers() {
    let ok_200 = json_resp(
        200,
        Some(json!({ "action": sample_action(73001, ActionStatus::InProgress) })),
    );
    assert_eq!(
        read_queued_action("reboot", &ok_200).unwrap().unwrap().id,
        73001
    );

    let ok_202 = json_resp(202, None);
    assert!(read_queued_action("rename", &ok_202).unwrap().is_none());

    let bad_200 = json_resp(200, Some(json!({})));
    assert!(read_queued_action("reboot", &bad_200).is_err());

    let mut failed = sample_action(73002, ActionStatus::Errored);
    assert_eq!(describe_action_failure(&failed), None);
    assert_eq!(action_failure_message("ping", &failed), "\"ping\" errored");
    failed.error_message = Some("  host unreachable  ".into());
    assert_eq!(describe_action_failure(&failed), Some("host unreachable"));
    assert_eq!(
        action_failure_message("ping", &failed),
        "\"ping\" errored: host unreachable"
    );

    assert!(matches!(
        classify_action(&failed),
        Some(SettledAction::Errored(_))
    ));
    let mut blocked = sample_action(73003, ActionStatus::InProgress);
    blocked.blocking_invoice_id = Some(4001);
    assert!(matches!(
        classify_action(&blocked),
        Some(SettledAction::BlockedByInvoice(_))
    ));
}

#[test]
fn diagnostic_action_runs_without_confirmation_token() {
    let tr = FakeTransport::new(|call, idx| {
        if call.method == HttpMethod::Post {
            assert!(call.body.as_deref().unwrap().contains("\"type\":\"ping\""));
            Ok(json_resp(
                200,
                Some(json!({ "action": sample_action(8801, ActionStatus::InProgress) })),
            ))
        } else {
            let status = if idx >= 1 {
                ActionStatus::Completed
            } else {
                ActionStatus::InProgress
            };
            Ok(json_resp(
                200,
                Some(json!({ "action": sample_action(8801, status) })),
            ))
        }
    });
    let c = make_client(TOKEN_A, tr, FakeClock::new(0), SharedTransportState::new());
    let queued = c.submit_diagnostic(9001, DiagnosticAction::Ping).unwrap();
    let settled = c
        .poll_action_to_settled(
            queued.id,
            PollActionOptions {
                initial: Some(queued),
                timeout: Some(Duration::from_secs(5)),
                interval: Duration::from_millis(1),
            },
        )
        .unwrap();
    assert!(matches!(settled, SettledAction::Completed(_)));
}

// ---------------------------------------------------------------------------
// Integration test against scripts/gui-test/mock.mjs (fictitious token only)
// ---------------------------------------------------------------------------

struct MockServer {
    child: std::process::Child,
    base_url: String,
    token: String,
}

impl MockServer {
    fn start() -> Option<Self> {
        let mock_script = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../scripts/gui-test/mock.mjs");
        if !mock_script.exists() {
            return None;
        }
        // Pick an ephemeral free port.
        let listener = TcpListener::bind("127.0.0.1:0").ok()?;
        let port = listener.local_addr().ok()?.port();
        drop(listener);

        let token = "fictitious-rust-integration-token".to_owned();
        let child = std::process::Command::new("node")
            .arg(&mock_script)
            .env("HTTP", "1")
            .env("PORT", port.to_string())
            .env("MOCK_TOKEN", &token)
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn()
            .ok()?;

        let base_url = format!("http://127.0.0.1:{port}");
        // Wait up to 10s for the mock server to accept TCP connections on busy CI runners.
        for _ in 0..500 {
            if std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() {
                return Some(Self {
                    child,
                    base_url,
                    token,
                });
            }
            thread::sleep(Duration::from_millis(20));
        }
        let mut child = child;
        let _ = child.kill();
        let _ = child.wait();
        panic!("mock.mjs failed to start on port {port}");
    }
}

impl Drop for MockServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn integration_against_gui_test_mock_server() {
    let Some(mock) = MockServer::start() else {
        eprintln!("skipping mock.mjs integration test (node or script unavailable)");
        return;
    };
    let c = BinaryLaneClient::new(&mock.token)
        .with_base_url(&mock.base_url)
        .with_shared_state(SharedTransportState::new());

    let account = c.get_account().unwrap();
    assert_eq!(account.email, "operator@example.com");

    let balance = c.get_balance().unwrap();
    assert!(balance.available_credit > 0.0);

    let inv_page = c.get_invoices(1, 20).unwrap();
    assert_eq!(inv_page.total, 27);
    assert_eq!(inv_page.invoices.len(), 20);
    assert!(c.get_unpaid_invoices().unwrap().is_empty());

    // All 24/24 endpoints served by unmodified `scripts/gui-test/mock.mjs` deserialize cleanly.
    let servers = c.list_servers().unwrap();
    assert!(
        servers.len() >= 20,
        "expected >= 20 servers, got {}",
        servers.len()
    );
    let s0 = c.get_server(servers[0].id).unwrap();
    assert_eq!(s0.id, servers[0].id);

    assert!(!c.get_firewall_rules(s0.id).unwrap().is_empty());
    assert!(!c.get_server_threshold_alerts(s0.id).unwrap().is_empty());
    assert!(c.get_fleet_threshold_alerts().unwrap().is_empty());
    assert!(c.get_server_user_data(s0.id).unwrap().is_some());
    assert!(c.get_server_console(s0.id).unwrap().width > 0);
    assert!(!c.list_server_backups(s0.id).unwrap().is_empty());
    assert!(c.get_latest_sample_set(s0.id).unwrap().is_some());
    let samples = c
        .get_sample_sets(s0.id, &SampleSetsQuery::default())
        .unwrap();
    assert!(!samples.is_empty());

    assert!(!c.list_data_usages().unwrap().is_empty());
    assert!(!c.list_sizes(&SizesFilter::default()).unwrap().is_empty());
    assert!(!c.list_regions().unwrap().is_empty());
    assert!(!c.list_images(None).unwrap().is_empty());
    assert!(!c.list_os_software("windows-2022").unwrap().is_empty());
    assert!(c.list_os_software("no-such-os").unwrap().is_empty());

    let vpcs = c.list_vpcs().unwrap();
    assert!(!vpcs.is_empty());
    assert!(!c.list_vpc_members(vpcs[0].id).unwrap().is_empty());

    let lbs = c.list_load_balancers().unwrap();
    assert!(!lbs.is_empty());
    assert_eq!(c.get_load_balancer(lbs[0].id).unwrap().id, lbs[0].id);

    let domains = c.list_domains().unwrap();
    assert!(!domains.is_empty());
    assert!(!c.get_local_nameservers().unwrap().is_empty());
    assert!(!c.list_domain_records(&domains[0].name).unwrap().is_empty());
    assert!(!c.list_ssh_keys().unwrap().is_empty());
    assert_eq!(c.refresh_nameserver_cache(), Ok(()));

    // Diagnostic action requires no confirm token.
    let ping = c.submit_diagnostic(s0.id, DiagnosticAction::Ping).unwrap();
    assert!(ping.id > 0);
}
