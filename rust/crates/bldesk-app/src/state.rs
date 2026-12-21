//! Central `AppState`, shared `FleetData`, `AppIntent`, and `PendingMutation` contracts.
//!
//! Disjoint UI workers own their own sub-states and sub-messages inside their own modules:
//! - `@app-shell`:   `src/shell.rs`, `src/main.rs`, `src/views/{auth,history,settings,palette,help}.rs`
//! - `@app-fleet`:   `src/views/fleet.rs` (`FleetState` / `FleetMsg`)
//! - `@app-detail`:  `src/views/detail.rs` (`DetailState` / `DetailMsg`) + `src/views/terminal.rs` (`TerminalState` / `TerminalMsg`)
//! - `@app-network`: `src/views/network.rs` (`NetworkState` / `NetworkMsg`)

use std::collections::BTreeMap;

use bldesk_core::api::schema::{
    Account, Action, AvailableAdvancedServerFeatures, Backup, Balance, CreateLoadBalancerRequest,
    CreateServerRequest, CreateVpcRequest, DataUsage, DiagnosticAction, Domain, DomainRecord,
    DomainRecordRequest, DomainRequest, ForwardingRulesRequest, FwRule, FwRuleRequest, Image,
    Invoice, Kernel, LicensedSoftware, LoadBalancer, LoadBalancerAvailabilityOption,
    PatchVpcRequest, Region, SampleSet, Server, Size, SshKey, SshKeyRequest,
    SubmittableActionBody, TakeBackupParams, ThresholdAlert, UpdateDomainRecordRequest,
    UpdateLoadBalancerRequest, UpdateSshKeyRequest, UpdateVpcRequest, UploadImageRequest, Vpc,
    VpcMember,
};
use bldesk_core::confirm::{ChangeId, ConfirmRequest, HistoryStore};
use bldesk_core::failures::{FailureStore, TraySettings};
use bldesk_core::storage::{ProfileSummary, UnavailableKeyring, VaultStore};
use bldesk_core::tags::{TagColorMap, TagMap};
use bldesk_core::templates::ServerTemplate;
use bldesk_core::templates::jobs::TemplateJob;
use bldesk_core::ZOOM_DEFAULT;
use rune::TextEdit;

/// Top-level sidebar navigation sections.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ActiveSection {
    #[default]
    Servers,
    Heatmap,
    Firewall,
    NetworkMap,
    Vpcs,
    LoadBalancers,
    Dns,
    SshKeys,
    Templates,
    Account,
    Billing,
    History,
    Help,
    Settings,
}

impl ActiveSection {
    pub const ALL: &'static [ActiveSection] = &[
        Self::Servers,
        Self::Heatmap,
        Self::Firewall,
        Self::NetworkMap,
        Self::Vpcs,
        Self::LoadBalancers,
        Self::Dns,
        Self::SshKeys,
        Self::Templates,
        Self::Account,
        Self::Billing,
        Self::History,
        Self::Help,
        Self::Settings,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Servers => "Servers",
            Self::Heatmap => "Heatmap",
            Self::Firewall => "Firewall",
            Self::NetworkMap => "Network Map",
            Self::Vpcs => "VPCs",
            Self::LoadBalancers => "Load Balancers",
            Self::Dns => "DNS",
            Self::SshKeys => "SSH Keys",
            Self::Templates => "Templates",
            Self::Account => "Account",
            Self::Billing => "Billing",
            Self::History => "History",
            Self::Help => "Help",
            Self::Settings => "Settings",
        }
    }

    pub fn slug(self) -> &'static str {
        match self {
            Self::Servers => "servers",
            Self::Heatmap => "heatmap",
            Self::Firewall => "firewall",
            Self::NetworkMap => "map",
            Self::Vpcs => "vpcs",
            Self::LoadBalancers => "loadbalancers",
            Self::Dns => "dns",
            Self::SshKeys => "keys",
            Self::Templates => "templates",
            Self::Account => "account",
            Self::Billing => "billing",
            Self::History => "history",
            Self::Help => "help",
            Self::Settings => "settings",
        }
    }

    pub fn from_slug(slug: &str) -> Option<Self> {
        match slug.trim().to_ascii_lowercase().as_str() {
            "servers" | "home" | "fleet" => Some(Self::Servers),
            "heatmap" => Some(Self::Heatmap),
            "firewall" => Some(Self::Firewall),
            "map" | "network-map" | "networkmap" => Some(Self::NetworkMap),
            "vpcs" | "vpc" => Some(Self::Vpcs),
            "loadbalancers" | "load-balancers" | "lbs" => Some(Self::LoadBalancers),
            "dns" | "domains" => Some(Self::Dns),
            "keys" | "ssh-keys" | "sshkeys" => Some(Self::SshKeys),
            "templates" => Some(Self::Templates),
            "account" => Some(Self::Account),
            "billing" | "invoices" => Some(Self::Billing),
            "history" => Some(Self::History),
            "help" => Some(Self::Help),
            "settings" => Some(Self::Settings),
            _ => None,
        }
    }
}

