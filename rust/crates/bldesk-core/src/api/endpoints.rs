//! Typed BinaryLane REST endpoints with compile-time confirmation guards.
//!
//! Every mutating endpoint requires proof of review:
//! - Standard mutations require `&ConfirmedMutationToken`.
//! - `create_server` requires `&ReviewedCreateServer`.
//! - Palette batch submissions require `&ReviewedPalettePlan`.
//!
//! Read-only diagnostic actions (`ping`, `is_running`, `uptime`) take [`DiagnosticAction`]
//! and require NO confirmation token (`AGENTS.md`: "Diagnostics do not confirm.").

use crate::api::client::{BinaryLaneClient, HttpMethod, RawResponse};
use crate::api::errors::{ApiError, PageResult, api_failure, describe_api_error, fetch_all_pages};
use crate::api::schema::*;
use crate::confirm::{ConfirmedMutationToken, ReviewedCreateServer, ReviewedPalettePlan};
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::time::Duration;

/// History text recorded when BinaryLane accepts a request with HTTP 202 and no action body.
pub const ACCEPTED_WITHOUT_ACTION: &str = "Accepted by BinaryLane (HTTP 202) with no action to follow, so there is no later outcome to record. Check the server for the result.";

/// Default polling interval for server actions.
pub const ACTION_POLL_INTERVAL: Duration = Duration::from_millis(2000);
/// Default polling timeout for blocking network actions.
pub const ACTION_POLL_TIMEOUT: Duration = Duration::from_secs(90);
/// Default handoff wait for quick inline actions.
pub const ACTION_HANDOFF_TIMEOUT: Duration = Duration::from_secs(10);
/// Default polling interval for diagnostics (`ping`, `is_running`, `uptime`).
pub const DIAGNOSTIC_POLL_INTERVAL: Duration = Duration::from_millis(1000);
/// Default polling timeout for diagnostics.
pub const DIAGNOSTIC_POLL_TIMEOUT: Duration = Duration::from_secs(30);

/// How a polled server action settled from the client's perspective.
#[derive(Debug, Clone, PartialEq)]
pub enum SettledAction {
    /// Action finished successfully.
    Completed(Action),
    /// Action finished with status `errored`.
    Errored(Action),
    /// Action is waiting for operator confirmation (`POST /v2/actions/{id}/proceed`).
    AwaitingInteraction(Action),
    /// Action is paused awaiting invoice payment.
    BlockedByInvoice(Action),
    /// Polling budget expired before the action settled.
    TimedOut(Option<Action>),
}

/// Options for [`BinaryLaneClient::poll_action_to_settled`].
#[derive(Debug, Clone)]
pub struct PollActionOptions {
    /// The just-submitted action, if already available.
    pub initial: Option<Action>,
    /// Overall budget; `None` waits indefinitely (for background tracking).
    pub timeout: Option<Duration>,
    /// Delay between polls.
    pub interval: Duration,
}

impl Default for PollActionOptions {
    fn default() -> Self {
        Self {
            initial: None,
            timeout: Some(ACTION_POLL_TIMEOUT),
            interval: ACTION_POLL_INTERVAL,
        }
    }
}

/// Extract the actionable failure cause from an errored action (`error_message` only — never `reason`).
pub fn describe_action_failure(action: &Action) -> Option<&str> {
    action
        .error_message
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

/// Consistent phrasing for a failed action message.
pub fn action_failure_message(label: &str, action: &Action) -> String {
    match describe_action_failure(action) {
        Some(detail) => format!("\"{label}\" {}: {detail}", action.status),
        None => format!("\"{label}\" {}", action.status),
    }
}

/// Classify a polled action, or `None` if it is still genuinely running.
pub fn classify_action(action: &Action) -> Option<SettledAction> {
    if action.user_interaction_required.is_some() {
        return Some(SettledAction::AwaitingInteraction(action.clone()));
    }
    if action.blocking_invoice_id.is_some() {
        return Some(SettledAction::BlockedByInvoice(action.clone()));
    }
    match action.status {
        ActionStatus::Completed => Some(SettledAction::Completed(action.clone())),
        ActionStatus::Errored => Some(SettledAction::Errored(action.clone())),
        ActionStatus::InProgress => None,
    }
}

/// Interpret the response of `POST /v2/servers/{id}/actions`.
///
/// BinaryLane returns `200` with `{ "action": ... }` or `202` with an empty body.
/// Any other response missing an action body is returned as an explicit error.
pub fn read_queued_action(
    action_type: &str,
    response: &RawResponse,
) -> Result<Option<Action>, ApiError> {
    if !response.is_ok() {
        return Err(response_failure(response));
    }
    if !response.body.trim().is_empty()
        && let Ok(parsed) = serde_json::from_str::<ActionResponse>(&response.body)
        && parsed.action.id > 0
    {
        return Ok(Some(parsed.action));
    }
    if response.status == 202 {
        return Ok(None);
    }
    let mut parts = vec![format!("HTTP {}", response.status)];
    if let Some(cl) = response.header("content-length") {
        parts.push(format!("Content-Length: {cl}"));
    }
    Err(ApiError::new(
        format!(
            "\"{action_type}\" returned {} with no action body, so there is nothing to track.",
            parts.join(", ")
        ),
        Some(response.status),
    ))
}

fn response_failure(response: &RawResponse) -> ApiError {
    let val = response.json_value();
    api_failure(val.as_ref(), Some(response.status))
        .with_retry_after_ms(response.retry_after_ms())
}

fn decode_json<T: DeserializeOwned>(response: &RawResponse) -> Result<T, ApiError> {
    if !response.is_ok() {
        return Err(response_failure(response));
    }
    serde_json::from_str(&response.body).map_err(|err| {
        ApiError::new(
            format!("Failed to parse BinaryLane response: {err}"),
            Some(response.status),
        )
    })
}

fn encode_json<T: Serialize>(body: &T) -> Result<String, ApiError> {
    serde_json::to_string(body)
        .map_err(|err| ApiError::new(format!("Failed to serialize request body: {err}"), None))
}

fn encode_query_segment(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for byte in s.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(byte as char);
        } else {
            use std::fmt::Write as _;
            let _ = write!(&mut out, "%{byte:02X}");
        }
    }
    out
}

