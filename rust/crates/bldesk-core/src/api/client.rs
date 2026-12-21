//! Blocking HTTP transport for the BinaryLane API (`ureq` 3.6 + `rustls` ring provider).
//!
//! Safety and reliability guarantees (ported from `src/renderer/src/api/client.ts`):
//! - Empty credentials return HTTP 401 locally before hashing or sending a request.
//! - Credential tracking keys use a pure-Rust SHA-256 digest of `[clean_token, auth_override]`;
//!   raw tokens and `Authorization` headers are never stored in maps, keys, or warnings.
//! - **In-flight GET deduplication:** identical concurrent GETs share one upstream call; every
//!   waiter receives its own cloned [`RawResponse`].
//! - **Rate-limit & transient backoff (GET/HEAD only):** honors `429 Retry-After` and performs
//!   bounded exponential backoff on transient 5xx / transport failures. Final failures
//!   (401/403/404) are returned immediately.
//! - **Non-idempotent mutations (POST/PUT/PATCH/DELETE):** NEVER retried automatically.
//!   Identical submissions inside the 1500 ms cooldown window are rejected locally; identical
//!   submissions that arrive after cooldown while still in flight coalesce onto the single
//!   pending upstream call (matching `test-mutation-isolation.mjs` and
//!   `test-mutation-responses.mjs`).
//! - **Token refusal signal:** invokes the configured callback whenever [`refuses_token`] is true.

use crate::api::errors::{ApiError, is_null_body_status, parse_retry_after_ms, refuses_token};
use parking_lot::{Condvar, Mutex};
use serde_json::Value;
use std::collections::BTreeMap;
use std::io::Read;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use ureq::ResponseExt;

/// Default BinaryLane public API origin.
pub const DEFAULT_BASE_URL: &str = "https://api.binarylane.com.au";

/// Debounce window for identical mutations per credential scope (matches `client.ts`).
pub const MUTATION_COOLDOWN: Duration = Duration::from_millis(1500);

/// Default per-request HTTP timeout.
pub const DEFAULT_REQUEST_TIMEOUT: Duration = Duration::from_secs(20);

/// Default maximum retries for idempotent GET/HEAD requests on transient errors.
pub const DEFAULT_MAX_GET_RETRIES: u32 = 2;

/// Default base backoff delay for idempotent GET/HEAD retries.
pub const DEFAULT_BACKOFF_BASE: Duration = Duration::from_millis(200);

/// Default upper bound on honoring a `Retry-After` header.
pub const DEFAULT_MAX_RETRY_AFTER: Duration = Duration::from_secs(10);

/// Canonical HTTP method used across transport and guards.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HttpMethod {
    /// Idempotent read.
    Get,
    /// Idempotent header-only read.
    Head,
    /// Non-idempotent creation / action submission.
    Post,
    /// Non-idempotent replacement.
    Put,
    /// Non-idempotent partial update.
    Patch,
    /// Non-idempotent removal.
    Delete,
}

impl HttpMethod {
    /// Uppercase HTTP verb string.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Head => "HEAD",
            Self::Post => "POST",
            Self::Put => "PUT",
            Self::Patch => "PATCH",
            Self::Delete => "DELETE",
        }
    }

    /// Whether the method is a read-only idempotent request eligible for dedup and retries.
    pub fn is_read(&self) -> bool {
        matches!(self, Self::Get | Self::Head)
    }

    /// Whether the method is a mutation subject to cooldown, coalescing, and no-auto-retry.
    pub fn is_mutation(&self) -> bool {
        !self.is_read()
    }
}

/// Outgoing HTTP request sent through a [`Transport`].
#[derive(Debug, Clone)]
pub struct RawRequest {
    /// HTTP method.
    pub method: HttpMethod,
    /// Full URL including query parameters.
    pub url: String,
    /// Request headers (lowercase keys recommended).
    pub headers: BTreeMap<String, String>,
    /// Optional raw body bytes (typically UTF-8 JSON).
    pub body: Option<String>,
    /// Optional per-request timeout override.
    pub timeout: Option<Duration>,
}