/// All 11 sub-tabs under Server Detail (`ServerDetails.tsx`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ServerTab {
    #[default]
    Overview,
    Terminal,
    Usage,
    CloudInit,
    Network,
    Backups,
    Firewall,
    Settings,
    Recovery,
    ChangePlan,
    Cancel,
}

impl ServerTab {
    pub const ALL: &'static [ServerTab] = &[
        Self::Overview,
        Self::Terminal,
        Self::Usage,
        Self::CloudInit,
        Self::Network,
        Self::Backups,
        Self::Firewall,
        Self::Settings,
        Self::Recovery,
        Self::ChangePlan,
        Self::Cancel,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Overview => "Overview",
            Self::Terminal => "Terminal",
            Self::Usage => "Usage",
            Self::CloudInit => "Cloud-Init",
            Self::Network => "Network",
            Self::Backups => "Backups",
            Self::Firewall => "Firewall",
            Self::Settings => "Settings",
            Self::Recovery => "Recovery",
            Self::ChangePlan => "Change Plan",
            Self::Cancel => "Cancel",
        }
    }

    pub fn slug(self) -> &'static str {
        match self {
            Self::Overview => "overview",
            Self::Terminal => "terminal",
            Self::Usage => "usage",
            Self::CloudInit => "cloud-init",
            Self::Network => "network",
            Self::Backups => "backups",
            Self::Firewall => "firewall",
            Self::Settings => "settings",
            Self::Recovery => "recovery",
            Self::ChangePlan => "change-plan",
            Self::Cancel => "cancel",
        }
    }

    pub fn from_slug(slug: &str) -> Option<Self> {
        match slug.trim().to_ascii_lowercase().as_str() {
            "overview" => Some(Self::Overview),
            "terminal" | "ssh" | "console" | "remote-access" => Some(Self::Terminal),
            "usage" | "metrics" => Some(Self::Usage),
            "cloud-init" | "cloudinit" | "user-data" => Some(Self::CloudInit),
            "network" => Some(Self::Network),
            "backups" | "backup" => Some(Self::Backups),
            "firewall" => Some(Self::Firewall),
            "settings" | "alerts" => Some(Self::Settings),
            "recovery" | "rescue" => Some(Self::Recovery),
            "change-plan" | "changeplan" | "resize" => Some(Self::ChangePlan),
            "cancel" => Some(Self::Cancel),
            _ => None,
        }
    }
}

/// Active navigation state.
#[derive(Default)]
pub struct NavState {
    pub section: ActiveSection,
    pub selected_server_id: Option<i64>,
    pub server_tab: ServerTab,
    pub sidebar_filter: TextEdit,
    pub active_help_slug: String,
    pub active_help_anchor: Option<String>,
}