/// Paginated invoice response carrying `meta.total` for the UI pager.
#[derive(Debug, Clone, PartialEq)]
pub struct InvoicesPage {
    /// Invoices on the requested page.
    pub invoices: Vec<Invoice>,
    /// Total invoices reported across all pages.
    pub total: usize,
}

/// Result of a confirmed server action inside a palette batch.
#[derive(Debug, Clone)]
pub struct PaletteActionResult {
    /// Target server ID.
    pub server_id: i64,
    /// Queued action (or `None` when BinaryLane answered HTTP 202 with no body), or error.
    pub result: Result<Option<Action>, ApiError>,
}

impl BinaryLaneClient {
    fn get_json<T: DeserializeOwned>(&self, path: &str) -> Result<T, ApiError> {
        let resp = self.send_raw(HttpMethod::Get, path, None, None, None)?;
        decode_json(&resp)
    }

    fn post_json_raw<B: Serialize>(
        &self,
        path: &str,
        body: Option<&B>,
        timeout: Option<Duration>,
    ) -> Result<RawResponse, ApiError> {
        let payload = match body {
            Some(b) => Some(encode_json(b)?),
            None => None,
        };
        self.send_raw(HttpMethod::Post, path, payload, None, timeout)
    }

    fn post_json<B: Serialize, T: DeserializeOwned>(
        &self,
        path: &str,
        body: &B,
    ) -> Result<T, ApiError> {
        let resp = self.post_json_raw(path, Some(body), None)?;
        decode_json(&resp)
    }

    fn put_json<B: Serialize, T: DeserializeOwned>(
        &self,
        path: &str,
        body: &B,
    ) -> Result<T, ApiError> {
        let payload = encode_json(body)?;
        let resp = self.send_raw(HttpMethod::Put, path, Some(payload), None, None)?;
        decode_json(&resp)
    }

    fn patch_json<B: Serialize, T: DeserializeOwned>(
        &self,
        path: &str,
        body: &B,
    ) -> Result<T, ApiError> {
        let payload = encode_json(body)?;
        let resp = self.send_raw(HttpMethod::Patch, path, Some(payload), None, None)?;
        decode_json(&resp)
    }

    fn delete_empty(&self, path: &str) -> Result<RawResponse, ApiError> {
        let resp = self.send_raw(HttpMethod::Delete, path, None, None, None)?;
        if !resp.is_ok() {
            return Err(response_failure(&resp));
        }
        Ok(resp)
    }

    fn delete_json<B: Serialize>(&self, path: &str, body: &B) -> Result<RawResponse, ApiError> {
        let payload = encode_json(body)?;
        let resp = self.send_raw(HttpMethod::Delete, path, Some(payload), None, None)?;
        if !resp.is_ok() {
            return Err(response_failure(&resp));
        }
        Ok(resp)
    }

    // -----------------------------------------------------------------------
    // Account & Billing
    // -----------------------------------------------------------------------

    /// `GET /v2/account`
    pub fn get_account(&self) -> Result<Account, ApiError> {
        let resp: AccountResponse = self.get_json("/v2/account")?;
        Ok(resp.account)
    }

    /// `GET /v2/customers/my/balance`
    pub fn get_balance(&self) -> Result<Balance, ApiError> {
        let resp: BalanceResponse = self.get_json("/v2/customers/my/balance")?;
        Ok(resp.balance)
    }

    /// `GET /v2/customers/my/invoices?page=&per_page=`
    pub fn get_invoices(&self, page: u32, per_page: u32) -> Result<InvoicesPage, ApiError> {
        let resp: InvoicesResponse =
            self.get_json(&format!("/v2/customers/my/invoices?page={page}&per_page={per_page}"))?;
        let total = resp.meta.total as usize;
        Ok(InvoicesPage {
            invoices: resp.invoices,
            total,
        })
    }

    /// `GET /v2/customers/my/invoices/{invoice_id}`
    pub fn get_invoice(&self, invoice_id: i64) -> Result<Invoice, ApiError> {
        let resp: InvoiceResponse =
            self.get_json(&format!("/v2/customers/my/invoices/{invoice_id}"))?;
        Ok(resp.invoice)
    }

    /// `GET /v2/customers/my/unpaid-payment-failed-invoices`
    pub fn get_unpaid_invoices(&self) -> Result<Vec<Invoice>, ApiError> {
        let resp: UnpaidFailedInvoicesResponse =
            self.get_json("/v2/customers/my/unpaid-payment-failed-invoices")?;
        Ok(resp.invoices)
    }

    // -----------------------------------------------------------------------
    // Servers (reads)
    // -----------------------------------------------------------------------

    /// `GET /v2/servers` (all pages).
    pub fn list_servers(&self) -> Result<Vec<Server>, ApiError> {
        fetch_all_pages(|page, per_page| {
            let resp: ServersResponse =
                self.get_json(&format!("/v2/servers?page={page}&per_page={per_page}"))?;
            Ok(PageResult {
                total: Some(resp.meta.total as usize),
                items: resp.servers,
            })
        })
    }

    /// `GET /v2/servers/{server_id}`
    pub fn get_server(&self, server_id: i64) -> Result<Server, ApiError> {
        let resp: ServerResponse = self.get_json(&format!("/v2/servers/{server_id}"))?;
        Ok(resp.server)
    }

