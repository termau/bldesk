//! Built-in starter server templates (matching BLDesk's `starterTemplates.ts`).
//! Every starter ends its external firewall rule list with an explicit drop-all
//! because BinaryLane's firewall is first-match with no implicit deny.

use super::{
    ServerTemplate, ServerTemplateSpec, TEMPLATE_KIND, TemplateFirewallRule, TemplateSizeOptions,
    TemplateVariable,
};

/// Read-only starter template bundled with the app.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StarterTemplate {
    pub slug: &'static str,
    pub template: ServerTemplate,
}

const ANY: &str = "0.0.0.0/0";
const CREATED_AT: &str = "2026-09-03T00:00:00.000Z";

fn fw_rule(
    action: &str,
    protocol: &str,
    ports: Option<&[&str]>,
    description: &str,
    sources: &[&str],
) -> TemplateFirewallRule {
    TemplateFirewallRule {
        action: action.to_owned(),
        protocol: protocol.to_owned(),
        destination_ports: ports.map(|list| list.iter().map(|s| (*s).to_owned()).collect()),
        source_addresses: sources.iter().map(|s| (*s).to_owned()).collect(),
        destination_addresses: vec![ANY.to_owned()],
        description: Some(description.to_owned()),
    }
}

fn ssh_from_admin() -> TemplateFirewallRule {
    fw_rule(
        "accept",
        "tcp",
        Some(&["{{ssh_port}}"]),
        "SSH from admin networks",
        &["{{admin_cidr}}"],
    )
}

fn ping_rule() -> TemplateFirewallRule {
    fw_rule("accept", "icmp", None, "ICMP", &[ANY])
}

fn drop_all() -> TemplateFirewallRule {
    fw_rule(
        "drop",
        "all",
        None,
        "Drop everything else (first-match, no implicit deny)",
        &[ANY],
    )
}

fn tz_var() -> TemplateVariable {
    TemplateVariable {
        name: "timezone".into(),
        label: Some("Timezone".into()),
        description: None,
        default: Some("Australia/Brisbane".into()),
        secret: false,
        required: true,
    }
}

fn admin_vars() -> Vec<TemplateVariable> {
    vec![
        TemplateVariable {
            name: "admin_cidr".into(),
            label: Some("Admin network".into()),
            description: Some("CIDR allowed to reach SSH (or 0.0.0.0/0 for anywhere).".into()),
            default: Some(ANY.into()),
            secret: false,
            required: true,
        },
        TemplateVariable {
            name: "ssh_port".into(),
            label: Some("SSH port".into()),
            description: None,
            default: Some("22".into()),
            secret: false,
            required: true,
        },
        tz_var(),
    ]
}

fn opts(
    ipv4: u32,
    daily: u32,
    weekly: u32,
    monthly: u32,
    offsite: bool,
    memory: Option<u64>,
) -> TemplateSizeOptions {
    TemplateSizeOptions {
        memory,
        disk: None,
        ipv4_addresses: Some(ipv4),
        daily_backups: Some(daily),
        weekly_backups: Some(weekly),
        monthly_backups: Some(monthly),
        offsite_backups: Some(offsite),
    }
}