/// Owned HTTP response returned by a [`Transport`], safe to clone for coalesced callers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawResponse {
    /// HTTP status code.
    pub status: u16,
    /// HTTP reason phrase, if any.
    pub status_text: String,
    /// Response headers (lowercase keys).
    pub headers: BTreeMap<String, String>,
    /// Raw response body text (empty for null-body statuses 204/205/304).
    pub body: String,
    /// Final URL after any redirects.
    pub url: String,
    /// Whether the response followed at least one redirect.
    pub redirected: bool,
}

impl RawResponse {
    /// Returns `true` for 2xx status codes.
    pub fn is_ok(&self) -> bool {
        (200..300).contains(&self.status)
    }

    /// Look up a response header case-insensitively.
    pub fn header(&self, name: &str) -> Option<&str> {
        let lower = name.to_ascii_lowercase();
        self.headers
            .iter()
            .find(|(k, _)| k.to_ascii_lowercase() == lower)
            .map(|(_, v)| v.as_str())
    }

    /// Parse body as JSON, returning `None` when empty.
    pub fn json_value(&self) -> Option<Value> {
        if self.body.trim().is_empty() {
            return None;
        }
        serde_json::from_str(&self.body).ok()
    }

    /// Parse `Retry-After` header into milliseconds, if present.
    pub fn retry_after_ms(&self) -> Option<u64> {
        self.header("retry-after").and_then(parse_retry_after_ms)
    }
}

/// Pluggable blocking HTTP transport (production uses [`UreqTransport`]; tests inject fakes).
pub trait Transport: Send + Sync {
    /// Execute a single HTTP request with NO internal retries.
    fn execute(&self, request: &RawRequest) -> Result<RawResponse, ApiError>;
}

/// Pluggable clock and sleep hook (production uses [`SystemClock`]; tests control time).
pub trait Clock: Send + Sync {
    /// Current monotonic-ish timestamp in milliseconds.
    fn now_ms(&self) -> u64;
    /// Pause the calling thread for `duration` (tests may record and no-op).
    fn sleep(&self, duration: Duration);
}

/// Real wall/monotonic clock using `std`.
#[derive(Debug, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now_ms(&self) -> u64 {
        static START: OnceLock<Instant> = OnceLock::new();
        let start = *START.get_or_init(Instant::now);
        start.elapsed().as_millis() as u64
    }

    fn sleep(&self, duration: Duration) {
        if !duration.is_zero() {
            std::thread::sleep(duration);
        }
    }
}

/// Returns current Unix epoch milliseconds (helper for timestamp comparisons).
pub fn unix_now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Production blocking HTTP transport backed by `ureq` 3.6 + `rustls` (`ring`).
#[derive(Debug, Clone)]
pub struct UreqTransport {
    agent: ureq::Agent,
}

impl UreqTransport {
    /// Construct a new `UreqTransport` with the given default per-request timeout.
    pub fn new(timeout: Duration) -> Self {
        // `rustls` 0.23.49 deprecates `ring::default_provider` in favour of post-quantum
        // providers (e.g. aws-lc-rs), which require cmake/clang. `bldesk-core` intentionally
        // pins `ring` (see Cargo.toml) to keep the build pure-Rust/gcc-only.
        #[allow(deprecated)]
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let tls = ureq::tls::TlsConfig::builder()
            .unversioned_rustls_crypto_provider(provider)
            .build();
        let config = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .tls_config(tls)
            .timeout_global(Some(timeout))
            // Keep default redirect auth header stripping so bearer tokens never leak cross-origin.
            .max_redirects(5)
            .build();
        Self {
            agent: ureq::Agent::new_with_config(config),
        }
    }
}

impl Default for UreqTransport {
    fn default() -> Self {
        Self::new(DEFAULT_REQUEST_TIMEOUT)
    }
}