    /// `GET /v2/servers/{server_id}/user_data`
    pub fn get_server_user_data(&self, server_id: i64) -> Result<Option<String>, ApiError> {
        let resp: UserData =
            self.get_json(&format!("/v2/servers/{server_id}/user_data"))?;
        Ok(resp.user_data)
    }

    /// `GET /v2/servers/{server_id}/console`
    pub fn get_server_console(&self, server_id: i64) -> Result<Console, ApiError> {
        let resp: ConsoleResponse = self.get_json(&format!("/v2/servers/{server_id}/console"))?;
        Ok(resp.console)
    }

    /// `GET /v2/servers/{server_id}/actions`
    pub fn list_server_actions(&self, server_id: i64) -> Result<Vec<Action>, ApiError> {
        let resp: ActionsResponse =
            self.get_json(&format!("/v2/servers/{server_id}/actions"))?;
        Ok(resp.actions)
    }

    /// `GET /v2/servers/{server_id}/advanced_firewall_rules`
    pub fn get_firewall_rules(&self, server_id: i64) -> Result<Vec<FwRule>, ApiError> {
        let resp: AdvancedFirewallRulesResponse =
            self.get_json(&format!("/v2/servers/{server_id}/advanced_firewall_rules"))?;
        Ok(resp.firewall_rules)
    }

    /// `GET /v2/servers/{server_id}/available_advanced_features`
    pub fn get_available_advanced_features(
        &self,
        server_id: i64,
    ) -> Result<AvailableAdvancedServerFeatures, ApiError> {
        let resp: AvailableAdvancedServerFeaturesResponse = self.get_json(&format!(
            "/v2/servers/{server_id}/available_advanced_features"
        ))?;
        Ok(resp.available_advanced_server_features)
    }

    /// `GET /v2/servers/{server_id}/backups` (all pages).
    pub fn list_server_backups(&self, server_id: i64) -> Result<Vec<Backup>, ApiError> {
        fetch_all_pages(|page, per_page| {
            let resp: BackupsResponse = self.get_json(&format!(
                "/v2/servers/{server_id}/backups?page={page}&per_page={per_page}"
            ))?;
            Ok(PageResult {
                total: Some(resp.meta.total as usize),
                items: resp.backups,
            })
        })
    }

    /// `GET /v2/servers/{server_id}/threshold_alerts`
    pub fn get_server_threshold_alerts(
        &self,
        server_id: i64,
    ) -> Result<Vec<ThresholdAlert>, ApiError> {
        let resp: ThresholdAlertsResponse =
            self.get_json(&format!("/v2/servers/{server_id}/threshold_alerts"))?;
        Ok(resp.threshold_alerts)
    }

    /// `GET /v2/servers/threshold_alerts` (IDs of servers with an exceeded alert).
    pub fn get_fleet_threshold_alerts(&self) -> Result<Vec<i64>, ApiError> {
        let resp: CurrentServerAlertsResponse =
            self.get_json("/v2/servers/threshold_alerts")?;
        Ok(resp.server_ids)
    }

    /// `GET /v2/servers/{server_id}/software`
    pub fn get_server_software(
        &self,
        server_id: i64,
    ) -> Result<Vec<LicensedSoftware>, ApiError> {
        let resp: LicensedSoftwaresResponse =
            self.get_json(&format!("/v2/servers/{server_id}/software?per_page=200"))?;
        Ok(resp.licensed_software)
    }

    /// `GET /v2/servers/{server_id}/kernels`
    pub fn get_server_kernels(&self, server_id: i64) -> Result<Vec<Kernel>, ApiError> {
        fetch_all_pages(|page, per_page| {
            let resp: KernelsResponse = self.get_json(&format!(
                "/v2/servers/{server_id}/kernels?page={page}&per_page={per_page}"
            ))?;
            Ok(PageResult {
                total: Some(resp.meta.total as usize),
                items: resp.kernels,
            })
        })
    }

    // -----------------------------------------------------------------------
    // Data Usage & Sample Sets
    // -----------------------------------------------------------------------

    /// `GET /v2/data_usages/current` (all pages).
    pub fn list_data_usages(&self) -> Result<Vec<DataUsage>, ApiError> {
        fetch_all_pages(|page, per_page| {
            let resp: DataUsagesResponse = self.get_json(&format!(
                "/v2/data_usages/current?page={page}&per_page={per_page}"
            ))?;
            Ok(PageResult {
                total: Some(resp.meta.total as usize),
                items: resp.data_usages,
            })
        })
    }

    /// `GET /v2/data_usages/{server_id}/current`
    pub fn get_server_data_usage(&self, server_id: i64) -> Result<DataUsage, ApiError> {
        let resp: DataUsageResponse =
            self.get_json(&format!("/v2/data_usages/{server_id}/current"))?;
        Ok(resp.data_usage)
    }

    /// `GET /v2/samplesets/{server_id}/latest` (returns `None` on HTTP 404 — no samples yet).
    pub fn get_latest_sample_set(&self, server_id: i64) -> Result<Option<SampleSet>, ApiError> {
        let resp = self.send_raw(
            HttpMethod::Get,
            &format!("/v2/samplesets/{server_id}/latest"),
            None,
            None,
            None,
        )?;
        if resp.status == 404 {
            return Ok(None);
        }
        let parsed: SampleSetResponse = decode_json(&resp)?;
        Ok(parsed.sample_set)
    }