/// All fetched fleet/account data shared across views.
#[derive(Clone, Debug, Default)]
pub struct FleetData {
    pub servers: Vec<Server>,
    pub sizes: Vec<Size>,
    pub regions: Vec<Region>,
    pub images: Vec<Image>,
    pub vpcs: Vec<Vpc>,
    pub vpc_members: BTreeMap<i64, Vec<VpcMember>>,
    pub load_balancers: Vec<LoadBalancer>,
    pub lb_availability: Vec<LoadBalancerAvailabilityOption>,
    pub domains: Vec<Domain>,
    pub domain_records: BTreeMap<String, Vec<DomainRecord>>,
    pub local_nameservers: Vec<String>,
    pub ssh_keys: Vec<SshKey>,
    pub ipv6_reverse_ns: Vec<String>,
    pub account: Option<Account>,
    pub balance: Option<Balance>,
    pub invoices: Vec<Invoice>,
    pub unpaid_invoices: Vec<Invoice>,
    pub actions: Vec<Action>,
    pub sample_sets: BTreeMap<i64, Vec<SampleSet>>,
    pub latest_sample_sets: BTreeMap<i64, SampleSet>,
    pub data_usage: BTreeMap<i64, DataUsage>,
    pub threshold_alert_server_ids: Vec<i64>,
    pub server_threshold_alerts: BTreeMap<i64, Vec<ThresholdAlert>>,
    pub server_backups: BTreeMap<i64, Vec<Backup>>,
    pub server_firewalls: BTreeMap<i64, Vec<FwRule>>,
    pub server_user_data: BTreeMap<i64, String>,
    pub server_advanced_features: BTreeMap<i64, AvailableAdvancedServerFeatures>,
    pub server_kernels: BTreeMap<i64, Vec<Kernel>>,
    pub server_software: BTreeMap<i64, Vec<LicensedSoftware>>,
    pub os_software: BTreeMap<String, Vec<LicensedSoftware>>,
    pub loaded_from_api: bool,
    pub is_demo_fixture: bool,
    pub loading: bool,
    pub last_error: Option<String>,
    pub last_refresh_unix: Option<u64>,
}

impl FleetData {
    pub fn server(&self, id: i64) -> Option<&Server> {
        self.servers.iter().find(|s| s.id == id)
    }

    pub fn has_threshold_alert(&self, server_id: i64) -> bool {
        self.threshold_alert_server_ids.contains(&server_id)
    }

    /// Rich deterministic offline demo fixture for headless `--snap`/`--tree` scenes and tests.
    /// All prices, IDs, IPs, emails, and hostnames are strictly synthetic placeholders.
    pub fn demo_fixture() -> Self {
        let regions: Vec<Region> = serde_json::from_str(
            r#"[
                {"slug":"syd","name":"Sydney","available":true,"sizes":["std-1vcpu","std-2vcpu","std-4vcpu"]},
                {"slug":"mel","name":"Melbourne","available":true,"sizes":["std-1vcpu","std-2vcpu","std-4vcpu"]},
                {"slug":"bne","name":"Brisbane","available":true,"sizes":["std-1vcpu","std-2vcpu"]}
            ]"#,
        )
        .unwrap_or_default();

