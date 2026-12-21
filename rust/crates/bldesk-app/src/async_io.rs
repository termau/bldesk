//! Background thread runner for API calls, OS keyring I/O, TCP probes, traceroute,
//! system `ssh-keygen`, and Ask BinaryLane help requests.
//!
//! All blocking I/O runs off the UI thread and delivers [`AsyncResult`] values through an
//! `mpsc::Receiver` drained cleanly by `shell.rs` on poll ticks.

use std::net::{TcpStream, ToSocketAddrs};
use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant};

use bldesk_core::api::client::{BinaryLaneClient, DEFAULT_BASE_URL, SharedTransportState};
use bldesk_core::api::errors::ApiError;
use bldesk_core::api::schema::{
    Action, Backup, CreateServerRequest, DiagnosticAction, DomainRecord, FwRule, Kernel,
    LicensedSoftware, SampleSet, SampleSetsQuery, SizesFilter, SubmittableActionBody,
    ThresholdAlert, VpcMember,
};
use bldesk_core::confirm::{
    ChangeId, ConfirmedMutationToken, ReviewedCreateServer, ReviewedPalettePlan,
};
use bldesk_core::help::{HelpAnswer, HelpApiClient};
use rune::credentials::{CredentialError, Credentials};

use crate::state::{FleetData, PendingMutation};

/// CLI/environment configuration for connecting to a mock or configured API base URL.
#[derive(Clone, Debug)]
pub struct CliConfig {
    pub api_base_url: String,
    pub token: Option<String>,
}

impl CliConfig {
    pub fn from_env_and_args(args: &[String]) -> Self {
        let mut api_base_url = std::env::var("BLDESK_API_URL")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| DEFAULT_BASE_URL.to_owned());
        let mut token = std::env::var("BLDESK_TEST_TOKEN")
            .ok()
            .filter(|s| !s.trim().is_empty());

        let mut i = 0;
        while i < args.len() {
            match args[i].as_str() {
                "--api-base" => {
                    if let Some(v) = args.get(i + 1) {
                        api_base_url = v.clone();
                        i += 1;
                    }
                }
                "--token" => {
                    if let Some(v) = args.get(i + 1) {
                        token = Some(v.clone());
                        i += 1;
                    }
                }
                _ => {}
            }
            i += 1;
        }
        Self {
            api_base_url,
            token,
        }
    }
}

/// Result produced by any background task.
#[derive(Debug)]
#[allow(clippy::large_enum_variant)]
pub enum AsyncResult {
    FleetLoaded(Result<FleetData, ApiError>),
    ServerDetailLoaded {
        server_id: i64,
        firewalls: Option<Vec<FwRule>>,
        backups: Option<Vec<Backup>>,
        user_data: Option<String>,
        threshold_alerts: Option<Vec<ThresholdAlert>>,
        kernels: Option<Vec<Kernel>>,
        software: Option<Vec<LicensedSoftware>>,
    },
    SampleSetsLoaded {
        server_id: i64,
        result: Result<Vec<SampleSet>, ApiError>,
    },
    DomainRecordsLoaded {
        domain_name: String,
        result: Result<Vec<DomainRecord>, ApiError>,
    },
    VpcMembersLoaded {
        vpc_id: i64,
        result: Result<Vec<VpcMember>, ApiError>,
    },
    MutationFinished {
        label: String,
        change_id: Option<ChangeId>,
        action: Option<Action>,
        result: Result<String, ApiError>,
    },
    DiagnosticFinished {
        server_id: i64,
        action: DiagnosticAction,
        result: Result<Action, ApiError>,
    },
    ReachabilityResult {
        server_id: i64,
        host: String,
        port: u16,
        reachable: bool,
        latency_ms: Option<u64>,
        detail: String,
    },
    TracerouteResult {
        server_id: i64,
        host: String,
        output: Result<String, String>,
    },
    KeygenResult(Result<PathBuf, String>),
    KeyringLoaded {
        profile_id: String,
        result: Result<Option<String>, CredentialError>,
    },
    KeyringSaved {
        profile_id: String,
        result: Result<(), CredentialError>,
    },
    KeyringDeleted {
        profile_id: String,
        result: Result<bool, CredentialError>,
    },
    HelpSuggest(Result<Vec<String>, String>),
    HelpAnswer(Result<HelpAnswer, String>),
}