    /// `GET /v2/samplesets/{server_id}` (paginated up to 6 pages of 200 samples).
    pub fn get_sample_sets(
        &self,
        server_id: i64,
        query: &SampleSetsQuery,
    ) -> Result<Vec<SampleSet>, ApiError> {
        const PAGE_SIZE: u32 = 200;
        const MAX_PAGES: usize = 6;
        let build_path = |page: u32| {
            let mut path = format!(
                "/v2/samplesets/{server_id}?data_interval={}&per_page={PAGE_SIZE}&page={page}",
                query.data_interval.as_str()
            );
            if let Some(start) = &query.start {
                path.push_str("&start=");
                path.push_str(&encode_query_segment(start));
            }
            if let Some(end) = &query.end {
                path.push_str("&end=");
                path.push_str(&encode_query_segment(end));
            }
            path
        };

        let first: SampleSetsResponse = self.get_json(&build_path(1))?;
        let total = first.meta.total as usize;
        let mut sets = first.sample_sets;
        let pages = total.div_ceil(PAGE_SIZE as usize).min(MAX_PAGES);
        for page in 2..=pages {
            let next: SampleSetsResponse = self.get_json(&build_path(page as u32))?;
            sets.extend(next.sample_sets);
        }
        Ok(sets)
    }

    // -----------------------------------------------------------------------
    // Sizes, Regions, Images & Software
    // -----------------------------------------------------------------------

    /// `GET /v2/sizes` (all pages).
    pub fn list_sizes(&self, filter: &SizesFilter) -> Result<Vec<Size>, ApiError> {
        fetch_all_pages(|page, per_page| {
            let mut path = format!("/v2/sizes?page={page}&per_page={per_page}");
            if let Some(img) = &filter.image {
                path.push_str("&image=");
                path.push_str(&encode_query_segment(img));
            }
            if let Some(sid) = filter.server_id {
                path.push_str(&format!("&server_id={sid}"));
            }
            let resp: SizesResponse = self.get_json(&path)?;
            Ok(PageResult {
                total: Some(resp.meta.total as usize),
                items: resp.sizes,
            })
        })
    }

    /// `GET /v2/regions`
    pub fn list_regions(&self) -> Result<Vec<Region>, ApiError> {
        let resp: RegionsResponse = self.get_json("/v2/regions?per_page=200")?;
        Ok(resp.regions)
    }

    /// `GET /v2/images` (all pages; optionally filtered by `ImageQueryType`).
    pub fn list_images(&self, query_type: Option<ImageQueryType>) -> Result<Vec<Image>, ApiError> {
        fetch_all_pages(|page, per_page| {
            let mut path = format!("/v2/images?page={page}&per_page={per_page}");
            if let Some(t) = query_type {
                path.push_str("&type=");
                path.push_str(t.as_str());
            }
            let resp: ImagesResponse = self.get_json(&path)?;
            Ok(PageResult {
                total: Some(resp.meta.total as usize),
                items: resp.images,
            })
        })
    }

    /// `GET /v2/images/{image_id_or_slug}`
    pub fn get_image(&self, id_or_slug: &str) -> Result<Image, ApiError> {
        let resp: ImageResponse = self.get_json(&format!(
            "/v2/images/{}",
            encode_query_segment(id_or_slug)
        ))?;
        Ok(resp.image)
    }

    /// `GET /v2/images/{image_id}/download`
    pub fn get_image_download(&self, image_id: i64) -> Result<ImageDownload, ApiError> {
        let resp: ImageDownloadResponse =
            self.get_json(&format!("/v2/images/{image_id}/download"))?;
        Ok(resp.link)
    }

    /// `PUT /v2/images/{image_id}` (requires confirmation token).
    pub fn update_image(
        &self,
        image_id: i64,
        body: &ImageRequest,
        _confirm: &ConfirmedMutationToken,
    ) -> Result<Image, ApiError> {
        let resp: ImageResponse = self.put_json(&format!("/v2/images/{image_id}"), body)?;
        Ok(resp.image)
    }

    /// `GET /v2/software/operating_system/{os_id_or_slug}` (returns empty list on 404).
    pub fn list_os_software(&self, os_slug: &str) -> Result<Vec<Software>, ApiError> {
        let resp = self.send_raw(
            HttpMethod::Get,
            &format!(
                "/v2/software/operating_system/{}?per_page=200",
                encode_query_segment(os_slug)
            ),
            None,
            None,
            None,
        )?;
        if resp.status == 404 {
            return Ok(Vec::new());
        }
        let parsed: SoftwaresResponse = decode_json(&resp)?;
        Ok(parsed.software)
    }

    // -----------------------------------------------------------------------
    // Servers (confirmed mutations + unconfirmed read-only diagnostics)
    // -----------------------------------------------------------------------

    /// `POST /v2/servers` (requires [`ReviewedCreateServer`] from the Create Server review form).
    pub fn create_server(
        &self,
        body: &CreateServerRequest,
        _review: &ReviewedCreateServer,
    ) -> Result<Server, ApiError> {
        let resp: CreateServerResponse = self.post_json("/v2/servers", body)?;
        Ok(resp.server)
    }

    /// `DELETE /v2/servers/{server_id}` (requires confirmation token).
    ///
    /// A 404 means the server is already gone and is treated as success (matching `queries.ts` #68).
    pub fn cancel_server(
        &self,
        server_id: i64,
        reason: Option<&str>,
        _confirm: &ConfirmedMutationToken,
    ) -> Result<(), ApiError> {
        let mut path = format!("/v2/servers/{server_id}");
        if let Some(r) = reason {
            let trimmed: String = r.trim().chars().take(250).collect();
            if !trimmed.is_empty() {
                path.push_str("?reason=");
                path.push_str(&encode_query_segment(&trimmed));
            }
        }
        let resp = self.send_raw(HttpMethod::Delete, &path, None, None, None)?;
        if resp.is_ok() || resp.status == 404 {
            return Ok(());
        }
        Err(response_failure(&resp))
    }