        let sizes: Vec<Size> = serde_json::from_str(
            r#"[
                {"slug":"std-1vcpu","available":true,"regions":["syd","mel","bne"],"vcpus":1,"memory":1024,"disk":25,"transfer":1.0,"price_monthly":10.0,"price_hourly":0.015,"options":{"disk":{"min":25,"max":500,"increment":25,"price_monthly":0.1},"memory":{"min":1024,"max":8192,"increment":1024,"price_monthly":5.0},"ipv4_addresses":{"min":1,"max":4,"increment":1,"price_monthly":2.0},"daily_backups":{"min":0,"max":14,"increment":1,"price_monthly":1.0},"weekly_backups":{"min":0,"max":4,"increment":1,"price_monthly":1.0},"monthly_backups":{"min":0,"max":12,"increment":1,"price_monthly":1.0}},"excess_transfer_cost_per_gigabyte":0.05,"cpu_description":"Synthetic 1 vCPU","storage_description":"NVMe","size_type":{"slug":"standard","name":"Standard","detail_title":"Standard","detail_summary":"Synthetic demo tier"}},
                {"slug":"std-2vcpu","available":true,"regions":["syd","mel","bne"],"vcpus":2,"memory":4096,"disk":60,"transfer":2.0,"price_monthly":20.0,"price_hourly":0.030,"options":{"disk":{"min":60,"max":500,"increment":20,"price_monthly":0.1},"memory":{"min":4096,"max":16384,"increment":2048,"price_monthly":5.0},"ipv4_addresses":{"min":1,"max":4,"increment":1,"price_monthly":2.0},"daily_backups":{"min":0,"max":14,"increment":1,"price_monthly":1.0},"weekly_backups":{"min":0,"max":4,"increment":1,"price_monthly":1.0},"monthly_backups":{"min":0,"max":12,"increment":1,"price_monthly":1.0}},"excess_transfer_cost_per_gigabyte":0.05,"cpu_description":"Synthetic 2 vCPU","storage_description":"NVMe","size_type":{"slug":"standard","name":"Standard","detail_title":"Standard","detail_summary":"Synthetic demo tier"}},
                {"slug":"std-4vcpu","available":true,"regions":["syd","mel"],"vcpus":4,"memory":8192,"disk":120,"transfer":4.0,"price_monthly":40.0,"price_hourly":0.060,"options":{"disk":{"min":120,"max":1000,"increment":40,"price_monthly":0.1},"memory":{"min":8192,"max":32768,"increment":4096,"price_monthly":5.0},"ipv4_addresses":{"min":1,"max":8,"increment":1,"price_monthly":2.0},"daily_backups":{"min":0,"max":14,"increment":1,"price_monthly":1.0},"weekly_backups":{"min":0,"max":4,"increment":1,"price_monthly":1.0},"monthly_backups":{"min":0,"max":12,"increment":1,"price_monthly":1.0}},"excess_transfer_cost_per_gigabyte":0.05,"cpu_description":"Synthetic 4 vCPU","storage_description":"NVMe","size_type":{"slug":"standard","name":"Standard","detail_title":"Standard","detail_summary":"Synthetic demo tier"}}
            ]"#,
        )
        .unwrap_or_default();

        let images: Vec<Image> = serde_json::from_str(
            r#"[
                {"id":101,"name":"Ubuntu 24.04 LTS","slug":"ubuntu-24-04","distribution":"Ubuntu","type":"distribution","public":true,"status":"available","regions":["syd","mel","bne"],"min_disk_size":20,"size_gigabytes":2.0,"created_at":"2026-01-01T00:00:00Z","description":"Demo Linux image","backup_ids":[]},
                {"id":102,"name":"Debian 12","slug":"debian-12","distribution":"Debian","type":"distribution","public":true,"status":"available","regions":["syd","mel","bne"],"min_disk_size":20,"size_gigabytes":1.5,"created_at":"2026-01-01T00:00:00Z","description":"Demo Debian image","backup_ids":[]}
            ]"#,
        )
        .unwrap_or_default();

        let servers: Vec<Server> = serde_json::from_str(
            r#"[
                {"id":1001,"name":"web-syd-01","status":"active","vcpus":2,"memory":4096,"disk":60,"created_at":"2026-03-01T01:00:00Z","region":{"slug":"syd","name":"Sydney","available":true,"sizes":["std-2vcpu"]},"size":{"slug":"std-2vcpu","available":true,"regions":["syd"],"vcpus":2,"memory":4096,"disk":60,"transfer":2.0,"price_monthly":20.0,"price_hourly":0.03},"size_slug":"std-2vcpu","image":{"id":101,"name":"Ubuntu 24.04 LTS","slug":"ubuntu-24-04","distribution":"Ubuntu","type":"distribution","public":true,"status":"available","regions":["syd"],"min_disk_size":20,"size_gigabytes":2.0,"created_at":"2026-01-01T00:00:00Z","description":"Demo","backup_ids":[]},"networks":{"v4":[{"ip_address":"203.0.113.10","netmask":"255.255.255.0","gateway":"203.0.113.1","type":"public","reverse_name":"web-syd-01.example.test"},{"ip_address":"10.240.0.10","netmask":"255.255.255.0","gateway":"10.240.0.1","type":"private"}],"v6":[{"ip_address":"2001:db8::10","netmask":64,"gateway":"2001:db8::1","type":"public"}]},"backup_ids":[5001],"features":[],"snapshot_ids":[],"locked":false,"vpc_id":200,"selected_size_options":{"disk":60,"memory":4096,"ipv4_addresses":1,"transfer":2.0},"failover_ips":[],"separate_private_network_interface":true},
                {"id":1002,"name":"db-syd-01","status":"active","vcpus":4,"memory":8192,"disk":120,"created_at":"2026-03-05T02:00:00Z","region":{"slug":"syd","name":"Sydney","available":true,"sizes":["std-4vcpu"]},"size":{"slug":"std-4vcpu","available":true,"regions":["syd"],"vcpus":4,"memory":8192,"disk":120,"transfer":4.0,"price_monthly":40.0,"price_hourly":0.06},"size_slug":"std-4vcpu","image":{"id":102,"name":"Debian 12","slug":"debian-12","distribution":"Debian","type":"distribution","public":true,"status":"available","regions":["syd"],"min_disk_size":20,"size_gigabytes":1.5,"created_at":"2026-01-01T00:00:00Z","description":"Demo","backup_ids":[]},"networks":{"v4":[{"ip_address":"203.0.113.11","netmask":"255.255.255.0","gateway":"203.0.113.1","type":"public"},{"ip_address":"10.240.0.11","netmask":"255.255.255.0","gateway":"10.240.0.1","type":"private"}],"v6":[]},"backup_ids":[5002],"features":[],"snapshot_ids":[],"locked":false,"vpc_id":200,"selected_size_options":{"disk":120,"memory":8192,"ipv4_addresses":1,"transfer":4.0},"failover_ips":[],"separate_private_network_interface":true},
                {"id":1003,"name":"api-mel-01","status":"active","vcpus":2,"memory":4096,"disk":60,"created_at":"2026-04-10T03:00:00Z","region":{"slug":"mel","name":"Melbourne","available":true,"sizes":["std-2vcpu"]},"size":{"slug":"std-2vcpu","available":true,"regions":["mel"],"vcpus":2,"memory":4096,"disk":60,"transfer":2.0,"price_monthly":20.0,"price_hourly":0.03},"size_slug":"std-2vcpu","image":{"id":101,"name":"Ubuntu 24.04 LTS","slug":"ubuntu-24-04","distribution":"Ubuntu","type":"distribution","public":true,"status":"available","regions":["mel"],"min_disk_size":20,"size_gigabytes":2.0,"created_at":"2026-01-01T00:00:00Z","description":"Demo","backup_ids":[]},"networks":{"v4":[{"ip_address":"198.51.100.20","netmask":"255.255.255.0","gateway":"198.51.100.1","type":"public"}],"v6":[]},"backup_ids":[],"features":[],"snapshot_ids":[],"locked":false,"selected_size_options":{"disk":60,"memory":4096,"ipv4_addresses":1,"transfer":2.0},"failover_ips":[]},
                {"id":1004,"name":"worker-bne-01","status":"off","vcpus":1,"memory":1024,"disk":25,"created_at":"2026-05-01T04:00:00Z","region":{"slug":"bne","name":"Brisbane","available":true,"sizes":["std-1vcpu"]},"size":{"slug":"std-1vcpu","available":true,"regions":["bne"],"vcpus":1,"memory":1024,"disk":25,"transfer":1.0,"price_monthly":10.0,"price_hourly":0.015},"size_slug":"std-1vcpu","image":{"id":101,"name":"Ubuntu 24.04 LTS","slug":"ubuntu-24-04","distribution":"Ubuntu","type":"distribution","public":true,"status":"available","regions":["bne"],"min_disk_size":20,"size_gigabytes":2.0,"created_at":"2026-01-01T00:00:00Z","description":"Demo","backup_ids":[]},"networks":{"v4":[{"ip_address":"192.0.2.30","netmask":"255.255.255.0","gateway":"192.0.2.1","type":"public"}],"v6":[]},"backup_ids":[],"features":[],"snapshot_ids":[],"locked":false,"selected_size_options":{"disk":25,"memory":1024,"ipv4_addresses":1,"transfer":1.0},"failover_ips":[]}
            ]"#,
        )
        .unwrap_or_default();

        let vpcs: Vec<Vpc> = serde_json::from_str(
            r#"[
                {"id":200,"name":"prod-syd-vpc","route_entries":[],"ip_range":"10.240.0.0/24"}
            ]"#,
        )
        .unwrap_or_default();

        let mut vpc_members = BTreeMap::new();
        if let Ok(members) = serde_json::from_str::<Vec<VpcMember>>(
            r#"[
                {"resource_type":"server","resource_id":1001,"name":"web-syd-01","ip_address":"10.240.0.10"},
                {"resource_type":"server","resource_id":1002,"name":"db-syd-01","ip_address":"10.240.0.11"}
            ]"#,
        ) {
            vpc_members.insert(200, members);
        }

        let load_balancers: Vec<LoadBalancer> = serde_json::from_str(
            r#"[
                {"id":300,"name":"edge-lb-syd","ip":"203.0.113.50","status":"active","forwarding_rules":[{"entry_protocol":"https"}],"health_check":{"protocol":"http","path":"/health"},"server_ids":[1001],"region":{"slug":"syd","name":"Sydney","available":true,"sizes":[]}}
            ]"#,
        )
        .unwrap_or_default();

        let domains: Vec<Domain> = serde_json::from_str(
            r#"[
                {"id":400,"name":"example.test","ttl":3600}
            ]"#,
        )
        .unwrap_or_default();

        let mut domain_records = BTreeMap::new();
        if let Ok(recs) = serde_json::from_str::<Vec<DomainRecord>>(
            r#"[
                {"id":1,"type":"A","name":"@","data":"203.0.113.50","ttl":3600},
                {"id":2,"type":"A","name":"web-syd-01","data":"203.0.113.10","ttl":3600},
                {"id":3,"type":"TXT","name":"@","data":"v=spf1 -all","ttl":3600}
            ]"#,
        ) {
            domain_records.insert("example.test".to_owned(), recs);
        }

        let ssh_keys: Vec<SshKey> = serde_json::from_str(
            r#"[
                {"id":1,"name":"demo-workstation","fingerprint":"SHA256:DEMO000000000000000000000000000000000000001","public_key":"ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIDEMOKEYPLACEHOLDER00000000000000000000000 demo@example.test","default":true}
            ]"#,
        )
        .unwrap_or_default();

        let account: Option<Account> = serde_json::from_str(
            r#"{"email":"demo@example.test","email_verified":true,"status":"active","status_message":"","server_limit":25,"two_factor_auth_enabled":true}"#,
        )
        .ok();

        let balance: Option<Balance> = serde_json::from_str(
            r#"{"month_to_date_usage":0.0,"account_balance":0.0,"month_to_date_balance":0.0,"generated_at":"2026-12-21T00:00:00Z","credit_card_payments":0.0}"#,
        )
        .ok();

        let mut server_firewalls = BTreeMap::new();
        if let Ok(web_rules) = serde_json::from_str::<Vec<FwRule>>(
            r#"[
                {"action":"accept","protocol":"tcp","destination_ports":["443"],"source_addresses":["0.0.0.0/0"],"destination_addresses":["0.0.0.0/0"],"description":"HTTPS"},
                {"action":"accept","protocol":"tcp","destination_ports":["22"],"source_addresses":["203.0.113.0/24"],"destination_addresses":["0.0.0.0/0"],"description":"Admin SSH"},
                {"action":"drop","protocol":"all","source_addresses":["0.0.0.0/0"],"destination_addresses":["0.0.0.0/0"],"description":"Default drop"}
            ]"#,
        ) {
            server_firewalls.insert(1001, web_rules);
        }
        if let Ok(db_rules) = serde_json::from_str::<Vec<FwRule>>(
            r#"[
                {"action":"accept","protocol":"tcp","destination_ports":["5432"],"source_addresses":["10.240.0.0/24"],"destination_addresses":["0.0.0.0/0"],"description":"VPC Postgres"},
                {"action":"drop","protocol":"all","source_addresses":["0.0.0.0/0"],"destination_addresses":["0.0.0.0/0"],"description":"Default drop"}
            ]"#,
        ) {
            server_firewalls.insert(1002, db_rules);
        }

        let mut server_user_data = BTreeMap::new();
        server_user_data.insert(
            1001,
            "#cloud-config\npackage_update: true\npackages:\n  - nginx\n".to_owned(),
        );

        let mut latest_sample_sets = BTreeMap::new();
        if let Ok(ss1) = serde_json::from_str::<SampleSet>(
            r#"{"period":{"start":"2026-12-21T00:00:00Z","end":"2026-12-21T00:05:00Z","data_interval":"five-minute"},"average":{"cpu":0.42,"memory":2.1,"storage":18.4,"transfer_in":120000,"transfer_out":480000,"storage_read_bytes_per_second":204800,"storage_write_bytes_per_second":102400,"storage_read_requests_per_second":12,"storage_write_requests_per_second":8}}"#,
        ) {
            latest_sample_sets.insert(1001, ss1);
        }
        if let Ok(ss2) = serde_json::from_str::<SampleSet>(
            r#"{"period":{"start":"2026-12-21T00:00:00Z","end":"2026-12-21T00:05:00Z","data_interval":"five-minute"},"average":{"cpu":1.85,"memory":6.4,"storage":84.2,"transfer_in":500000,"transfer_out":310000,"storage_read_bytes_per_second":1048576,"storage_write_bytes_per_second":512000,"storage_read_requests_per_second":90,"storage_write_requests_per_second":45}}"#,
        ) {
            latest_sample_sets.insert(1002, ss2);
        }

        Self {
            servers,
            sizes,
            regions,
            images,
            vpcs,
            vpc_members,
            load_balancers,
            domains,
            domain_records,
            local_nameservers: vec!["ns1.example.test".into(), "ns2.example.test".into()],
            ssh_keys,
            account,
            balance,
            server_firewalls,
            server_user_data,
            latest_sample_sets,
            threshold_alert_server_ids: vec![1002],
            is_demo_fixture: true,
            ..Self::default()
        }
    }
}