impl Transport for UreqTransport {
    fn execute(&self, request: &RawRequest) -> Result<RawResponse, ApiError> {
        let result = match request.method {
            HttpMethod::Get => {
                let mut req = self.agent.get(&request.url);
                for (k, v) in &request.headers {
                    req = req.header(k.as_str(), v.as_str());
                }
                if let Some(t) = request.timeout {
                    req = req.config().timeout_global(Some(t)).build();
                }
                req.call()
            }
            HttpMethod::Head => {
                let mut req = self.agent.head(&request.url);
                for (k, v) in &request.headers {
                    req = req.header(k.as_str(), v.as_str());
                }
                if let Some(t) = request.timeout {
                    req = req.config().timeout_global(Some(t)).build();
                }
                req.call()
            }
            HttpMethod::Post => {
                let mut req = self.agent.post(&request.url);
                for (k, v) in &request.headers {
                    req = req.header(k.as_str(), v.as_str());
                }
                if let Some(t) = request.timeout {
                    req = req.config().timeout_global(Some(t)).build();
                }
                match &request.body {
                    Some(body) => req.send(body.as_str()),
                    None => req.send_empty(),
                }
            }
            HttpMethod::Put => {
                let mut req = self.agent.put(&request.url);
                for (k, v) in &request.headers {
                    req = req.header(k.as_str(), v.as_str());
                }
                if let Some(t) = request.timeout {
                    req = req.config().timeout_global(Some(t)).build();
                }
                match &request.body {
                    Some(body) => req.send(body.as_str()),
                    None => req.send_empty(),
                }
            }
            HttpMethod::Patch => {
                let mut req = self.agent.patch(&request.url);
                for (k, v) in &request.headers {
                    req = req.header(k.as_str(), v.as_str());
                }
                if let Some(t) = request.timeout {
                    req = req.config().timeout_global(Some(t)).build();
                }
                match &request.body {
                    Some(body) => req.send(body.as_str()),
                    None => req.send_empty(),
                }
            }
            HttpMethod::Delete => {
                let req = self.agent.delete(&request.url);
                let mut req = req;
                for (k, v) in &request.headers {
                    req = req.header(k.as_str(), v.as_str());
                }
                if let Some(t) = request.timeout {
                    req = req.config().timeout_global(Some(t)).build();
                }
                match &request.body {
                    Some(body) => req.force_send_body().send(body.as_str()),
                    None => req.call(),
                }
            }
        };

        let mut response = result.map_err(|err| map_ureq_error(request.method, err))?;
        let status = response.status().as_u16();
        let status_text = response
            .status()
            .canonical_reason()
            .unwrap_or("")
            .to_owned();
        let mut headers = BTreeMap::new();
        for (name, value) in response.headers() {
            if let Ok(v) = value.to_str() {
                headers.insert(name.as_str().to_ascii_lowercase(), v.to_owned());
            }
        }
        let final_url = response
            .headers()
            .get("x-final-url")
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned)
            .unwrap_or_else(|| {
                // ureq 3.x exposes the effective URI via response extension or leaves request URL.
                response.get_uri().to_string()
            });
        let redirected = !final_url.is_empty() && final_url != request.url;

        let body = if is_null_body_status(status) || request.method == HttpMethod::Head {
            String::new()
        } else {
            let mut text = String::new();
            response
                .body_mut()
                .as_reader()
                .take(32 * 1024 * 1024)
                .read_to_string(&mut text)
                .map_err(|err| {
                    ApiError::transport(format!("Failed reading response body: {err}"))
                })?;
            text
        };

        Ok(RawResponse {
            status,
            status_text,
            headers,
            body,
            url: final_url,
            redirected,
        })
    }
}

fn map_ureq_error(method: HttpMethod, err: ureq::Error) -> ApiError {
    if method.is_read() {
        ApiError::transport(format!("No response from BinaryLane. ({err})"))
    } else {
        ApiError::transport(
            "No response from BinaryLane. If this request changed anything, it may or may not have gone through; check before trying again.",
        )
    }
}

/// Normalize non-JSON responses (excluding null-body statuses 204/205/304) into JSON
/// `{ "message": ... }` matching `safeNormalizeResponse` in `client.ts`.
pub fn normalize_response(mut response: RawResponse) -> RawResponse {
    if is_null_body_status(response.status) {
        response.body.clear();
        return response;
    }
    let content_type = response
        .header("content-type")
        .unwrap_or("")
        .to_ascii_lowercase();
    if content_type.contains("application/json") {
        return response;
    }
    let parsed: Value = match serde_json::from_str::<Value>(&response.body) {
        Ok(v) => v,
        Err(_) => {
            let msg = if !response.body.trim().is_empty() {
                response.body.clone()
            } else if !response.status_text.is_empty() {
                format!("HTTP {} {}", response.status, response.status_text)
            } else {
                format!("HTTP {}", response.status)
            };
            serde_json::json!({ "message": msg })
        }
    };
    response.body = parsed.to_string();
    response
        .headers
        .insert("content-type".to_owned(), "application/json".to_owned());
    response
}