    /// `POST /v2/servers/{server_id}/actions` for any spec action or the single documented
    /// exception (`UnpublishedActionBody::EnableRescueMode`). Requires `&ConfirmedMutationToken`.
    pub fn submit_server_action(
        &self,
        server_id: i64,
        body: impl Into<SubmittableActionBody>,
        _confirm: &ConfirmedMutationToken,
    ) -> Result<Option<Action>, ApiError> {
        let action_body = body.into();
        let action_type = action_body.action_type();
        let resp = self.post_json_raw(
            &format!("/v2/servers/{server_id}/actions"),
            Some(&action_body),
            None,
        )?;
        read_queued_action(action_type, &resp)
    }

    /// `POST /v2/servers/{server_id}/actions` for a confirmed command-palette batch plan.
    /// Requires `&ReviewedPalettePlan`.
    pub fn submit_palette_action_batch(
        &self,
        server_ids: &[i64],
        body: impl Into<SubmittableActionBody>,
        _plan: &ReviewedPalettePlan,
    ) -> Vec<PaletteActionResult> {
        let action_body = body.into();
        let action_type = action_body.action_type();
        server_ids
            .iter()
            .map(|&server_id| {
                let result = self
                    .post_json_raw(
                        &format!("/v2/servers/{server_id}/actions"),
                        Some(&action_body),
                        None,
                    )
                    .and_then(|resp| read_queued_action(action_type, &resp));
                PaletteActionResult { server_id, result }
            })
            .collect()
    }

    /// Submit a read-only diagnostic (`ping`, `is_running`, `uptime`).
    /// Requires NO confirmation token (`AGENTS.md`).
    pub fn submit_diagnostic(
        &self,
        server_id: i64,
        diagnostic: DiagnosticAction,
    ) -> Result<Action, ApiError> {
        let body = diagnostic.into_body();
        let resp = self.post_json_raw(
            &format!("/v2/servers/{server_id}/actions"),
            Some(&body),
            None,
        )?;
        let queued = read_queued_action(diagnostic.action_type(), &resp)?.ok_or_else(|| {
            ApiError::new(
                format!(
                    "\"{}\" returned HTTP {} with no action body, so there is nothing to track.",
                    diagnostic.action_type(),
                    resp.status
                ),
                Some(resp.status),
            )
        })?;
        Ok(queued)
    }

    /// Submit a read-only diagnostic and poll until it completes (matching `useServerDiagnosticMutation`).
    pub fn run_diagnostic(
        &self,
        server_id: i64,
        diagnostic: DiagnosticAction,
    ) -> Result<Action, ApiError> {
        let queued = self.submit_diagnostic(server_id, diagnostic)?;
        let action_id = queued.id;
        let settled = self.poll_action_to_settled(
            action_id,
            PollActionOptions {
                initial: Some(queued),
                timeout: Some(DIAGNOSTIC_POLL_TIMEOUT),
                interval: DIAGNOSTIC_POLL_INTERVAL,
            },
        )?;
        match settled {
            SettledAction::Completed(a) => Ok(a),
            SettledAction::Errored(a) => Err(ApiError::new(
                action_failure_message(diagnostic.action_type(), &a),
                None,
            )),
            SettledAction::AwaitingInteraction(a) => Err(ApiError::new(
                format!(
                    "\"{}\" is waiting for your confirmation (action #{}). Answer the prompt to let it continue.",
                    diagnostic.action_type(),
                    a.id
                ),
                None,
            )),
            SettledAction::BlockedByInvoice(a) => Err(ApiError::new(
                format!(
                    "\"{}\" is blocked by invoice #{}, which requires payment.",
                    diagnostic.action_type(),
                    a.blocking_invoice_id.unwrap_or_default()
                ),
                None,
            )),
            SettledAction::TimedOut(_) => Err(ApiError::new(
                format!(
                    "\"{}\" had not finished after {}s (action #{action_id}). It may still complete — check the server's action history.",
                    diagnostic.action_type(),
                    DIAGNOSTIC_POLL_TIMEOUT.as_secs()
                ),
                None,
            )),
        }
    }

    /// Replace all advanced firewall rules for a server (`change_advanced_firewall_rules`).
    pub fn update_firewall_rules(
        &self,
        server_id: i64,
        rules: Vec<AdvancedFirewallRuleRequest>,
        confirm: &ConfirmedMutationToken,
    ) -> Result<Option<Action>, ApiError> {
        self.submit_server_action(
            server_id,
            ServerActionBody::ChangeAdvancedFirewallRules {
                firewall_rules: rules,
            },
            confirm,
        )
    }

    /// `POST /v2/servers/{server_id}/backups` (import image from URL; requires confirmation token).
    pub fn upload_backup(
        &self,
        server_id: i64,
        body: &UploadImageRequest,
        _confirm: &ConfirmedMutationToken,
    ) -> Result<Action, ApiError> {
        let resp: ActionResponse =
            self.post_json(&format!("/v2/servers/{server_id}/backups"), body)?;
        Ok(resp.action)
    }

    /// Take a backup using `TakeBackupParams` defaults (matching `useTakeBackupMutation`).
    pub fn take_backup(
        &self,
        server_id: i64,
        params: &TakeBackupParams,
        confirm: &ConfirmedMutationToken,
    ) -> Result<Option<Action>, ApiError> {
        let replacement_strategy = params.replacement_strategy.unwrap_or(
            if params.backup_id_to_replace.is_some() {
                BackupReplacementStrategy::Specified
            } else {
                BackupReplacementStrategy::Oldest
            },
        );
        let backup_type = if replacement_strategy == BackupReplacementStrategy::Specified {
            params.backup_type
        } else {
            Some(params.backup_type.unwrap_or(BackupSlot::Temporary))
        };
        self.submit_server_action(
            server_id,
            ServerActionBody::TakeBackup {
                backup_type,
                replacement_strategy,
                backup_id_to_replace: params.backup_id_to_replace,
                label: params.label.clone(),
            },
            confirm,
        )
    }