/// Active running action tracked in the bottom/header Action Tracker bar.
#[derive(Clone, Debug)]
pub struct TrackedAction {
    pub id: i64,
    pub server_id: Option<i64>,
    pub label: String,
    pub action_type: String,
    pub status: String,
    pub change_id: Option<ChangeId>,
    pub profile_id: String,
    pub error_message: Option<String>,
    pub requires_interaction: bool,
}

/// Local tag mutations that do not contact BinaryLane's API.
#[derive(Clone, Debug)]
pub enum LocalTagMutation {
    SetTag {
        server_ids: Vec<i64>,
        tag: String,
        present: bool,
    },
    SetColor {
        tag: String,
        color: String,
    },
    RenameTag {
        old_name: String,
        new_name: String,
    },
    ImportTagsJson(String),
}

/// Every confirmed mutating operation dispatched through `shell.rs` -> `async_io.rs`.
#[derive(Clone, Debug)]
#[allow(clippy::large_enum_variant)]
pub enum PendingMutation {
    ServerAction {
        server_id: i64,
        body: SubmittableActionBody,
        label: String,
    },
    CancelServer {
        server_id: i64,
        reason: Option<String>,
    },
    UpdateFirewall {
        server_id: i64,
        rules: Vec<FwRuleRequest>,
    },
    TakeBackup {
        server_id: i64,
        params: TakeBackupParams,
    },
    UploadBackup {
        server_id: i64,
        body: UploadImageRequest,
    },
    CreateServer {
        body: CreateServerRequest,
        follow_up_template: Option<ServerTemplate>,
    },
    CreateVpc {
        body: CreateVpcRequest,
    },
    UpdateVpc {
        vpc_id: i64,
        body: UpdateVpcRequest,
    },
    PatchVpc {
        vpc_id: i64,
        body: PatchVpcRequest,
    },
    DeleteVpc {
        vpc_id: i64,
    },
    CreateLoadBalancer {
        body: CreateLoadBalancerRequest,
    },
    UpdateLoadBalancer {
        lb_id: i64,
        body: UpdateLoadBalancerRequest,
    },
    DeleteLoadBalancer {
        lb_id: i64,
    },
    AddLoadBalancerServers {
        lb_id: i64,
        server_ids: Vec<i64>,
    },
    RemoveLoadBalancerServers {
        lb_id: i64,
        server_ids: Vec<i64>,
    },
    AddLoadBalancerForwardingRules {
        lb_id: i64,
        body: ForwardingRulesRequest,
    },
    RemoveLoadBalancerForwardingRules {
        lb_id: i64,
        body: ForwardingRulesRequest,
    },
    CreateDomain {
        body: DomainRequest,
    },
    DeleteDomain {
        domain_name: String,
    },
    CreateDomainRecord {
        domain_name: String,
        body: DomainRecordRequest,
    },
    UpdateDomainRecord {
        domain_name: String,
        record_id: i64,
        body: UpdateDomainRecordRequest,
    },
    DeleteDomainRecord {
        domain_name: String,
        record_id: i64,
    },
    CreateSshKey {
        body: SshKeyRequest,
    },
    UpdateSshKey {
        key_id: i64,
        body: UpdateSshKeyRequest,
    },
    DeleteSshKey {
        key_id: i64,
    },
    UpdateIpv6ReverseNs {
        nameservers: Vec<String>,
    },
    PaletteBatch {
        server_ids: Vec<i64>,
        body: SubmittableActionBody,
        label: String,
    },
    LocalOnly {
        tag_action: Option<LocalTagMutation>,
    },
}

