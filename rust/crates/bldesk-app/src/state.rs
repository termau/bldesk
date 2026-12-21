//! Central `AppState`, shared `FleetData`, `AppIntent`, and `PendingMutation` contracts.
//!
//! Disjoint UI workers own their own sub-states and sub-messages inside their own modules:
//! - `@app-shell`:   `src/shell.rs`, `src/main.rs`, `src/views/{auth,history,settings,palette,help}.rs`
//! - `@app-fleet`:   `src/views/fleet.rs` (`FleetState` / `FleetMsg`)
//! - `@app-detail`:  `src/views/detail.rs` (`DetailState` / `DetailMsg`) + `src/views/terminal.rs` (`TerminalState` / `TerminalMsg`)
//! - `@app-network`: `src/views/network.rs` (`NetworkState` / `NetworkMsg`)

use std::collections::BTreeMap;

use bldesk_core::ZOOM_DEFAULT;
use bldesk_core::api::schema::{
    Account, Action, AvailableAdvancedServerFeatures, Backup, Balance, CreateLoadBalancerRequest,
    CreateServerRequest, CreateVpcRequest, DataUsage, DiagnosticAction, Domain, DomainRecord,
    DomainRecordRequest, DomainRequest, ForwardingRulesRequest, FwRule, FwRuleRequest, Image,
    Invoice, Kernel, LicensedSoftware, LoadBalancer, LoadBalancerAvailabilityOption,
    PatchVpcRequest, Region, SampleSet, Server, Size, SshKey, SshKeyRequest, SubmittableActionBody,
    TakeBackupParams, ThresholdAlert, UpdateDomainRecordRequest, UpdateLoadBalancerRequest,
    UpdateSshKeyRequest, UpdateVpcRequest, UploadImageRequest, Vpc, VpcMember,
};
use bldesk_core::confirm::{ChangeId, ConfirmRequest, HistoryStore};
use bldesk_core::failures::{FailureStore, TraySettings};
use bldesk_core::storage::{ProfileSummary, UnavailableKeyring, VaultStore};
use bldesk_core::tags::{TagColorMap, TagMap};
use bldesk_core::templates::ServerTemplate;
use bldesk_core::templates::jobs::TemplateJob;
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
                {"slug":"syd","name":"Sydney","available":true,"sizes":["std-1vcpu","std-2vcpu","std-4vcpu"],"features":[],"name_servers":["ns1.example.test","ns2.example.test"]},
                {"slug":"mel","name":"Melbourne","available":true,"sizes":["std-1vcpu","std-2vcpu","std-4vcpu"],"features":[],"name_servers":["ns1.example.test","ns2.example.test"]},
                {"slug":"bne","name":"Brisbane","available":true,"sizes":["std-1vcpu","std-2vcpu"],"features":[],"name_servers":["ns1.example.test","ns2.example.test"]}
            ]"#,
        )
        .expect("demo_fixture regions JSON must match OpenAPI schema");

        let sizes: Vec<Size> = serde_json::from_str(
            r#"[
                {"slug":"std-1vcpu","available":true,"regions":["syd","mel","bne"],"vcpus":1,"vcpu_units":"vCPU","memory":1024,"disk":25,"transfer":1.0,"price_monthly":10.0,"price_hourly":0.015,"options":{"daily_backups":2,"weekly_backups":1,"monthly_backups":1,"disk_min":25,"disk_max":500,"disk_cost_per_additional_gigabyte":0.1,"memory_max":8192,"memory_cost_per_additional_megabyte":0.005,"transfer_max":10.0,"transfer_cost_per_additional_gigabyte":0.05,"ipv4_addresses_max":4,"ipv4_addresses_cost_per_address":2.0,"discount_for_no_public_ipv4":1.0,"backups_cost_per_backup_per_gigabyte":0.02,"offsite_backups_cost_per_gigabyte":0.02,"offsite_backup_frequency_cost":{"daily_per_gigabyte":0.01,"weekly_per_gigabyte":0.01,"monthly_per_gigabyte":0.01}},"excess_transfer_cost_per_gigabyte":0.05,"cpu_description":"Synthetic 1 vCPU","storage_description":"NVMe","size_type":{"slug":"standard","name":"Standard"}},
                {"slug":"std-2vcpu","available":true,"regions":["syd","mel","bne"],"vcpus":2,"vcpu_units":"vCPU","memory":4096,"disk":60,"transfer":2.0,"price_monthly":20.0,"price_hourly":0.030,"options":{"daily_backups":2,"weekly_backups":1,"monthly_backups":1,"disk_min":60,"disk_max":500,"disk_cost_per_additional_gigabyte":0.1,"memory_max":16384,"memory_cost_per_additional_megabyte":0.005,"transfer_max":10.0,"transfer_cost_per_additional_gigabyte":0.05,"ipv4_addresses_max":4,"ipv4_addresses_cost_per_address":2.0,"discount_for_no_public_ipv4":1.0,"backups_cost_per_backup_per_gigabyte":0.02,"offsite_backups_cost_per_gigabyte":0.02,"offsite_backup_frequency_cost":{"daily_per_gigabyte":0.01,"weekly_per_gigabyte":0.01,"monthly_per_gigabyte":0.01}},"excess_transfer_cost_per_gigabyte":0.05,"cpu_description":"Synthetic 2 vCPU","storage_description":"NVMe","size_type":{"slug":"standard","name":"Standard"}},
                {"slug":"std-4vcpu","available":true,"regions":["syd","mel"],"vcpus":4,"vcpu_units":"vCPU","memory":8192,"disk":120,"transfer":4.0,"price_monthly":40.0,"price_hourly":0.060,"options":{"daily_backups":2,"weekly_backups":1,"monthly_backups":1,"disk_min":120,"disk_max":1000,"disk_cost_per_additional_gigabyte":0.1,"memory_max":32768,"memory_cost_per_additional_megabyte":0.005,"transfer_max":20.0,"transfer_cost_per_additional_gigabyte":0.05,"ipv4_addresses_max":8,"ipv4_addresses_cost_per_address":2.0,"discount_for_no_public_ipv4":1.0,"backups_cost_per_backup_per_gigabyte":0.02,"offsite_backups_cost_per_gigabyte":0.02,"offsite_backup_frequency_cost":{"daily_per_gigabyte":0.01,"weekly_per_gigabyte":0.01,"monthly_per_gigabyte":0.01}},"excess_transfer_cost_per_gigabyte":0.05,"cpu_description":"Synthetic 4 vCPU","storage_description":"NVMe","size_type":{"slug":"standard","name":"Standard"}}
            ]"#,
        )
        .expect("demo_fixture sizes JSON must match OpenAPI schema");

        let images: Vec<Image> = serde_json::from_str(
            r#"[
                {"id":101,"name":"Ubuntu 24.04 LTS","slug":"ubuntu-24-04","distribution":"Ubuntu","type":"distribution","public":true,"status":"available","regions":["syd","mel","bne"],"min_disk_size":20,"size_gigabytes":2.0,"created_at":"2026-01-01T00:00:00Z","description":"Demo Linux image","distribution_info":{"features":[],"image_id":101,"password_recovery":"manual","remote_access_user":"root"}},
                {"id":102,"name":"Debian 12","slug":"debian-12","distribution":"Debian","type":"distribution","public":true,"status":"available","regions":["syd","mel","bne"],"min_disk_size":20,"size_gigabytes":1.5,"created_at":"2026-01-01T00:00:00Z","description":"Demo Debian image","distribution_info":{"features":[],"image_id":102,"password_recovery":"manual","remote_access_user":"root"}}
            ]"#,
        )
        .expect("demo_fixture images JSON must match OpenAPI schema");

        let size_1_json = serde_json::to_string(&sizes[0]).expect("serialize size[0]");
        let size_2_json = serde_json::to_string(&sizes[1]).expect("serialize size[1]");
        let size_4_json = serde_json::to_string(&sizes[2]).expect("serialize size[2]");
        let img_ubuntu_json = serde_json::to_string(&images[0]).expect("serialize image[0]");
        let img_debian_json = serde_json::to_string(&images[1]).expect("serialize image[1]");
        let reg_syd_json = serde_json::to_string(&regions[0]).expect("serialize region[0]");
        let reg_mel_json = serde_json::to_string(&regions[1]).expect("serialize region[1]");
        let reg_bne_json = serde_json::to_string(&regions[2]).expect("serialize region[2]");

        let servers_json = format!(
            r#"[
                {{"id":1001,"name":"web-syd-01","status":"active","vcpus":2,"memory":4096,"disk":60,"disks":[],"created_at":"2026-03-01T01:00:00Z","region":{reg_syd_json},"size":{size_2_json},"size_slug":"std-2vcpu","image":{img_ubuntu_json},"host":{{"display_name":"demo-hv-syd-1"}},"advanced_features":{{"enabled_advanced_features":[],"video_device":"virtio"}},"backup_settings":{{"backup_day_of_week":0,"backup_day_of_month":1,"backup_hour_of_day":2}},"password_change_supported":true,"networks":{{"v4":[{{"ip_address":"203.0.113.10","netmask":"255.255.255.0","gateway":"203.0.113.1","type":"public","reverse_name":"web-syd-01.example.test"}},{{"ip_address":"10.240.0.10","netmask":"255.255.255.0","gateway":"10.240.0.1","type":"private"}}],"v6":[{{"ip_address":"2001:db8::10","netmask":64,"gateway":"2001:db8::1","type":"public"}}],"separate_private_network_interface":true}},"backup_ids":[5001],"features":[],"vpc_id":200,"selected_size_options":{{"disk":60,"memory":4096,"ipv4_addresses":1,"transfer":2.0,"daily_backups":1,"weekly_backups":0,"monthly_backups":0,"offsite_backups":false}},"failover_ips":[]}},
                {{"id":1002,"name":"db-syd-01","status":"active","vcpus":4,"memory":8192,"disk":120,"disks":[],"created_at":"2026-03-05T02:00:00Z","region":{reg_syd_json},"size":{size_4_json},"size_slug":"std-4vcpu","image":{img_debian_json},"host":{{"display_name":"demo-hv-syd-2"}},"advanced_features":{{"enabled_advanced_features":[],"video_device":"virtio"}},"backup_settings":{{"backup_day_of_week":0,"backup_day_of_month":1,"backup_hour_of_day":3}},"password_change_supported":true,"networks":{{"v4":[{{"ip_address":"203.0.113.11","netmask":"255.255.255.0","gateway":"203.0.113.1","type":"public"}},{{"ip_address":"10.240.0.11","netmask":"255.255.255.0","gateway":"10.240.0.1","type":"private"}}],"v6":[],"separate_private_network_interface":true}},"backup_ids":[5002],"features":[],"vpc_id":200,"selected_size_options":{{"disk":120,"memory":8192,"ipv4_addresses":1,"transfer":4.0,"daily_backups":1,"weekly_backups":0,"monthly_backups":0,"offsite_backups":false}},"failover_ips":[]}},
                {{"id":1003,"name":"api-mel-01","status":"active","vcpus":2,"memory":4096,"disk":60,"disks":[],"created_at":"2026-04-10T03:00:00Z","region":{reg_mel_json},"size":{size_2_json},"size_slug":"std-2vcpu","image":{img_ubuntu_json},"host":{{"display_name":"demo-hv-mel-1"}},"advanced_features":{{"enabled_advanced_features":[],"video_device":"virtio"}},"backup_settings":{{"backup_day_of_week":0,"backup_day_of_month":1,"backup_hour_of_day":4}},"password_change_supported":true,"networks":{{"v4":[{{"ip_address":"198.51.100.20","netmask":"255.255.255.0","gateway":"198.51.100.1","type":"public"}}],"v6":[]}},"backup_ids":[],"features":[],"selected_size_options":{{"disk":60,"memory":4096,"ipv4_addresses":1,"transfer":2.0,"daily_backups":0,"weekly_backups":0,"monthly_backups":0,"offsite_backups":false}},"failover_ips":[]}},
                {{"id":1004,"name":"worker-bne-01","status":"off","vcpus":1,"memory":1024,"disk":25,"disks":[],"created_at":"2026-05-01T04:00:00Z","region":{reg_bne_json},"size":{size_1_json},"size_slug":"std-1vcpu","image":{img_ubuntu_json},"host":{{"display_name":"demo-hv-bne-1"}},"advanced_features":{{"enabled_advanced_features":[],"video_device":"virtio"}},"backup_settings":{{"backup_day_of_week":0,"backup_day_of_month":1,"backup_hour_of_day":5}},"password_change_supported":true,"networks":{{"v4":[{{"ip_address":"192.0.2.30","netmask":"255.255.255.0","gateway":"192.0.2.1","type":"public"}}],"v6":[]}},"backup_ids":[],"features":[],"selected_size_options":{{"disk":25,"memory":1024,"ipv4_addresses":1,"transfer":1.0,"daily_backups":0,"weekly_backups":0,"monthly_backups":0,"offsite_backups":false}},"failover_ips":[]}}
            ]"#
        );
        let servers: Vec<Server> = serde_json::from_str(&servers_json)
            .expect("demo_fixture servers JSON must match OpenAPI schema");

        let vpcs: Vec<Vpc> = serde_json::from_str(
            r#"[
                {"id":200,"name":"prod-syd-vpc","route_entries":[],"ip_range":"10.240.0.0/24"}
            ]"#,
        )
        .expect("demo_fixture vpcs JSON must match OpenAPI schema");

        let mut vpc_members = BTreeMap::new();
        let members: Vec<VpcMember> = serde_json::from_str(
            r#"[
                {"resource_type":"server","resource_id":1001,"name":"web-syd-01"},
                {"resource_type":"server","resource_id":1002,"name":"db-syd-01"}
            ]"#,
        )
        .expect("demo_fixture vpc_members JSON must match OpenAPI schema");
        vpc_members.insert(200, members);

        let lb_json = format!(
            r#"[
                {{"id":300,"name":"edge-lb-syd","ip":"203.0.113.50","status":"active","created_at":"2026-03-02T00:00:00Z","forwarding_rules":[{{"entry_protocol":"https"}}],"health_check":{{"protocol":"http","path":"/health"}},"server_ids":[1001],"region":{reg_syd_json}}}
            ]"#
        );
        let load_balancers: Vec<LoadBalancer> = serde_json::from_str(&lb_json)
            .expect("demo_fixture load_balancers JSON must match OpenAPI schema");

        let domains: Vec<Domain> = serde_json::from_str(
            r#"[
                {"id":400,"name":"example.test","ttl":3600,"current_nameservers":["ns1.example.test","ns2.example.test"],"zone_file":"$ORIGIN example.test.\n@ 3600 IN A 203.0.113.50\n"}
            ]"#,
        )
        .expect("demo_fixture domains JSON must match OpenAPI schema");

        let mut domain_records = BTreeMap::new();
        let recs: Vec<DomainRecord> = serde_json::from_str(
            r#"[
                {"id":1,"type":"A","name":"@","data":"203.0.113.50","ttl":3600},
                {"id":2,"type":"A","name":"web-syd-01","data":"203.0.113.10","ttl":3600},
                {"id":3,"type":"TXT","name":"@","data":"v=spf1 -all","ttl":3600}
            ]"#,
        )
        .expect("demo_fixture domain_records JSON must match OpenAPI schema");
        domain_records.insert("example.test".to_owned(), recs);

        let ssh_keys: Vec<SshKey> = serde_json::from_str(
            r#"[
                {"id":1,"name":"demo-workstation","fingerprint":"SHA256:DEMO000000000000000000000000000000000000001","public_key":"ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIDEMOKEYPLACEHOLDER00000000000000000000000 demo@example.test","default":true}
            ]"#,
        )
        .expect("demo_fixture ssh_keys JSON must match OpenAPI schema");

        let account: Account = serde_json::from_str(
            r#"{"email":"demo@example.test","email_verified":true,"status":"active","additional_ipv4_limit":10,"configured_payment_methods":[],"tax_code":{"type":"none","name":"DEMO-NO-TAX"},"two_factor_authentication_enabled":true}"#,
        )
        .expect("demo_fixture account JSON must match OpenAPI schema");

        let balance: Balance = serde_json::from_str(
            r#"{"available_credit":0.0,"charges":[],"generated_at":"2026-12-21T00:00:00Z","unbilled_total":0.0}"#,
        )
        .expect("demo_fixture balance JSON must match OpenAPI schema");

        let mut server_firewalls = BTreeMap::new();
        let web_rules: Vec<FwRule> = serde_json::from_str(
            r#"[
                {"action":"accept","protocol":"tcp","destination_ports":["443"],"source_addresses":["0.0.0.0/0"],"destination_addresses":["0.0.0.0/0"],"description":"HTTPS"},
                {"action":"accept","protocol":"tcp","destination_ports":["22"],"source_addresses":["203.0.113.0/24"],"destination_addresses":["0.0.0.0/0"],"description":"Admin SSH"},
                {"action":"drop","protocol":"all","source_addresses":["0.0.0.0/0"],"destination_addresses":["0.0.0.0/0"],"description":"Default drop"}
            ]"#,
        )
        .expect("demo_fixture web firewall JSON must match OpenAPI schema");
        server_firewalls.insert(1001, web_rules);

        let db_rules: Vec<FwRule> = serde_json::from_str(
            r#"[
                {"action":"accept","protocol":"tcp","destination_ports":["5432"],"source_addresses":["10.240.0.0/24"],"destination_addresses":["0.0.0.0/0"],"description":"VPC Postgres"},
                {"action":"drop","protocol":"all","source_addresses":["0.0.0.0/0"],"destination_addresses":["0.0.0.0/0"],"description":"Default drop"}
            ]"#,
        )
        .expect("demo_fixture db firewall JSON must match OpenAPI schema");
        server_firewalls.insert(1002, db_rules);

        let mut server_user_data = BTreeMap::new();
        server_user_data.insert(
            1001,
            "#cloud-config\npackage_update: true\npackages:\n  - nginx\n".to_owned(),
        );

        // Fresh 5-minute sample windows anchored to current UTC time so `infer_from_sample`
        // treats active demo servers (1001, 1002, 1003) as Running rather than Stopped.
        let now_secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let iso_at = |offset_secs: i64| -> String {
            let secs = (now_secs + offset_secs).max(0);
            let days = secs.div_euclid(86_400);
            let sod = secs.rem_euclid(86_400);
            let hh = sod / 3600;
            let mm = (sod % 3600) / 60;
            let ss = sod % 60;
            // Howard Hinnant civil_from_days
            let z = days + 719_468;
            let era = z.div_euclid(146_097);
            let doe = z - era * 146_097;
            let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
            let y = yoe + era * 400;
            let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
            let mp = (5 * doy + 2) / 153;
            let d = doy - (153 * mp + 2) / 5 + 1;
            let m = if mp < 10 { mp + 3 } else { mp - 9 };
            let year = y + if m <= 2 { 1 } else { 0 };
            format!("{year:04}-{m:02}-{d:02}T{hh:02}:{mm:02}:{ss:02}Z")
        };

        let end_now = iso_at(-60);
        let start_now = iso_at(-360);

        let mut latest_sample_sets = BTreeMap::new();
        let ss1: SampleSet = serde_json::from_str(&format!(
            r#"{{"server_id":1001,"maximum_memory_megabytes":4096.0,"maximum_storage_gigabytes":60.0,"period":{{"start":"{start_now}","end":"{end_now}","data_interval":"five-minute"}},"average":{{"cpu_usage_detailed":[21.0,21.0],"cpu_usage_percent":21.0,"memory_usage_bytes":2202009600.0,"network_incoming_kbps":120.0,"network_outgoing_kbps":480.0,"storage_read_kbps":200.0,"storage_write_kbps":100.0,"storage_usage_megabytes":18841.6,"storage_read_requests_per_second":12.0,"storage_write_requests_per_second":8.0}}}}"#
        ))
        .expect("demo_fixture ss1 JSON must match OpenAPI schema");
        latest_sample_sets.insert(1001, ss1);

        let ss2: SampleSet = serde_json::from_str(&format!(
            r#"{{"server_id":1002,"maximum_memory_megabytes":8192.0,"maximum_storage_gigabytes":120.0,"period":{{"start":"{start_now}","end":"{end_now}","data_interval":"five-minute"}},"average":{{"cpu_usage_detailed":[46.0,47.0,45.0,47.0],"cpu_usage_percent":46.25,"memory_usage_bytes":6871947673.6,"network_incoming_kbps":500.0,"network_outgoing_kbps":310.0,"storage_read_kbps":1024.0,"storage_write_kbps":512.0,"storage_usage_megabytes":86220.8,"storage_read_requests_per_second":90.0,"storage_write_requests_per_second":45.0}}}}"#
        ))
        .expect("demo_fixture ss2 JSON must match OpenAPI schema");
        latest_sample_sets.insert(1002, ss2);

        let ss3: SampleSet = serde_json::from_str(&format!(
            r#"{{"server_id":1003,"maximum_memory_megabytes":4096.0,"maximum_storage_gigabytes":60.0,"period":{{"start":"{start_now}","end":"{end_now}","data_interval":"five-minute"}},"average":{{"cpu_usage_detailed":[14.0,18.0],"cpu_usage_percent":16.0,"memory_usage_bytes":1610612736.0,"network_incoming_kbps":95.0,"network_outgoing_kbps":210.0,"storage_read_kbps":140.0,"storage_write_kbps":80.0,"storage_usage_megabytes":14336.0,"storage_read_requests_per_second":18.0,"storage_write_requests_per_second":9.0}}}}"#
        ))
        .expect("demo_fixture ss3 JSON must match OpenAPI schema");
        latest_sample_sets.insert(1003, ss3);

        // Multi-point time series for 1001 so Usage charts draw curves instead of a single dot.
        let mut sample_sets = BTreeMap::new();
        let cpu_curve = [
            14.0, 18.5, 22.0, 29.5, 34.0, 27.5, 23.0, 31.0, 38.5, 26.0, 22.5, 21.0,
        ];
        let mem_mb_curve = [
            1820.0, 1890.0, 1950.0, 2040.0, 2120.0, 2080.0, 2010.0, 2150.0, 2280.0, 2180.0, 2110.0,
            2100.0,
        ];
        let net_in_curve = [
            80.0, 110.0, 145.0, 210.0, 260.0, 190.0, 150.0, 230.0, 310.0, 180.0, 140.0, 120.0,
        ];
        let net_out_curve = [
            240.0, 310.0, 390.0, 520.0, 610.0, 480.0, 410.0, 560.0, 700.0, 510.0, 460.0, 480.0,
        ];
        let mut series_1001 = Vec::with_capacity(cpu_curve.len());
        for i in 0..cpu_curve.len() {
            let steps_ago = (cpu_curve.len() - 1 - i) as i64;
            let end_s = iso_at(-60 - steps_ago * 300);
            let start_s = iso_at(-360 - steps_ago * 300);
            let c = cpu_curve[i];
            let mem_bytes = mem_mb_curve[i] * 1_048_576.0;
            let n_in = net_in_curve[i];
            let n_out = net_out_curve[i];
            let r_kbps = 120.0 + (i as f64) * 18.0;
            let w_kbps = 60.0 + ((i % 4) as f64) * 22.0;
            let r_iops = 8.0 + (i as f64) * 1.5;
            let w_iops = 5.0 + ((i % 3) as f64) * 2.0;
            let pt: SampleSet = serde_json::from_str(&format!(
                r#"{{"server_id":1001,"maximum_memory_megabytes":4096.0,"maximum_storage_gigabytes":60.0,"period":{{"start":"{start_s}","end":"{end_s}","data_interval":"five-minute"}},"average":{{"cpu_usage_detailed":[{c},{c}],"cpu_usage_percent":{c},"memory_usage_bytes":{mem_bytes},"network_incoming_kbps":{n_in},"network_outgoing_kbps":{n_out},"storage_read_kbps":{r_kbps},"storage_write_kbps":{w_kbps},"storage_usage_megabytes":18841.6,"storage_read_requests_per_second":{r_iops},"storage_write_requests_per_second":{w_iops}}}}}"#
            ))
            .expect("demo_fixture series_1001 JSON must match OpenAPI schema");
            series_1001.push(pt);
        }
        sample_sets.insert(1001, series_1001);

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
            account: Some(account),
            balance: Some(balance),
            server_firewalls,
            server_user_data,
            sample_sets,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn demo_fixture_populates_all_collections() {
        let data = FleetData::demo_fixture();
        assert_eq!(data.servers.len(), 4);
        assert_eq!(data.sizes.len(), 3);
        assert_eq!(data.regions.len(), 3);
        assert_eq!(data.images.len(), 2);
        assert_eq!(data.vpcs.len(), 1);
        assert_eq!(data.vpc_members.get(&200).map(Vec::len), Some(2));
        assert_eq!(data.load_balancers.len(), 1);
        assert_eq!(data.domains.len(), 1);
        assert_eq!(
            data.domain_records.get("example.test").map(Vec::len),
            Some(3)
        );
        assert_eq!(data.ssh_keys.len(), 1);
        assert!(data.account.is_some());
        assert!(data.balance.is_some());
        assert_eq!(data.server_firewalls.len(), 2);
        assert_eq!(data.latest_sample_sets.len(), 3);
        assert_eq!(data.sample_sets.get(&1001).map(Vec::len), Some(12));
        assert_eq!(data.sizes[1].transfer, 2.0);
        assert_eq!(
            data.servers[0]
                .selected_size_options
                .as_ref()
                .map(|o| o.transfer),
            Some(2.0)
        );
        // Active demo sample timestamps must be fresh (not stale/Off).
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        for id in [1001, 1002, 1003] {
            let end = data
                .latest_sample_sets
                .get(&id)
                .map(|s| s.period.end.as_str());
            assert_eq!(
                bldesk_core::fleet::power_state::infer_from_sample(end, now_ms),
                bldesk_core::fleet::power_state::PowerState::On,
                "server {id} demo sample should be fresh"
            );
        }
        assert_eq!(data.threshold_alert_server_ids, vec![1002]);
    }
}