/// Result slot shared by one leader and zero or more coalesced waiters.
struct PendingSlot {
    outcome: Mutex<Option<Result<RawResponse, ApiError>>>,
    done: Condvar,
}

impl PendingSlot {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            outcome: Mutex::new(None),
            done: Condvar::new(),
        })
    }

    fn complete(&self, result: Result<RawResponse, ApiError>) {
        let mut guard = self.outcome.lock();
        *guard = Some(result);
        self.done.notify_all();
    }

    fn wait(&self) -> Result<RawResponse, ApiError> {
        let mut guard = self.outcome.lock();
        while guard.is_none() {
            self.done.wait(&mut guard);
        }
        guard
            .clone()
            .unwrap_or_else(|| Err(ApiError::transport("In-flight request aborted.")))
    }
}

/// Guard ensuring an in-flight map entry is always removed and waiters woken even on panic.
struct InFlightGuard<'a> {
    map: &'a Mutex<BTreeMap<String, Arc<PendingSlot>>>,
    key: String,
    slot: Arc<PendingSlot>,
    completed: bool,
}

impl<'a> InFlightGuard<'a> {
    fn finish(mut self, result: Result<RawResponse, ApiError>) -> Result<RawResponse, ApiError> {
        self.map.lock().remove(&self.key);
        self.slot.complete(result.clone());
        self.completed = true;
        result
    }
}

impl Drop for InFlightGuard<'_> {
    fn drop(&mut self) {
        if !self.completed {
            self.map.lock().remove(&self.key);
            self.slot
                .complete(Err(ApiError::transport("In-flight request cancelled.")));
        }
    }
}

/// Shared deduplication and cooldown tracking state across clients sharing the same credential.
///
/// Tracking map keys always use a SHA-256 hex digest of `[clean_token, auth_header_override]`;
/// raw credentials are never retained.
#[derive(Default)]
pub struct SharedTransportState {
    in_flight_reads: Mutex<BTreeMap<String, Arc<PendingSlot>>>,
    in_flight_mutations: Mutex<BTreeMap<String, Arc<PendingSlot>>>,
    recent_mutations: Mutex<BTreeMap<String, u64>>,
}

impl SharedTransportState {
    /// Create an isolated tracking state (useful in tests).
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// Process-wide shared tracking state used by `BinaryLaneClient::new`.
    pub fn global() -> Arc<Self> {
        static GLOBAL: OnceLock<Arc<SharedTransportState>> = OnceLock::new();
        Arc::clone(GLOBAL.get_or_init(Self::new))
    }

    /// Inspect current number of active in-flight read requests.
    pub fn in_flight_read_count(&self) -> usize {
        self.in_flight_reads.lock().len()
    }

    /// Inspect current number of active in-flight mutation requests.
    pub fn in_flight_mutation_count(&self) -> usize {
        self.in_flight_mutations.lock().len()
    }

    /// Snapshot all current mutation tracking keys (for tests verifying no raw tokens leak).
    pub fn mutation_tracking_keys(&self) -> Vec<String> {
        let mut keys: Vec<String> = self.recent_mutations.lock().keys().cloned().collect();
        for k in self.in_flight_mutations.lock().keys() {
            if !keys.contains(k) {
                keys.push(k.clone());
            }
        }
        keys
    }
}

/// Retry and cooldown policy configuration.
#[derive(Debug, Clone)]
pub struct ClientPolicy {
    /// Cooldown window blocking duplicate identical mutations.
    pub mutation_cooldown: Duration,
    /// Maximum retries for idempotent GET/HEAD requests on 429/5xx/transport failure.
    pub max_get_retries: u32,
    /// Base delay for exponential backoff on GET/HEAD retries.
    pub backoff_base: Duration,
    /// Upper cap on honoring a `Retry-After` response header.
    pub max_retry_after: Duration,
    /// Default request timeout.
    pub request_timeout: Duration,
}