    // -----------------------------------------------------------------------
    // Actions & Proceed
    // -----------------------------------------------------------------------

    /// `GET /v2/actions?page=&per_page=`
    pub fn list_actions(&self, page: u32, per_page: u32) -> Result<(Vec<Action>, usize), ApiError> {
        let resp: ActionsResponse =
            self.get_json(&format!("/v2/actions?page={page}&per_page={per_page}"))?;
        Ok((resp.actions, resp.meta.total as usize))
    }

    /// `GET /v2/actions/{action_id}`
    pub fn get_action(&self, action_id: i64) -> Result<Action, ApiError> {
        let resp: ActionResponse = self.get_json(&format!("/v2/actions/{action_id}"))?;
        Ok(resp.action)
    }

    /// `POST /v2/actions/{action_id}/proceed` (requires confirmation token).
    pub fn proceed_action(
        &self,
        action_id: i64,
        proceed: bool,
        _confirm: &ConfirmedMutationToken,
    ) -> Result<(), ApiError> {
        let body = ProceedRequest { proceed };
        let resp = self.post_json_raw(
            &format!("/v2/actions/{action_id}/proceed"),
            Some(&body),
            None,
        )?;
        if !resp.is_ok() {
            return Err(response_failure(&resp));
        }
        Ok(())
    }

    /// Poll a single action until it completes, errors, requires interaction, is blocked by an
    /// invoice, or exceeds `options.timeout`. Tolerates transient transport errors while polling.
    pub fn poll_action_to_settled(
        &self,
        action_id: i64,
        options: PollActionOptions,
    ) -> Result<SettledAction, ApiError> {
        let mut last = options.initial;
        if let Some(ref action) = last
            && let Some(settled) = classify_action(action)
        {
            return Ok(settled);
        }

        let started = std::time::Instant::now();
        loop {
            if let Some(budget) = options.timeout
                && started.elapsed() > budget
            {
                return Ok(SettledAction::TimedOut(last));
            }
            std::thread::sleep(options.interval);
            match self.get_action(action_id) {
                Ok(action) => {
                    let settled = classify_action(&action);
                    last = Some(action);
                    if let Some(s) = settled {
                        return Ok(s);
                    }
                }
                Err(err) if err.is_transport => continue,
                Err(err) => {
                    return Err(ApiError::new(
                        format!(
                            "Lost track of action #{action_id}: {}",
                            describe_api_error(Some(&serde_json::Value::String(err.message)))
                        ),
                        err.status,
                    ));
                }
            }
        }
    }

    // -----------------------------------------------------------------------
    // VPCs
    // -----------------------------------------------------------------------

    /// `GET /v2/vpcs` (all pages).
    pub fn list_vpcs(&self) -> Result<Vec<Vpc>, ApiError> {
        fetch_all_pages(|page, per_page| {
            let resp: VpcsResponse =
                self.get_json(&format!("/v2/vpcs?page={page}&per_page={per_page}"))?;
            Ok(PageResult {
                total: Some(resp.meta.total as usize),
                items: resp.vpcs,
            })
        })
    }

    /// `GET /v2/vpcs/{vpc_id}`
    pub fn get_vpc(&self, vpc_id: i64) -> Result<Vpc, ApiError> {
        let resp: VpcResponse = self.get_json(&format!("/v2/vpcs/{vpc_id}"))?;
        Ok(resp.vpc)
    }

    /// `GET /v2/vpcs/{vpc_id}/members` (all pages).
    pub fn list_vpc_members(&self, vpc_id: i64) -> Result<Vec<VpcMember>, ApiError> {
        fetch_all_pages(|page, per_page| {
            let resp: VpcMembersResponse = self.get_json(&format!(
                "/v2/vpcs/{vpc_id}/members?page={page}&per_page={per_page}"
            ))?;
            Ok(PageResult {
                total: Some(resp.meta.total as usize),
                items: resp.members,
            })
        })
    }

    /// `POST /v2/vpcs` (requires confirmation token).
    pub fn create_vpc(
        &self,
        body: &CreateVpcRequest,
        _confirm: &ConfirmedMutationToken,
    ) -> Result<Vpc, ApiError> {
        let resp: VpcResponse = self.post_json("/v2/vpcs", body)?;
        Ok(resp.vpc)
    }

    /// `PUT /v2/vpcs/{vpc_id}` (requires confirmation token).
    pub fn update_vpc(
        &self,
        vpc_id: i64,
        body: &UpdateVpcRequest,
        _confirm: &ConfirmedMutationToken,
    ) -> Result<Vpc, ApiError> {
        let resp: VpcResponse = self.put_json(&format!("/v2/vpcs/{vpc_id}"), body)?;
        Ok(resp.vpc)
    }

    /// `PATCH /v2/vpcs/{vpc_id}` (requires confirmation token).
    pub fn patch_vpc(
        &self,
        vpc_id: i64,
        body: &PatchVpcRequest,
        _confirm: &ConfirmedMutationToken,
    ) -> Result<Vpc, ApiError> {
        let resp: VpcResponse = self.patch_json(&format!("/v2/vpcs/{vpc_id}"), body)?;
        Ok(resp.vpc)
    }

    /// `DELETE /v2/vpcs/{vpc_id}` (requires confirmation token).
    pub fn delete_vpc(
        &self,
        vpc_id: i64,
        _confirm: &ConfirmedMutationToken,
    ) -> Result<(), ApiError> {
        self.delete_empty(&format!("/v2/vpcs/{vpc_id}"))?;
        Ok(())
    }

    // -----------------------------------------------------------------------
    // Load Balancers
    // -----------------------------------------------------------------------