/// Single-process background job runner backed by `std::thread` + `mpsc`.
pub struct AsyncRunner {
    tx: Sender<AsyncResult>,
    rx: Receiver<AsyncResult>,
    transport: Arc<SharedTransportState>,
}

impl Default for AsyncRunner {
    fn default() -> Self {
        Self::new()
    }
}

impl AsyncRunner {
    pub fn new() -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            tx,
            rx,
            transport: SharedTransportState::new(),
        }
    }

    /// Drains all completed background results without blocking the UI thread.
    pub fn drain(&self) -> Vec<AsyncResult> {
        let mut out = Vec::new();
        while let Ok(item) = self.rx.try_recv() {
            out.push(item);
        }
        out
    }

    fn build_client(
        base_url: &str,
        token: &str,
        state: Arc<SharedTransportState>,
    ) -> BinaryLaneClient {
        BinaryLaneClient::new(token)
            .with_base_url(base_url)
            .with_shared_state(state)
    }

    /// Fetches all fleet, billing, network, and account collections off the UI thread.
    pub fn fetch_fleet(&self, base_url: String, token: String) {
        let tx = self.tx.clone();
        let state = Arc::clone(&self.transport);
        thread::spawn(move || {
            let client = Self::build_client(&base_url, &token, state);
            let result = (|| -> Result<FleetData, ApiError> {
                let mut data = FleetData {
                    servers: client.list_servers()?,
                    ..FleetData::default()
                };
                data.account = client.get_account().ok();
                data.balance = client.get_balance().ok();
                data.sizes = client
                    .list_sizes(&SizesFilter::default())
                    .unwrap_or_default();
                data.regions = client.list_regions().unwrap_or_default();
                data.images = client.list_images(None).unwrap_or_default();
                data.vpcs = client.list_vpcs().unwrap_or_default();
                data.load_balancers = client.list_load_balancers().unwrap_or_default();
                if let Ok(avail) = client.get_load_balancer_availability() {
                    data.lb_availability = avail.load_balancer_availability_options;
                }
                data.domains = client.list_domains().unwrap_or_default();
                data.local_nameservers = client.get_local_nameservers().unwrap_or_default();
                data.ssh_keys = client.list_ssh_keys().unwrap_or_default();
                data.ipv6_reverse_ns = client.get_ipv6_reverse_nameservers().unwrap_or_default();
                if let Ok(page) = client.get_invoices(1, 50) {
                    data.invoices = page.invoices;
                }
                data.unpaid_invoices = client.get_unpaid_invoices().unwrap_or_default();
                if let Ok((actions, _)) = client.list_actions(1, 50) {
                    data.actions = actions;
                }
                if let Ok(du) = client.list_data_usages() {
                    for item in du {
                        data.data_usage.insert(item.server_id, item);
                    }
                }
                data.threshold_alert_server_ids =
                    client.get_fleet_threshold_alerts().unwrap_or_default();
                for srv in &data.servers {
                    if let Ok(Some(ss)) = client.get_latest_sample_set(srv.id) {
                        data.latest_sample_sets.insert(srv.id, ss);
                    }
                }
                data.loaded_from_api = true;
                data.last_refresh_unix = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .ok()
                    .map(|d| d.as_secs());
                Ok(data)
            })();
            let _ = tx.send(AsyncResult::FleetLoaded(result));
        });
    }

    /// Fetches per-server detail collections (firewall, backups, cloud-init, alerts, kernels).
    pub fn fetch_server_detail(&self, base_url: String, token: String, server_id: i64) {
        let tx = self.tx.clone();
        let state = Arc::clone(&self.transport);
        thread::spawn(move || {
            let client = Self::build_client(&base_url, &token, state);
            let _ = tx.send(AsyncResult::ServerDetailLoaded {
                server_id,
                firewalls: client.get_firewall_rules(server_id).ok(),
                backups: client.list_server_backups(server_id).ok(),
                user_data: client.get_server_user_data(server_id).ok().flatten(),
                threshold_alerts: client.get_server_threshold_alerts(server_id).ok(),
                kernels: client.get_server_kernels(server_id).ok(),
                software: client.get_server_software(server_id).ok(),
            });
        });
    }

    pub fn fetch_sample_sets(
        &self,
        base_url: String,
        token: String,
        server_id: i64,
        query: SampleSetsQuery,
    ) {
        let tx = self.tx.clone();
        let state = Arc::clone(&self.transport);
        thread::spawn(move || {
            let client = Self::build_client(&base_url, &token, state);
            let result = client.get_sample_sets(server_id, &query);
            let _ = tx.send(AsyncResult::SampleSetsLoaded { server_id, result });
        });
    }

    pub fn fetch_domain_records(&self, base_url: String, token: String, domain_name: String) {
        let tx = self.tx.clone();
        let state = Arc::clone(&self.transport);
        thread::spawn(move || {
            let client = Self::build_client(&base_url, &token, state);
            let result = client.list_domain_records(&domain_name);
            let _ = tx.send(AsyncResult::DomainRecordsLoaded {
                domain_name,
                result,
            });
        });
    }

    pub fn fetch_vpc_members(&self, base_url: String, token: String, vpc_id: i64) {
        let tx = self.tx.clone();
        let state = Arc::clone(&self.transport);
        thread::spawn(move || {
            let client = Self::build_client(&base_url, &token, state);
            let result = client.list_vpc_members(vpc_id);
            let _ = tx.send(AsyncResult::VpcMembersLoaded { vpc_id, result });
        });
    }

    /// Runs a read-only diagnostic action (`Ping`, `IsRunning`, `Uptime`) — requires no confirm token.
    pub fn run_diagnostic(
        &self,
        base_url: String,
        token: String,
        server_id: i64,
        action: DiagnosticAction,
    ) {
        let tx = self.tx.clone();
        let state = Arc::clone(&self.transport);
        thread::spawn(move || {
            let client = Self::build_client(&base_url, &token, state);
            let result = client.submit_diagnostic(server_id, action);
            let _ = tx.send(AsyncResult::DiagnosticFinished {
                server_id,
                action,
                result,
            });
        });
    }

    /// Dispatches a confirmed mutation using the unforgeable [`ConfirmedMutationToken`].
    pub fn dispatch_confirmed(
        &self,
        base_url: String,
        token: String,
        pending: PendingMutation,
        change_id: Option<ChangeId>,
        confirm: ConfirmedMutationToken,
    ) {
        let tx = self.tx.clone();
        let state = Arc::clone(&self.transport);
        thread::spawn(move || {
            let client = Self::build_client(&base_url, &token, state);
            let (label, action, result) = match pending {
                PendingMutation::ServerAction {
                    server_id,
                    body,
                    label,
                } => match client.submit_server_action(server_id, body, &confirm) {
                    Ok(a) => (label, a, Ok("Submitted".to_owned())),
                    Err(e) => (label, None, Err(e)),
                },
                PendingMutation::CancelServer { server_id, reason } => {
                    match client.cancel_server(server_id, reason.as_deref(), &confirm) {
                        Ok(()) => ("Cancel server".to_owned(), None, Ok("Submitted".to_owned())),
                        Err(e) => ("Cancel server".to_owned(), None, Err(e)),
                    }
                }
                PendingMutation::UpdateFirewall { server_id, rules } => {
                    match client.update_firewall_rules(server_id, rules, &confirm) {
                        Ok(a) => ("Update firewall".to_owned(), a, Ok("Saved".to_owned())),
                        Err(e) => ("Update firewall".to_owned(), None, Err(e)),
                    }
                }
                PendingMutation::TakeBackup { server_id, params } => {
                    match client.take_backup(server_id, &params, &confirm) {
                        Ok(a) => ("Take backup".to_owned(), a, Ok("Submitted".to_owned())),
                        Err(e) => ("Take backup".to_owned(), None, Err(e)),
                    }
                }
                PendingMutation::UploadBackup { server_id, body } => {
                    match client.upload_backup(server_id, &body, &confirm) {
                        Ok(a) => (
                            "Upload backup".to_owned(),
                            Some(a),
                            Ok("Submitted".to_owned()),
                        ),
                        Err(e) => ("Upload backup".to_owned(), None, Err(e)),
                    }
                }
                PendingMutation::CreateVpc { body } => match client.create_vpc(&body, &confirm) {
                    Ok(v) => (
                        "Create VPC".to_owned(),
                        None,
                        Ok(format!("Created VPC {}", v.name)),
                    ),
                    Err(e) => ("Create VPC".to_owned(), None, Err(e)),
                },
                PendingMutation::UpdateVpc { vpc_id, body } => {
                    match client.update_vpc(vpc_id, &body, &confirm) {
                        Ok(v) => (
                            "Update VPC".to_owned(),
                            None,
                            Ok(format!("Updated VPC {}", v.name)),
                        ),
                        Err(e) => ("Update VPC".to_owned(), None, Err(e)),
                    }
                }
                PendingMutation::PatchVpc { vpc_id, body } => {
                    match client.patch_vpc(vpc_id, &body, &confirm) {
                        Ok(v) => (
                            "Update VPC".to_owned(),
                            None,
                            Ok(format!("Updated VPC {}", v.name)),
                        ),
                        Err(e) => ("Update VPC".to_owned(), None, Err(e)),
                    }
                }
                PendingMutation::DeleteVpc { vpc_id } => {
                    match client.delete_vpc(vpc_id, &confirm) {
                        Ok(()) => ("Delete VPC".to_owned(), None, Ok("Deleted VPC".to_owned())),
                        Err(e) => ("Delete VPC".to_owned(), None, Err(e)),
                    }
                }
                PendingMutation::CreateLoadBalancer { body } => {
                    match client.create_load_balancer(&body, &confirm) {
                        Ok(lb) => (
                            "Create load balancer".to_owned(),
                            None,
                            Ok(format!("Created {}", lb.name)),
                        ),
                        Err(e) => ("Create load balancer".to_owned(), None, Err(e)),
                    }
                }
                PendingMutation::UpdateLoadBalancer { lb_id, body } => {
                    match client.update_load_balancer(lb_id, &body, &confirm) {
                        Ok(lb) => (
                            "Update load balancer".to_owned(),
                            None,
                            Ok(format!("Updated {}", lb.name)),
                        ),
                        Err(e) => ("Update load balancer".to_owned(), None, Err(e)),
                    }
                }
                PendingMutation::DeleteLoadBalancer { lb_id } => {
                    match client.delete_load_balancer(lb_id, &confirm) {
                        Ok(()) => (
                            "Delete load balancer".to_owned(),
                            None,
                            Ok("Deleted load balancer".to_owned()),
                        ),
                        Err(e) => ("Delete load balancer".to_owned(), None, Err(e)),
                    }
                }
                PendingMutation::AddLoadBalancerServers { lb_id, server_ids } => {
                    match client.add_load_balancer_servers(lb_id, server_ids, &confirm) {
                        Ok(()) => (
                            "Attach LB servers".to_owned(),
                            None,
                            Ok("Attached servers".to_owned()),
                        ),
                        Err(e) => ("Attach LB servers".to_owned(), None, Err(e)),
                    }
                }
                PendingMutation::RemoveLoadBalancerServers { lb_id, server_ids } => {
                    match client.remove_load_balancer_servers(lb_id, server_ids, &confirm) {
                        Ok(()) => (
                            "Detach LB servers".to_owned(),
                            None,
                            Ok("Detached servers".to_owned()),
                        ),
                        Err(e) => ("Detach LB servers".to_owned(), None, Err(e)),
                    }
                }
                PendingMutation::AddLoadBalancerForwardingRules { lb_id, body } => {
                    match client.add_load_balancer_forwarding_rules(lb_id, &body, &confirm) {
                        Ok(()) => (
                            "Add forwarding rules".to_owned(),
                            None,
                            Ok("Added rules".to_owned()),
                        ),
                        Err(e) => ("Add forwarding rules".to_owned(), None, Err(e)),
                    }
                }
                PendingMutation::RemoveLoadBalancerForwardingRules { lb_id, body } => {
                    match client.remove_load_balancer_forwarding_rules(lb_id, &body, &confirm) {
                        Ok(()) => (
                            "Remove forwarding rules".to_owned(),
                            None,
                            Ok("Removed rules".to_owned()),
                        ),
                        Err(e) => ("Remove forwarding rules".to_owned(), None, Err(e)),
                    }
                }
                PendingMutation::CreateDomain { body } => {
                    match client.create_domain(&body, &confirm) {
                        Ok(d) => (
                            "Add domain".to_owned(),
                            None,
                            Ok(format!("Added {}", d.name)),
                        ),
                        Err(e) => ("Add domain".to_owned(), None, Err(e)),
                    }
                }
                PendingMutation::DeleteDomain { domain_name } => {
                    match client.delete_domain(&domain_name, &confirm) {
                        Ok(()) => (
                            "Delete domain".to_owned(),
                            None,
                            Ok(format!("Deleted {domain_name}")),
                        ),
                        Err(e) => ("Delete domain".to_owned(), None, Err(e)),
                    }
                }
                PendingMutation::CreateDomainRecord { domain_name, body } => {
                    match client.create_domain_record(&domain_name, &body, &confirm) {
                        Ok(_) => (
                            "Add DNS record".to_owned(),
                            None,
                            Ok("Record added".to_owned()),
                        ),
                        Err(e) => ("Add DNS record".to_owned(), None, Err(e)),
                    }
                }
                PendingMutation::UpdateDomainRecord {
                    domain_name,
                    record_id,
                    body,
                } => match client.update_domain_record(&domain_name, record_id, &body, &confirm) {
                    Ok(_) => (
                        "Update DNS record".to_owned(),
                        None,
                        Ok("Record updated".to_owned()),
                    ),
                    Err(e) => ("Update DNS record".to_owned(), None, Err(e)),
                },
                PendingMutation::DeleteDomainRecord {
                    domain_name,
                    record_id,
                } => match client.delete_domain_record(&domain_name, record_id, &confirm) {
                    Ok(()) => (
                        "Delete DNS record".to_owned(),
                        None,
                        Ok("Record deleted".to_owned()),
                    ),
                    Err(e) => ("Delete DNS record".to_owned(), None, Err(e)),
                },
                PendingMutation::CreateSshKey { body } => {
                    match client.create_ssh_key(&body, &confirm) {
                        Ok(k) => (
                            "Add SSH key".to_owned(),
                            None,
                            Ok(format!("Added {}", k.name.as_deref().unwrap_or("SSH key"))),
                        ),
                        Err(e) => ("Add SSH key".to_owned(), None, Err(e)),
                    }
                }
                PendingMutation::UpdateSshKey { key_id, body } => {
                    match client.update_ssh_key(key_id, &body, &confirm) {
                        Ok(k) => (
                            "Update SSH key".to_owned(),
                            None,
                            Ok(format!(
                                "Updated {}",
                                k.name.as_deref().unwrap_or("SSH key")
                            )),
                        ),
                        Err(e) => ("Update SSH key".to_owned(), None, Err(e)),
                    }
                }
                PendingMutation::DeleteSshKey { key_id } => {
                    match client.delete_ssh_key(key_id, &confirm) {
                        Ok(()) => (
                            "Delete SSH key".to_owned(),
                            None,
                            Ok("Deleted key".to_owned()),
                        ),
                        Err(e) => ("Delete SSH key".to_owned(), None, Err(e)),
                    }
                }
                PendingMutation::UpdateIpv6ReverseNs { nameservers } => {
                    match client.update_ipv6_reverse_nameservers(nameservers, &confirm) {
                        Ok(()) => (
                            "Update IPv6 rDNS".to_owned(),
                            None,
                            Ok("Updated".to_owned()),
                        ),
                        Err(e) => ("Update IPv6 rDNS".to_owned(), None, Err(e)),
                    }
                }
                PendingMutation::LocalOnly { .. } => {
                    ("Local update".to_owned(), None, Ok("Applied".to_owned()))
                }
                PendingMutation::CreateServer { .. } | PendingMutation::PaletteBatch { .. } => {
                    ("Review required".to_owned(), None, Ok("Skipped".to_owned()))
                }
            };
            let _ = tx.send(AsyncResult::MutationFinished {
                label,
                change_id,
                action,
                result,
            });
        });
    }

    /// Dispatches `create_server` with an unforgeable [`ReviewedCreateServer`] token.
    pub fn dispatch_create_server(
        &self,
        base_url: String,
        token: String,
        body: CreateServerRequest,
        change_id: Option<ChangeId>,
        reviewed: ReviewedCreateServer,
    ) {
        let tx = self.tx.clone();
        let state = Arc::clone(&self.transport);
        thread::spawn(move || {
            let client = Self::build_client(&base_url, &token, state);
            let result = client
                .create_server(&body, &reviewed)
                .map(|srv| format!("Created server {}", srv.name));
            let _ = tx.send(AsyncResult::MutationFinished {
                label: "Create server".to_owned(),
                change_id,
                action: None,
                result,
            });
        });
    }

    /// Dispatches a palette batch using an unforgeable [`ReviewedPalettePlan`] token.
    #[allow(clippy::too_many_arguments)]
    pub fn dispatch_palette_batch(
        &self,
        base_url: String,
        token: String,
        server_ids: Vec<i64>,
        body: SubmittableActionBody,
        label: String,
        change_id: Option<ChangeId>,
        reviewed: ReviewedPalettePlan,
    ) {
        let tx = self.tx.clone();
        let state = Arc::clone(&self.transport);
        thread::spawn(move || {
            let client = Self::build_client(&base_url, &token, state);
            let outcomes = client.submit_palette_action_batch(&server_ids, body, &reviewed);
            let ok_count = outcomes.iter().filter(|o| o.result.is_ok()).count();
            let _ = tx.send(AsyncResult::MutationFinished {
                label,
                change_id,
                action: None,
                result: Ok(format!("{ok_count}/{} submitted", outcomes.len())),
            });
        });
    }

    /// Probes TCP reachability to `host:port` off the UI thread.
    pub fn probe_tcp(&self, server_id: i64, host: String, port: u16) {
        let tx = self.tx.clone();
        thread::spawn(move || {
            let start = Instant::now();
            let addr_str = format!("{host}:{port}");
            let outcome = addr_str
                .to_socket_addrs()
                .ok()
                .and_then(|mut it| it.next())
                .ok_or_else(|| "Could not resolve host".to_owned())
                .and_then(|addr| {
                    TcpStream::connect_timeout(&addr, Duration::from_secs(3))
                        .map(|_| start.elapsed().as_millis() as u64)
                        .map_err(|e| e.to_string())
                });
            let (reachable, latency_ms, detail) = match outcome {
                Ok(ms) => (true, Some(ms), format!("TCP {port} open ({ms} ms)")),
                Err(e) => (false, None, format!("TCP {port} unreachable: {e}")),
            };
            let _ = tx.send(AsyncResult::ReachabilityResult {
                server_id,
                host,
                port,
                reachable,
                latency_ms,
                detail,
            });
        });
    }

    /// Runs `traceroute` / `tracepath` on demand off the UI thread.
    pub fn run_traceroute(&self, server_id: i64, host: String) {
        let tx = self.tx.clone();
        thread::spawn(move || {
            if host.trim().is_empty() || host.starts_with('-') {
                let _ = tx.send(AsyncResult::TracerouteResult {
                    server_id,
                    host,
                    output: Err("Invalid target host".to_owned()),
                });
                return;
            }
            let output = Command::new("traceroute")
                .args(["-m", "15", "-w", "2", &host])
                .output()
                .or_else(|_| Command::new("tracepath").args(["-m", "15", &host]).output())
                .map_err(|e| format!("traceroute/tracepath unavailable: {e}"))
                .map(|o| String::from_utf8_lossy(&o.stdout).into_owned());
            let _ = tx.send(AsyncResult::TracerouteResult {
                server_id,
                host,
                output,
            });
        });
    }

    /// Invokes system `ssh-keygen` into `~/.ssh/<name>` off the UI thread.
    pub fn generate_ssh_keypair(&self, name: String, comment: String) {
        let tx = self.tx.clone();
        thread::spawn(move || {
            if bldesk_core::ssh::validate_key_name(&name).is_err() {
                let _ = tx.send(AsyncResult::KeygenResult(Err(
                    "Invalid SSH key file name".to_owned()
                )));
                return;
            }
            let Some(home) = std::env::var_os("HOME") else {
                let _ = tx.send(AsyncResult::KeygenResult(Err("HOME not set".to_owned())));
                return;
            };
            let path = PathBuf::from(home).join(".ssh").join(&name);
            let status = Command::new("ssh-keygen")
                .args([
                    "-t",
                    "ed25519",
                    "-N",
                    "",
                    "-C",
                    &comment,
                    "-f",
                    &path.to_string_lossy(),
                ])
                .status();
            let result = match status {
                Ok(s) if s.success() => Ok(path),
                Ok(s) => Err(format!("ssh-keygen exited with {s}")),
                Err(e) => Err(format!("Failed to run ssh-keygen: {e}")),
            };
            let _ = tx.send(AsyncResult::KeygenResult(result));
        });
    }

    /// Reads a profile token from the OS keyring off the UI thread.
    pub fn keyring_load(&self, profile_id: String) {
        let tx = self.tx.clone();
        thread::spawn(move || {
            let store = Credentials::system();
            let result = store
                .read_account(bldesk_core::APP_ID, &profile_id)
                .map(|opt| opt.and_then(|c| String::from_utf8(c.secret().to_vec()).ok()));
            let _ = tx.send(AsyncResult::KeyringLoaded { profile_id, result });
        });
    }

    /// Writes a profile token to the OS keyring off the UI thread.
    pub fn keyring_save(&self, profile_id: String, token: String) {
        let tx = self.tx.clone();
        thread::spawn(move || {
            let store = Credentials::system();
            let result = store.write_account(bldesk_core::APP_ID, &profile_id, token.as_bytes());
            let _ = tx.send(AsyncResult::KeyringSaved { profile_id, result });
        });
    }

    /// Deletes a profile token from the OS keyring off the UI thread.
    pub fn keyring_delete(&self, profile_id: String) {
        let tx = self.tx.clone();
        thread::spawn(move || {
            let store = Credentials::system();
            let result = store.delete_account(bldesk_core::APP_ID, &profile_id);
            let _ = tx.send(AsyncResult::KeyringDeleted { profile_id, result });
        });
    }

    /// Calls Ask BinaryLane (`https://uai.adamhomenet.com`) with visible query text only.
    pub fn ask_help(&self, query: String) {
        let tx = self.tx.clone();
        thread::spawn(move || {
            let client = HelpApiClient::default();
            let result = client.ask(&query);
            let _ = tx.send(AsyncResult::HelpAnswer(result));
        });
    }

    /// Requests Ask BinaryLane search suggestions with visible query text only.
    pub fn suggest_help(&self, query: String) {
        let tx = self.tx.clone();
        thread::spawn(move || {
            let client = HelpApiClient::default();
            let result = client.suggest(&query);
            let _ = tx.send(AsyncResult::HelpSuggest(result));
        });
    }
}