impl Default for ClientPolicy {
    fn default() -> Self {
        Self {
            mutation_cooldown: MUTATION_COOLDOWN,
            max_get_retries: DEFAULT_MAX_GET_RETRIES,
            backoff_base: DEFAULT_BACKOFF_BASE,
            max_retry_after: DEFAULT_MAX_RETRY_AFTER,
            request_timeout: DEFAULT_REQUEST_TIMEOUT,
        }
    }
}

/// Auth-error callback invoked whenever [`refuses_token`] returns `true`.
pub type AuthErrorCallback = Arc<dyn Fn(u16) + Send + Sync>;

/// Typed, blocking BinaryLane API client with GET deduplication, bounded GET retry,
/// mutation isolation/cooldown, and unforgeable confirmation guards (see `endpoints.rs`).
#[derive(Clone)]
pub struct BinaryLaneClient {
    base_url: String,
    token: String,
    transport: Arc<dyn Transport>,
    clock: Arc<dyn Clock>,
    state: Arc<SharedTransportState>,
    policy: ClientPolicy,
    on_auth_error: Option<AuthErrorCallback>,
}

impl std::fmt::Debug for BinaryLaneClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BinaryLaneClient")
            .field("base_url", &self.base_url)
            .field("has_token", &!self.token.is_empty())
            .field("policy", &self.policy)
            .finish_non_exhaustive()
    }
}

impl BinaryLaneClient {
    /// Create a client targeting [`DEFAULT_BASE_URL`] with the production `ureq` transport
    /// and shared process-wide deduplication/cooldown state.
    pub fn new(token: impl Into<String>) -> Self {
        let policy = ClientPolicy::default();
        Self {
            base_url: DEFAULT_BASE_URL.to_owned(),
            token: token.into().trim().to_owned(),
            transport: Arc::new(UreqTransport::new(policy.request_timeout)),
            clock: Arc::new(SystemClock),
            state: SharedTransportState::global(),
            policy,
            on_auth_error: None,
        }
    }

    /// Override the API base URL (e.g. for loopback mock servers in tests).
    pub fn with_base_url(mut self, base_url: impl Into<String>) -> Self {
        self.base_url = base_url.into().trim_end_matches('/').to_owned();
        self
    }

    /// Inject a custom [`Transport`].
    pub fn with_transport(mut self, transport: Arc<dyn Transport>) -> Self {
        self.transport = transport;
        self
    }

    /// Inject a custom [`Clock`].
    pub fn with_clock(mut self, clock: Arc<dyn Clock>) -> Self {
        self.clock = clock;
        self
    }

    /// Inject an isolated [`SharedTransportState`].
    pub fn with_shared_state(mut self, state: Arc<SharedTransportState>) -> Self {
        self.state = state;
        self
    }

    /// Override retry/cooldown/timeout policy.
    pub fn with_policy(mut self, policy: ClientPolicy) -> Self {
        self.policy = policy;
        self
    }

    /// Register a callback invoked when a response indicates the token is refused (401, or 403
    /// except `DELETE /v2/vpcs/{id}`).
    pub fn on_auth_error(mut self, callback: AuthErrorCallback) -> Self {
        self.on_auth_error = Some(callback);
        self
    }

    /// The configured base URL.
    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    /// Whether a non-empty API token is configured.
    pub fn has_token(&self) -> bool {
        !self.token.is_empty()
    }

    /// Access the shared deduplication/cooldown state.
    pub fn shared_state(&self) -> &SharedTransportState {
        &self.state
    }

    /// Build a full URL from a path (e.g. `"/v2/servers"`).
    pub fn url(&self, path: &str) -> String {
        if path.starts_with("http://") || path.starts_with("https://") {
            path.to_owned()
        } else if path.starts_with('/') {
            format!("{}{path}", self.base_url)
        } else {
            format!("{}/{path}", self.base_url)
        }
    }