    /// `GET /v2/load_balancers` (all pages).
    pub fn list_load_balancers(&self) -> Result<Vec<LoadBalancer>, ApiError> {
        fetch_all_pages(|page, per_page| {
            let resp: LoadBalancersResponse = self.get_json(&format!(
                "/v2/load_balancers?page={page}&per_page={per_page}"
            ))?;
            Ok(PageResult {
                total: Some(resp.meta.total as usize),
                items: resp.load_balancers,
            })
        })
    }

    /// `GET /v2/load_balancers/availability`
    pub fn get_load_balancer_availability(&self) -> Result<LoadBalancerAvailabilityResponse, ApiError> {
        self.get_json("/v2/load_balancers/availability")
    }

    /// `GET /v2/load_balancers/{load_balancer_id}`
    pub fn get_load_balancer(&self, lb_id: i64) -> Result<LoadBalancer, ApiError> {
        let resp: LoadBalancerResponse =
            self.get_json(&format!("/v2/load_balancers/{lb_id}"))?;
        Ok(resp.load_balancer)
    }

    /// `POST /v2/load_balancers` (requires confirmation token).
    pub fn create_load_balancer(
        &self,
        body: &CreateLoadBalancerRequest,
        _confirm: &ConfirmedMutationToken,
    ) -> Result<LoadBalancer, ApiError> {
        let resp: CreateLoadBalancerResponse = self.post_json("/v2/load_balancers", body)?;
        Ok(resp.load_balancer)
    }

    /// `PUT /v2/load_balancers/{load_balancer_id}` (requires confirmation token).
    pub fn update_load_balancer(
        &self,
        lb_id: i64,
        body: &UpdateLoadBalancerRequest,
        _confirm: &ConfirmedMutationToken,
    ) -> Result<LoadBalancer, ApiError> {
        let resp: UpdateLoadBalancerResponse =
            self.put_json(&format!("/v2/load_balancers/{lb_id}"), body)?;
        Ok(resp.load_balancer)
    }

    /// `DELETE /v2/load_balancers/{load_balancer_id}` (requires confirmation token).
    pub fn delete_load_balancer(
        &self,
        lb_id: i64,
        _confirm: &ConfirmedMutationToken,
    ) -> Result<(), ApiError> {
        self.delete_empty(&format!("/v2/load_balancers/{lb_id}"))?;
        Ok(())
    }

    /// `POST /v2/load_balancers/{load_balancer_id}/servers` (requires confirmation token).
    pub fn add_load_balancer_servers(
        &self,
        lb_id: i64,
        server_ids: Vec<i64>,
        _confirm: &ConfirmedMutationToken,
    ) -> Result<(), ApiError> {
        let body = ServerIdsRequest { server_ids };
        let resp = self.post_json_raw(
            &format!("/v2/load_balancers/{lb_id}/servers"),
            Some(&body),
            None,
        )?;
        if !resp.is_ok() {
            return Err(response_failure(&resp));
        }
        Ok(())
    }

    /// `DELETE /v2/load_balancers/{load_balancer_id}/servers` (requires confirmation token).
    pub fn remove_load_balancer_servers(
        &self,
        lb_id: i64,
        server_ids: Vec<i64>,
        _confirm: &ConfirmedMutationToken,
    ) -> Result<(), ApiError> {
        let body = ServerIdsRequest { server_ids };
        self.delete_json(&format!("/v2/load_balancers/{lb_id}/servers"), &body)?;
        Ok(())
    }

    /// `POST /v2/load_balancers/{load_balancer_id}/forwarding_rules` (requires confirmation token).
    pub fn add_load_balancer_forwarding_rules(
        &self,
        lb_id: i64,
        body: &ForwardingRulesRequest,
        _confirm: &ConfirmedMutationToken,
    ) -> Result<(), ApiError> {
        let resp = self.post_json_raw(
            &format!("/v2/load_balancers/{lb_id}/forwarding_rules"),
            Some(body),
            None,
        )?;
        if !resp.is_ok() {
            return Err(response_failure(&resp));
        }
        Ok(())
    }

    /// `DELETE /v2/load_balancers/{load_balancer_id}/forwarding_rules` (requires confirmation token).
    pub fn remove_load_balancer_forwarding_rules(
        &self,
        lb_id: i64,
        body: &ForwardingRulesRequest,
        _confirm: &ConfirmedMutationToken,
    ) -> Result<(), ApiError> {
        self.delete_json(&format!("/v2/load_balancers/{lb_id}/forwarding_rules"), body)?;
        Ok(())
    }

    // -----------------------------------------------------------------------
    // DNS Domains & Records
    // -----------------------------------------------------------------------

    /// `GET /v2/domains` (all pages).
    pub fn list_domains(&self) -> Result<Vec<Domain>, ApiError> {
        fetch_all_pages(|page, per_page| {
            let resp: DomainsResponse =
                self.get_json(&format!("/v2/domains?page={page}&per_page={per_page}"))?;
            Ok(PageResult {
                total: Some(resp.meta.total as usize),
                items: resp.domains,
            })
        })
    }

    /// `GET /v2/domains/nameservers`
    pub fn get_local_nameservers(&self) -> Result<Vec<String>, ApiError> {
        let resp: LocalNameserversResponse = self.get_json("/v2/domains/nameservers")?;
        Ok(resp.local_nameservers)
    }

    /// `POST /v2/domains/refresh_nameserver_cache`
    ///
    /// Note: reload-only cache operation with no record mutations (`queries.ts`: "history: n/a"),
    /// so it does not require a confirmation token and never retries.
    pub fn refresh_nameserver_cache(&self) -> Result<(), ApiError> {
        let resp = self.send_raw(
            HttpMethod::Post,
            "/v2/domains/refresh_nameserver_cache",
            None,
            None,
            None,
        )?;
        if !resp.is_ok() {
            return Err(response_failure(&resp));
        }
        Ok(())
    }