/// Active state of the single shared Confirmation Dialog (`ConfirmContext.tsx`).
pub struct ConfirmDialogState {
    pub request: ConfirmRequest,
    pub pending: PendingMutation,
    pub typed_input: TextEdit,
    pub selected_reason: Option<String>,
    pub reason_detail: TextEdit,
    pub validation_error: Option<String>,
}

/// Shared intent enum returned by sub-view `update()` calls and handled centrally by `shell.rs`.
#[derive(Clone, Debug)]
#[allow(clippy::large_enum_variant)]
pub enum AppIntent {
    Navigate(ActiveSection),
    OpenServer(i64, ServerTab),
    OpenConfirm(ConfirmRequest, PendingMutation),
    OpenCreateServer(Option<ServerTemplate>),
    OpenHelp(String),
    OpenHelpAnchor(String, Option<String>),
    OpenSsh(i64),
    OpenPalette,
    OpenConsole(i64),
    RefreshFleet,
    RefreshServer(i64),
    LoadSampleSets {
        server_id: i64,
        range_key: String,
    },
    LoadDomainRecords(String),
    LoadVpcMembers(i64),
    SubmitDiagnostic(i64, DiagnosticAction),
    ProbeReachability {
        server_id: i64,
        host: String,
        port: u16,
    },
    RunTraceroute {
        server_id: i64,
        host: String,
    },
    GenerateKeyPair {
        name: String,
        comment: String,
    },
    AskHelp(String),
    ProceedAction(i64),
    NotifyFailure {
        title: String,
        detail: String,
    },
    CopyText {
        label: String,
        text: String,
    },
    OpenExternalUrl(String),
    ExportFile {
        suggested_name: String,
        contents: Vec<u8>,
    },
    ApplyLocalTag(LocalTagMutation),
    SetZoom(f32),
    ToggleDark,
    StatusToast(String),
}