    /// Execute a raw request through the deduplication, cooldown, retry, and normalization layer.
    ///
    /// Crate-private: external callers MUST go through typed methods in `endpoints.rs`, which
    /// enforce confirmation tokens on every mutating call.
    pub(crate) fn send_raw(
        &self,
        method: HttpMethod,
        path_or_url: &str,
        body: Option<String>,
        extra_headers: Option<BTreeMap<String, String>>,
        timeout: Option<Duration>,
    ) -> Result<RawResponse, ApiError> {
        // Empty credentials fail immediately with 401 before hashing or network I/O.
        if self.token.is_empty() {
            return Ok(RawResponse {
                status: 401,
                status_text: "Unauthorized".to_owned(),
                headers: BTreeMap::from([(
                    "content-type".to_owned(),
                    "application/json".to_owned(),
                )]),
                body: serde_json::json!({ "message": "No API token configured." }).to_string(),
                url: self.url(path_or_url),
                redirected: false,
            });
        }

        let url = self.url(path_or_url);
        let mut headers = BTreeMap::new();
        headers.insert("authorization".to_owned(), format!("Bearer {}", self.token));
        headers.insert("content-type".to_owned(), "application/json".to_owned());
        headers.insert("accept".to_owned(), "application/json".to_owned());

        let mut auth_override: Option<String> = None;
        if let Some(extra) = extra_headers {
            for (k, v) in extra {
                let lower = k.to_ascii_lowercase();
                if lower == "authorization" {
                    auth_override = Some(v.clone());
                }
                headers.insert(lower, v);
            }
        }

        let request = RawRequest {
            method,
            url: url.clone(),
            headers,
            body,
            timeout,
        };

        let scope = credential_scope(&self.token, auth_override.as_deref());

        if method.is_read() {
            let key = format!("{scope}:{}:{url}", method.as_str());
            self.send_read_deduped(key, &request)
        } else {
            let body_part = request.body.as_deref().unwrap_or("");
            let key = format!("{scope}:{}:{url}:{body_part}", method.as_str());
            self.send_mutation_guarded(key, &request)
        }
    }

    fn send_read_deduped(
        &self,
        key: String,
        request: &RawRequest,
    ) -> Result<RawResponse, ApiError> {
        let (slot, is_leader) = {
            let mut map = self.state.in_flight_reads.lock();
            if let Some(existing) = map.get(&key) {
                (Arc::clone(existing), false)
            } else {
                let slot = PendingSlot::new();
                map.insert(key.clone(), Arc::clone(&slot));
                (slot, true)
            }
        };

        if !is_leader {
            return slot.wait();
        }

        let guard = InFlightGuard {
            map: &self.state.in_flight_reads,
            key,
            slot,
            completed: false,
        };
        let result = self.execute_read_with_retry(request);
        guard.finish(result)
    }

    fn execute_read_with_retry(&self, request: &RawRequest) -> Result<RawResponse, ApiError> {
        let mut attempt: u32 = 0;
        loop {
            match self.transport.execute(request) {
                Ok(raw) => {
                    let response = normalize_response(raw);
                    if refuses_token(request.method.as_str(), &request.url, response.status) {
                        if let Some(cb) = &self.on_auth_error {
                            cb(response.status);
                        }
                        return Ok(response);
                    }
                    let should_retry = (response.status == 429
                        || matches!(response.status, 500 | 502 | 503 | 504))
                        && attempt < self.policy.max_get_retries;
                    if !should_retry {
                        return Ok(response);
                    }
                    let delay = response
                        .retry_after_ms()
                        .map(Duration::from_millis)
                        .map(|d| d.min(self.policy.max_retry_after))
                        .unwrap_or_else(|| self.backoff_delay(attempt));
                    self.clock.sleep(delay);
                    attempt += 1;
                }
                Err(err) => {
                    if attempt >= self.policy.max_get_retries || err.is_final_failure() {
                        return Err(err);
                    }
                    let delay = self.backoff_delay(attempt);
                    self.clock.sleep(delay);
                    attempt += 1;
                }
            }
        }
    }

    fn backoff_delay(&self, attempt: u32) -> Duration {
        let factor = 1u32.checked_shl(attempt).unwrap_or(u32::MAX);
        self.policy
            .backoff_base
            .saturating_mul(factor)
            .min(self.policy.max_retry_after)
    }