    /// `POST /v2/domains` (requires confirmation token).
    pub fn create_domain(
        &self,
        body: &DomainRequest,
        _confirm: &ConfirmedMutationToken,
    ) -> Result<Domain, ApiError> {
        let resp: DomainResponse = self.post_json("/v2/domains", body)?;
        Ok(resp.domain)
    }

    /// `DELETE /v2/domains/{domain_name}` (requires confirmation token).
    pub fn delete_domain(
        &self,
        domain_name: &str,
        _confirm: &ConfirmedMutationToken,
    ) -> Result<(), ApiError> {
        self.delete_empty(&format!(
            "/v2/domains/{}",
            encode_query_segment(domain_name)
        ))?;
        Ok(())
    }

    /// `GET /v2/domains/{domain_name}/records` (all pages).
    pub fn list_domain_records(&self, domain_name: &str) -> Result<Vec<DomainRecord>, ApiError> {
        let encoded = encode_query_segment(domain_name);
        fetch_all_pages(|page, per_page| {
            let resp: DomainRecordsResponse = self.get_json(&format!(
                "/v2/domains/{encoded}/records?page={page}&per_page={per_page}"
            ))?;
            Ok(PageResult {
                total: Some(resp.meta.total as usize),
                items: resp.domain_records,
            })
        })
    }

    /// `POST /v2/domains/{domain_name}/records` (requires confirmation token).
    pub fn create_domain_record(
        &self,
        domain_name: &str,
        body: &DomainRecordRequest,
        _confirm: &ConfirmedMutationToken,
    ) -> Result<DomainRecord, ApiError> {
        let resp: DomainRecordResponse = self.post_json(
            &format!("/v2/domains/{}/records", encode_query_segment(domain_name)),
            body,
        )?;
        Ok(resp.domain_record)
    }

    /// `PUT /v2/domains/{domain_name}/records/{record_id}` (requires confirmation token).
    pub fn update_domain_record(
        &self,
        domain_name: &str,
        record_id: i64,
        body: &UpdateDomainRecordRequest,
        _confirm: &ConfirmedMutationToken,
    ) -> Result<DomainRecord, ApiError> {
        let resp: DomainRecordResponse = self.put_json(
            &format!(
                "/v2/domains/{}/records/{record_id}",
                encode_query_segment(domain_name)
            ),
            body,
        )?;
        Ok(resp.domain_record)
    }

    /// `DELETE /v2/domains/{domain_name}/records/{record_id}` (requires confirmation token).
    pub fn delete_domain_record(
        &self,
        domain_name: &str,
        record_id: i64,
        _confirm: &ConfirmedMutationToken,
    ) -> Result<(), ApiError> {
        self.delete_empty(&format!(
            "/v2/domains/{}/records/{record_id}",
            encode_query_segment(domain_name)
        ))?;
        Ok(())
    }

    // -----------------------------------------------------------------------
    // SSH Keys
    // -----------------------------------------------------------------------

    /// `GET /v2/account/keys` (all pages).
    pub fn list_ssh_keys(&self) -> Result<Vec<SshKey>, ApiError> {
        fetch_all_pages(|page, per_page| {
            let resp: SshKeysResponse = self.get_json(&format!(
                "/v2/account/keys?page={page}&per_page={per_page}"
            ))?;
            Ok(PageResult {
                total: Some(resp.meta.total as usize),
                items: resp.ssh_keys,
            })
        })
    }

    /// `POST /v2/account/keys` (requires confirmation token).
    pub fn create_ssh_key(
        &self,
        body: &SshKeyRequest,
        _confirm: &ConfirmedMutationToken,
    ) -> Result<SshKey, ApiError> {
        let resp: SshKeyResponse = self.post_json("/v2/account/keys", body)?;
        Ok(resp.ssh_key)
    }

    /// `PUT /v2/account/keys/{key_id}` (requires confirmation token).
    pub fn update_ssh_key(
        &self,
        key_id: i64,
        body: &UpdateSshKeyRequest,
        _confirm: &ConfirmedMutationToken,
    ) -> Result<SshKey, ApiError> {
        let resp: SshKeyResponse = self.put_json(&format!("/v2/account/keys/{key_id}"), body)?;
        Ok(resp.ssh_key)
    }

    /// `DELETE /v2/account/keys/{key_id}` (requires confirmation token).
    pub fn delete_ssh_key(
        &self,
        key_id: i64,
        _confirm: &ConfirmedMutationToken,
    ) -> Result<(), ApiError> {
        self.delete_empty(&format!("/v2/account/keys/{key_id}"))?;
        Ok(())
    }

    // -----------------------------------------------------------------------
    // Reverse DNS (IPv6)
    // -----------------------------------------------------------------------

    /// `GET /v2/reverse_names/ipv6`
    pub fn get_ipv6_reverse_nameservers(&self) -> Result<Vec<String>, ApiError> {
        let resp: ReverseNameServersResponse = self.get_json("/v2/reverse_names/ipv6")?;
        Ok(resp.reverse_nameservers)
    }

    /// `POST /v2/reverse_names/ipv6` (requires confirmation token).
    pub fn update_ipv6_reverse_nameservers(
        &self,
        reverse_nameservers: Vec<String>,
        _confirm: &ConfirmedMutationToken,
    ) -> Result<(), ApiError> {
        let body = ReverseNameserversRequest {
            reverse_nameservers,
        };
        let resp = self.post_json_raw("/v2/reverse_names/ipv6", Some(&body), None)?;
        if !resp.is_ok() {
            return Err(response_failure(&resp));
        }
        Ok(())
    }
}