/// Top-level application state owned by `bldesk-app`.
pub struct AppState {
    pub api_base_url: String,
    pub active_profile: Option<ProfileSummary>,
    pub active_token: Option<String>,
    pub profiles: Vec<ProfileSummary>,
    pub fleet: FleetData,
    pub nav: NavState,
    pub confirm: Option<ConfirmDialogState>,
    pub history: HistoryStore,
    pub failures: FailureStore,
    pub tags: TagMap,
    pub tag_colors: TagColorMap,
    pub tray_settings: TraySettings,
    pub vault: VaultStore,
    pub zoom: f32,
    pub dark: bool,
    pub active_actions: Vec<TrackedAction>,
    pub interaction_prompt: Option<Action>,
    pub template_jobs: Vec<TemplateJob>,
    pub toast: Option<String>,
    pub close_to_tray: bool,
    pub headless: bool,

    // Disjoint worker-owned sub-states:
    pub shell: crate::shell::ShellState,
    pub fleet_ui: crate::views::fleet::FleetState,
    pub detail: crate::views::detail::DetailState,
    pub terminal: crate::views::terminal::TerminalState,
    pub network: crate::views::network::NetworkState,
}

impl AppState {
    #[allow(clippy::default_constructed_unit_structs)]
    pub fn new(api_base_url: String, token: Option<String>, dark: bool, headless: bool) -> Self {
        let vault_dir = bldesk_core::storage::default_config_dir();
        let vault = VaultStore::new(vault_dir.clone(), Box::new(UnavailableKeyring));
        let profiles = vault.list_profiles();
        let history = HistoryStore::with_data_dir(vault_dir);
        Self {
            api_base_url,
            active_profile: None,
            active_token: token,
            profiles,
            fleet: FleetData::default(),
            nav: NavState {
                active_help_slug: "getting-started".to_owned(),
                ..NavState::default()
            },
            confirm: None,
            history,
            failures: FailureStore::new(),
            tags: TagMap::new(),
            tag_colors: TagColorMap::new(),
            tray_settings: TraySettings::default(),
            vault,
            zoom: ZOOM_DEFAULT,
            dark,
            active_actions: Vec::new(),
            interaction_prompt: None,
            template_jobs: Vec::new(),
            toast: None,
            close_to_tray: false,
            headless,
            shell: crate::shell::ShellState::default(),
            fleet_ui: crate::views::fleet::FleetState::default(),
            detail: crate::views::detail::DetailState::default(),
            terminal: crate::views::terminal::TerminalState::default(),
            network: crate::views::network::NetworkState::default(),
        }
    }

    pub fn active_profile_id(&self) -> String {
        self.active_profile
            .as_ref()
            .map(|p| p.id.clone())
            .unwrap_or_else(|| "default".to_owned())
    }

    /// Loads the deterministic offline demo fixture for headless scenes/tests.
    pub fn load_demo_fixture(&mut self) {
        self.fleet = FleetData::demo_fixture();
        self.nav.selected_server_id = self.fleet.servers.first().map(|s| s.id);
    }
}