    fn send_mutation_guarded(
        &self,
        key: String,
        request: &RawRequest,
    ) -> Result<RawResponse, ApiError> {
        let cooldown_ms = self.policy.mutation_cooldown.as_millis() as u64;
        let now = self.clock.now_ms();

        let (slot, is_leader) = {
            let mut recent = self.state.recent_mutations.lock();
            if let Some(&last_sent) = recent.get(&key)
                && now.saturating_sub(last_sent) < cooldown_ms
            {
                return Err(ApiError::cooldown_blocked());
            }

            let mut in_flight = self.state.in_flight_mutations.lock();
            if let Some(existing) = in_flight.get(&key) {
                (Arc::clone(existing), false)
            } else {
                recent.insert(key.clone(), now);
                let slot = PendingSlot::new();
                in_flight.insert(key.clone(), Arc::clone(&slot));
                (slot, true)
            }
        };

        if !is_leader {
            return slot.wait();
        }

        let guard = InFlightGuard {
            map: &self.state.in_flight_mutations,
            key,
            slot,
            completed: false,
        };

        // Mutations are NEVER blindly retried: a lost response may already have executed server-side.
        let result = self.transport.execute(request).map(|raw| {
            let response = normalize_response(raw);
            if refuses_token(request.method.as_str(), &request.url, response.status)
                && let Some(cb) = &self.on_auth_error
            {
                cb(response.status);
            }
            response
        });
        guard.finish(result)
    }
}

/// Compute a 64-character lowercase hex SHA-256 fingerprint of `[clean_token, auth_override]`.
///
/// Mirrors `client.ts`: `JSON.stringify([cleanToken, req.headers.authorization ?? null])`.
pub(crate) fn credential_scope(clean_token: &str, auth_override: Option<&str>) -> String {
    let identity = serde_json::json!([clean_token, auth_override]).to_string();
    sha256_hex(identity.as_bytes())
}

/// Minimal pure-Rust SHA-256 (FIPS 180-4) so `bldesk-core` avoids adding a crypto crate
/// solely for credential-scope hashing.
pub(crate) fn sha256_hex(input: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a_2f98,
        0x7137_4491,
        0xb5c0_fbcf,
        0xe9b5_dba5,
        0x3956_c25b,
        0x59f1_11f1,
        0x923f_82a4,
        0xab1c_5ed5,
        0xd807_aa98,
        0x1283_5b01,
        0x2431_85be,
        0x550c_7dc3,
        0x72be_5d74,
        0x80de_b1fe,
        0x9bdc_06a7,
        0xc19b_f174,
        0xe49b_69c1,
        0xefbe_4786,
        0x0fc1_9dc6,
        0x240c_a1cc,
        0x2de9_2c6f,
        0x4a74_84aa,
        0x5cb0_a9dc,
        0x76f9_88da,
        0x983e_5152,
        0xa831_c66d,
        0xb003_27c8,
        0xbf59_7fc7,
        0xc6e0_0bf3,
        0xd5a7_9147,
        0x06ca_6351,
        0x1429_2967,
        0x27b7_0a85,
        0x2e1b_2138,
        0x4d2c_6dfc,
        0x5338_0d13,
        0x650a_7354,
        0x766a_0abb,
        0x81c2_c92e,
        0x9272_2c85,
        0xa2bf_e8a1,
        0xa81a_664b,
        0xc24b_8b70,
        0xc76c_51a3,
        0xd192_e819,
        0xd699_0624,
        0xf40e_3585,
        0x106a_a070,
        0x19a4_c116,
        0x1e37_6c08,
        0x2748_774c,
        0x34b0_bcb5,
        0x391c_0cb3,
        0x4ed8_aa4a,
        0x5b9c_ca4f,
        0x682e_6ff3,
        0x748f_82ee,
        0x78a5_636f,
        0x84c8_7814,
        0x8cc7_0208,
        0x90be_fffa,
        0xa450_6ceb,
        0xbef9_a3f7,
        0xc671_78f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09_e667,
        0xbb67_ae85,
        0x3c6e_f372,
        0xa54f_f53a,
        0x510e_527f,
        0x9b05_688c,
        0x1f83_d9ab,
        0x5be0_cd19,
    ];

    let bit_len = (input.len() as u64).wrapping_mul(8);
    let mut msg = input.to_vec();
    msg.push(0x80);
    while (msg.len() % 64) != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in msg.as_chunks::<64>().0 {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }

        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }

        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }

    let mut hex = String::with_capacity(64);
    for word in h {
        use std::fmt::Write as _;
        let _ = write!(&mut hex, "{word:08x}");
    }
    hex
}