/// Returns all 8 built-in starter templates.
pub fn starter_templates() -> Vec<StarterTemplate> {
    vec![
        StarterTemplate {
            slug: "starter-ubuntu-baseline",
            template: ServerTemplate {
                kind: TEMPLATE_KIND.into(),
                name: "Ubuntu baseline".into(),
                description: Some("Patched Ubuntu 24.04 with unattended security updates, fail2ban, ufw and chrony.".into()),
                labels: Some(vec!["starter".into(), "baseline".into()]),
                created_at: CREATED_AT.into(),
                updated_at: None,
                source: None,
                variables: Some(admin_vars()),
                spec: ServerTemplateSpec {
                    region: Some("syd".into()),
                    size: Some("std-1vcpu".into()),
                    image: Some("ubuntu-24.04".into()),
                    options: Some(opts(1, 0, 0, 0, false, None)),
                    firewall_rules: Some(vec![ssh_from_admin(), ping_rule(), drop_all()]),
                    tags: Some(vec!["baseline".into()]),
                    cloud_init: Some("#cloud-config\nhostname: {{hostname}}\ntimezone: {{timezone}}\npackage_update: true\npackages: [unattended-upgrades, fail2ban, ufw, chrony]\n".into()),
                    ..Default::default()
                },
            },
        },
        StarterTemplate {
            slug: "starter-cis-hardened-ubuntu",
            template: ServerTemplate {
                kind: TEMPLATE_KIND.into(),
                name: "CIS-hardened Ubuntu 24.04".into(),
                description: Some("CIS Benchmark Level 1 controls: sudo admin user, root SSH disabled, auditd, AIDE, ufw.".into()),
                labels: Some(vec!["starter".into(), "hardened".into(), "cis".into()]),
                created_at: CREATED_AT.into(),
                updated_at: None,
                source: None,
                variables: Some({
                    let mut v = vec![TemplateVariable {
                        name: "admin_user".into(),
                        label: Some("Admin user".into()),
                        description: Some("Sudo user created from root SSH key.".into()),
                        default: Some("admin".into()),
                        secret: false,
                        required: true,
                    }];
                    v.extend(admin_vars());
                    v
                }),
                spec: ServerTemplateSpec {
                    region: Some("syd".into()),
                    size: Some("std-1vcpu".into()),
                    image: Some("ubuntu-24.04".into()),
                    options: Some(opts(1, 2, 0, 0, false, None)),
                    firewall_rules: Some(vec![ssh_from_admin(), ping_rule(), drop_all()]),
                    tags: Some(vec!["hardened".into()]),
                    cloud_init: Some("#cloud-config\nhostname: {{hostname}}\ntimezone: {{timezone}}\nusers:\n  - name: {{admin_user}}\n    groups: [sudo, adm]\n".into()),
                    ..Default::default()
                },
            },
        },
        StarterTemplate {
            slug: "starter-nixos-hardened",
            template: ServerTemplate {
                kind: TEMPLATE_KIND.into(),
                name: "NixOS 26.05 hardened".into(),
                description: Some("Declarative NixOS 26.05 bootstrapped from Debian 12 with TCP BBR and sysctl hardening.".into()),
                labels: Some(vec!["starter".into(), "hardened".into(), "nixos".into()]),
                created_at: CREATED_AT.into(),
                updated_at: None,
                source: None,
                variables: Some(admin_vars()),
                spec: ServerTemplateSpec {
                    region: Some("syd".into()),
                    size: Some("std-min".into()),
                    image: Some("debian-12".into()),
                    options: Some(opts(1, 0, 0, 0, false, None)),
                    firewall_rules: Some(vec![ssh_from_admin(), ping_rule(), drop_all()]),
                    tags: Some(vec!["nixos".into(), "hardened".into()]),
                    cloud_init: Some("#cloud-config\nhostname: {{hostname}}\ntimezone: {{timezone}}\n".into()),
                    ..Default::default()
                },
            },
        },
        StarterTemplate {
            slug: "starter-docker-host",
            template: ServerTemplate {
                kind: TEMPLATE_KIND.into(),
                name: "Docker host".into(),
                description: Some("Docker Engine and Compose with log rotation, live-restore, and /opt/compose.".into()),
                labels: Some(vec!["starter".into(), "containers".into()]),
                created_at: CREATED_AT.into(),
                updated_at: None,
                source: None,
                variables: Some(vec![
                    TemplateVariable {
                        name: "deploy_user".into(),
                        label: Some("Deploy user".into()),
                        description: None,
                        default: Some("deploy".into()),
                        secret: false,
                        required: true,
                    },
                    tz_var(),
                ]),
                spec: ServerTemplateSpec {
                    region: Some("syd".into()),
                    size: Some("std-2vcpu".into()),
                    image: Some("ubuntu-24.04".into()),
                    options: Some(opts(1, 2, 0, 0, false, None)),
                    firewall_rules: Some(vec![
                        fw_rule("accept", "tcp", Some(&["22"]), "SSH", &[ANY]),
                        fw_rule("accept", "tcp", Some(&["80", "443"]), "Web", &[ANY]),
                        ping_rule(),
                        drop_all(),
                    ]),
                    tags: Some(vec!["docker".into()]),
                    cloud_init: Some("#cloud-config\nhostname: {{hostname}}\ntimezone: {{timezone}}\nusers:\n  - name: {{deploy_user}}\n    groups: [sudo, docker]\n".into()),
                    ..Default::default()
                },
            },
        },
        StarterTemplate {
            slug: "starter-wordpress",
            template: ServerTemplate {
                kind: TEMPLATE_KIND.into(),
                name: "WordPress (nginx + PHP-FPM + MariaDB)".into(),
                description: Some("WordPress with WP-CLI and Let's Encrypt requested at first boot.".into()),
                labels: Some(vec!["starter".into(), "web".into()]),
                created_at: CREATED_AT.into(),
                updated_at: None,
                source: None,
                variables: Some(vec![
                    TemplateVariable { name: "site_domain".into(), label: Some("Site domain".into()), description: None, default: None, secret: false, required: true },
                    TemplateVariable { name: "site_title".into(), label: Some("Site title".into()), description: None, default: Some("My site".into()), secret: false, required: true },
                    TemplateVariable { name: "admin_email".into(), label: Some("Admin email".into()), description: None, default: None, secret: false, required: true },
                    TemplateVariable { name: "db_password".into(), label: Some("Database password".into()), description: None, default: None, secret: true, required: true },
                    tz_var(),
                ]),
                spec: ServerTemplateSpec {
                    region: Some("syd".into()),
                    size: Some("std-2vcpu".into()),
                    image: Some("ubuntu-24.04".into()),
                    options: Some(opts(1, 2, 1, 0, true, None)),
                    firewall_rules: Some(vec![
                        fw_rule("accept", "tcp", Some(&["22"]), "SSH", &[ANY]),
                        fw_rule("accept", "tcp", Some(&["80", "443"]), "Web", &[ANY]),
                        ping_rule(),
                        drop_all(),
                    ]),
                    tags: Some(vec!["web".into(), "wordpress".into()]),
                    cloud_init: Some("#cloud-config\nhostname: {{hostname}}\ntimezone: {{timezone}}\n".into()),
                    ..Default::default()
                },
            },
        },
        StarterTemplate {
            slug: "starter-wireguard-bastion",
            template: ServerTemplate {
                kind: TEMPLATE_KIND.into(),
                name: "WireGuard bastion".into(),
                description: Some("VPN jump host with server key generation and wg-add-client helper.".into()),
                labels: Some(vec!["starter".into(), "network".into(), "hardened".into()]),
                created_at: CREATED_AT.into(),
                updated_at: None,
                source: None,
                variables: Some(vec![
                    TemplateVariable { name: "wg_port".into(), label: Some("WireGuard port".into()), description: None, default: Some("51820".into()), secret: false, required: true },
                    TemplateVariable { name: "wg_subnet".into(), label: Some("VPN subnet".into()), description: None, default: Some("10.8.0.0/24".into()), secret: false, required: true },
                    TemplateVariable { name: "first_client".into(), label: Some("First client name".into()), description: None, default: Some("laptop".into()), secret: false, required: true },
                    tz_var(),
                ]),
                spec: ServerTemplateSpec {
                    region: Some("syd".into()),
                    size: Some("std-min".into()),
                    image: Some("ubuntu-24.04".into()),
                    options: Some(opts(1, 0, 0, 0, false, None)),
                    firewall_rules: Some(vec![
                        fw_rule("accept", "udp", Some(&["{{wg_port}}"]), "WireGuard", &[ANY]),
                        fw_rule("accept", "tcp", Some(&["22"]), "SSH (remove once on the VPN)", &[ANY]),
                        ping_rule(),
                        drop_all(),
                    ]),
                    tags: Some(vec!["bastion".into(), "vpn".into()]),
                    cloud_init: Some("#cloud-config\nhostname: {{hostname}}\ntimezone: {{timezone}}\n".into()),
                    ..Default::default()
                },
            },
        },
        StarterTemplate {
            slug: "starter-k3s-node",
            template: ServerTemplate {
                kind: TEMPLATE_KIND.into(),
                name: "k3s node".into(),
                description: Some("Lightweight Kubernetes node on k3s talking over VPC.".into()),
                labels: Some(vec!["starter".into(), "containers".into(), "kubernetes".into()]),
                created_at: CREATED_AT.into(),
                updated_at: None,
                source: None,
                variables: Some(vec![
                    TemplateVariable { name: "k3s_role".into(), label: Some("Role".into()), description: None, default: Some("server".into()), secret: false, required: true },
                    TemplateVariable { name: "k3s_token".into(), label: Some("Cluster token".into()), description: None, default: None, secret: true, required: true },
                    TemplateVariable { name: "k3s_url".into(), label: Some("Server URL".into()), description: None, default: Some("https://10.0.0.1:6443".into()), secret: false, required: false },
                    tz_var(),
                ]),
                spec: ServerTemplateSpec {
                    region: Some("syd".into()),
                    size: Some("std-2vcpu".into()),
                    image: Some("ubuntu-24.04".into()),
                    options: Some(opts(1, 0, 0, 0, false, None)),
                    firewall_rules: Some(vec![
                        fw_rule("accept", "tcp", Some(&["22"]), "SSH", &[ANY]),
                        fw_rule("accept", "tcp", Some(&["6443"]), "Kubernetes API", &[ANY]),
                        fw_rule("accept", "tcp", Some(&["80", "443"]), "Ingress", &[ANY]),
                        fw_rule("accept", "all", None, "VPC", &["10.0.0.0/8"]),
                        ping_rule(),
                        drop_all(),
                    ]),
                    tags: Some(vec!["k3s".into()]),
                    cloud_init: Some("#cloud-config\nhostname: {{hostname}}\ntimezone: {{timezone}}\n".into()),
                    ..Default::default()
                },
            },
        },
        StarterTemplate {
            slug: "starter-postgresql-16",
            template: ServerTemplate {
                kind: TEMPLATE_KIND.into(),
                name: "PostgreSQL 16".into(),
                description: Some("PostgreSQL 16 tuned to RAM, private network only, nightly pg_dump.".into()),
                labels: Some(vec!["starter".into(), "database".into()]),
                created_at: CREATED_AT.into(),
                updated_at: None,
                source: None,
                variables: Some(vec![
                    TemplateVariable { name: "db_name".into(), label: Some("Database name".into()), description: None, default: Some("app".into()), secret: false, required: true },
                    TemplateVariable { name: "db_user".into(), label: Some("Database owner".into()), description: None, default: Some("app".into()), secret: false, required: true },
                    TemplateVariable { name: "db_password".into(), label: Some("Owner password".into()), description: None, default: None, secret: true, required: true },
                    TemplateVariable { name: "allowed_cidr".into(), label: Some("Client network".into()), description: None, default: Some("10.0.0.0/8".into()), secret: false, required: true },
                    tz_var(),
                ]),
                spec: ServerTemplateSpec {
                    region: Some("syd".into()),
                    size: Some("std-2vcpu".into()),
                    image: Some("ubuntu-24.04".into()),
                    options: Some(opts(1, 2, 1, 1, true, Some(4096))),
                    firewall_rules: Some(vec![
                        fw_rule("accept", "tcp", Some(&["22"]), "SSH", &[ANY]),
                        fw_rule("accept", "tcp", Some(&["5432"]), "PostgreSQL from clients", &["{{allowed_cidr}}"]),
                        ping_rule(),
                        drop_all(),
                    ]),
                    tags: Some(vec!["database".into(), "postgres".into()]),
                    cloud_init: Some("#cloud-config\nhostname: {{hostname}}\ntimezone: {{timezone}}\n".into()),
                    ..Default::default()
                },
            },
        },
    ]
}
