//! Create Server Modal (`CreateServerModal.tsx` + `PlanBlocks.tsx`).
//!
//! Designed to render inside `@app-shell`'s shared `Modal` shell via `view_body(s, cx)`.
//! A framed wrapper `view_modal_frame(s, cx)` is also exported for standalone preview & tests.
//!
//! - Zero hardcoded real prices: every figure is calculated strictly via `bldesk_core::pricing`
//!   from `FleetData` sizes/images/software/account tax code.
//! - Missing `price_monthly` renders `"—"` with a warning banner (never `$0.00`).
//! - Labelled `"before tax"` or `"(incl. $X.XX <tax>)"` strictly from `Account.tax_code`.
//! - Exposes `review_create_server` (minting `ReviewedCreateServer` via `ConfirmGate`).

use std::collections::{BTreeMap, BTreeSet};

use bldesk_core::api::schema::{
    CreateServerRequest, DistributionFeature, Image, IntOrString, License, Size, SizeOptionsRequest,
};
use bldesk_core::confirm::{
    ChangeId, ConfirmGate, ConfirmRequest, FieldChange, HistoryStore, ReviewedCreateServer,
    Severity,
};
use bldesk_core::pricing::{
    ConfiguredCost, ConfiguredCostInput, PlanBlock, RetentionFrequency, below_image_minimum,
    billing_total, cloud_init_to_send, compare_version_names, configured_cost, default_disk,
    disk_choices, disk_floor, hostname_fields, is_capacity_block, memory_choices,
    plan_monthly_price, plan_radio_name, plan_unavailable_reason, retention_option_label,
    retention_wording, tax_basis,
};
use bldesk_core::templates::{
    CreateServerPrefill, ServerTemplate, TEMPLATE_KIND, TemplateSizeOptions,
};
use rune::tok::{radius, type_};
use rune::{Color, Cursor, Cx, El, ScrollSpec, TextEdit, TextStyle, col, el, row, spacer, text};

use super::{
    FleetMsg, choice_chip, divider, emit, hint_text, image_display_name, image_to_like,
    multiline_input, single_line_input, size_to_like, tax_code_to_like, templates, warning_banner,
};
use crate::icons::distro_logo_el;
use crate::state::{ActiveSection, AppIntent, AppState, FleetData, PendingMutation};
use crate::theme::{ThemePalette, card, error_banner, font, primary_btn, secondary_btn};

/// Web-panel ordering so distribution tiles never reshuffle across API responses.
const DISTRO_ORDER: &[&str] = &[
    "Ubuntu",
    "Debian",
    "cPanel+WHM",
    "Windows",
    "BYO",
    "AlmaLinux",
    "KDE",
    "Rocky",
];

const PLAN_TYPE_ORDER: &[&str] = &["vps", "hdd", "cpu", "ded"];

const CAPACITY_NOTE: &str =
    "We currently do not have resources available to provision a server on these plans.";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SimpleBackupsChoice {
    Onsite,
    Both,
    #[default]
    None,
}

/// Persistent UI state for the Create Server form.
pub struct CreateServerState {
    pub is_open: bool,
    pub region: String,
    pub distro: String,
    pub image_slug: Option<String>,
    pub plan_type: String,
    pub size_slug: Option<String>,
    pub memory_mb: Option<u64>,
    pub disk_gb: Option<u64>,
    pub show_all: bool,
    pub hostname: TextEdit,
    pub password: TextEdit,
    pub vpc_id: Option<i64>,
    pub selected_keys: Vec<i64>,
    pub keys_touched: bool,
    pub template_key_names: Vec<String>,
    pub ip_count: u64,
    pub daily_backups: u64,
    pub weekly_backups: u64,
    pub monthly_backups: u64,
    pub offsite_backups: bool,
    pub simple_backups: SimpleBackupsChoice,
    pub selected_licences: BTreeMap<i64, i32>,
    pub cloud_init_on: bool,
    pub cloud_init: TextEdit,
    pub agreed: bool,
    pub error: Option<String>,
    pub follow_up_template: Option<ServerTemplate>,
}

impl Default for CreateServerState {
    fn default() -> Self {
        Self {
            is_open: false,
            region: "syd".to_owned(),
            distro: "Ubuntu".to_owned(),
            image_slug: None,
            plan_type: "vps".to_owned(),
            size_slug: None,
            memory_mb: None,
            disk_gb: None,
            show_all: false,
            hostname: TextEdit::default(),
            password: TextEdit::default(),
            vpc_id: None,
            selected_keys: Vec::new(),
            keys_touched: false,
            template_key_names: Vec::new(),
            ip_count: 1,
            daily_backups: 0,
            weekly_backups: 0,
            monthly_backups: 0,
            offsite_backups: false,
            simple_backups: SimpleBackupsChoice::None,
            selected_licences: BTreeMap::new(),
            cloud_init_on: false,
            cloud_init: TextEdit::default(),
            agreed: false,
            error: None,
            follow_up_template: None,
        }
    }
}

impl CreateServerState {
    pub fn open(
        &mut self,
        fleet: &FleetData,
        prefill: Option<&CreateServerPrefill>,
        template: Option<ServerTemplate>,
    ) {
        *self = Self {
            is_open: true,
            follow_up_template: template,
            ..Self::default()
        };

        // Default region to first available region in fleet data
        if let Some(r) = fleet.regions.iter().find(|r| r.available) {
            self.region = r.slug.clone();
        }

        // Apply prefill if opening from a template
        if let Some(p) = prefill {
            self.hostname.replace_text(p.hostname.clone());
            if let Some(reg) = &p.region
                && !reg.is_empty()
            {
                self.region = reg.clone();
            }
            if let Some(img_slug) = &p.image_slug
                && let Some(img) = fleet
                    .images
                    .iter()
                    .find(|i| i.slug.as_deref() == Some(img_slug.as_str()))
            {
                if let Some(d) = &img.distribution {
                    self.distro = d.clone();
                }
                self.image_slug = img.slug.clone();
            }
            if let Some(sz_slug) = &p.size_slug
                && let Some(sz) = fleet.sizes.iter().find(|x| &x.slug == sz_slug)
            {
                self.plan_type = if sz.size_type.slug.is_empty() {
                    "vps".to_owned()
                } else {
                    sz.size_type.slug.clone()
                };
                self.size_slug = Some(sz.slug.clone());
            }
            if let Some(opts) = &p.options {
                self.memory_mb = opts.memory;
                self.disk_gb = opts.disk;
                if let Some(ips) = opts.ipv4_addresses {
                    self.ip_count = ips.max(1) as u64;
                }
                if opts.daily_backups.is_some()
                    || opts.weekly_backups.is_some()
                    || opts.monthly_backups.is_some()
                {
                    self.daily_backups = opts.daily_backups.unwrap_or(0) as u64;
                    self.weekly_backups = opts.weekly_backups.unwrap_or(0) as u64;
                    self.monthly_backups = opts.monthly_backups.unwrap_or(0) as u64;
                    self.offsite_backups = opts.offsite_backups.unwrap_or(false);
                    self.show_all = true;
                }
            }
            if let Some(vpc_name) = &p.vpc_name
                && let Some(v) = fleet.vpcs.iter().find(|v| &v.name == vpc_name)
            {
                self.vpc_id = Some(v.id);
                self.show_all = true;
            }
            if let Some(key_names) = &p.ssh_key_names {
                self.keys_touched = true;
                self.template_key_names = key_names.clone();
                self.selected_keys = fleet
                    .ssh_keys
                    .iter()
                    .filter(|k| {
                        k.name
                            .as_deref()
                            .is_some_and(|n| key_names.iter().any(|want| want == n))
                    })
                    .map(|k| k.id)
                    .collect();
                self.show_all = true;
            }
            if let Some(ci) = &p.cloud_init
                && !ci.trim().is_empty()
            {
                self.cloud_init.replace_text(ci.clone());
                self.cloud_init_on = true;
                self.show_all = true;
            }
        }

        // Tick default SSH keys when template didn't specify keys
        if !self.keys_touched {
            self.selected_keys = fleet
                .ssh_keys
                .iter()
                .filter(|k| k.default)
                .map(|k| k.id)
                .collect();
        }

        self.ensure_valid_selections(fleet);
    }

    fn ensure_valid_selections(&mut self, fleet: &FleetData) {
        let distros = ordered_distros(&fleet.images);
        if !distros.is_empty() && !distros.iter().any(|d| d == &self.distro) {
            self.distro = distros[0].clone();
        }
        let versions = filtered_versions(&fleet.images, &self.distro, &self.region);
        if !versions.is_empty()
            && !versions
                .iter()
                .any(|v| v.slug.as_deref() == self.image_slug.as_deref())
        {
            self.image_slug = versions[0].slug.clone();
        }
        let ptypes = ordered_plan_types(&fleet.sizes);
        if !ptypes.is_empty() && !ptypes.iter().any(|(slug, _)| slug == &self.plan_type) {
            self.plan_type = ptypes[0].0.clone();
        }
        let image = selected_image(self, fleet);
        let img_like = image.map(image_to_like);
        let plans = filtered_plans(&fleet.sizes, &self.plan_type, img_like.as_ref());
        let valid_current = self
            .size_slug
            .as_deref()
            .and_then(|slug| plans.iter().find(|p| p.slug == slug))
            .is_some_and(|p| {
                plan_unavailable_reason(&size_to_like(p), &self.region, img_like.as_ref()).is_none()
            });
        if !valid_current {
            self.size_slug = plans
                .iter()
                .find(|p| {
                    plan_unavailable_reason(&size_to_like(p), &self.region, img_like.as_ref())
                        .is_none()
                })
                .map(|p| p.slug.clone());
        }
        if let Some(sz) = selected_size(self, fleet) {
            let sz_like = size_to_like(sz);
            if self.memory_mb.is_none() {
                self.memory_mb = Some(sz_like.memory);
            }
            let floor = disk_floor(&sz_like, img_like.as_ref());
            let disk = self.disk_gb.unwrap_or_else(|| default_disk(&sz_like));
            self.disk_gb = Some(disk.max(floor));
        }
        if let Some(img) = image
            && !image_accepts_user_data(img)
        {
            self.cloud_init_on = false;
        }
    }

    fn effective_backups(&self) -> (u64, u64, u64, bool) {
        if self.show_all {
            let total = self.daily_backups + self.weekly_backups + self.monthly_backups;
            (
                self.daily_backups,
                self.weekly_backups,
                self.monthly_backups,
                self.offsite_backups && total > 0,
            )
        } else {
            match self.simple_backups {
                SimpleBackupsChoice::Onsite => (2, 0, 0, false),
                SimpleBackupsChoice::Both => (2, 0, 0, true),
                SimpleBackupsChoice::None => (0, 0, 0, false),
            }
        }
    }
}

fn ordered_distros(images: &[Image]) -> Vec<String> {
    let present: BTreeSet<String> = images
        .iter()
        .filter_map(|i| i.distribution.clone())
        .filter(|d| !d.is_empty())
        .collect();
    let mut out: Vec<String> = DISTRO_ORDER
        .iter()
        .filter(|&&d| present.contains(d))
        .map(|&d| d.to_owned())
        .collect();
    for d in present {
        if !DISTRO_ORDER.contains(&d.as_str()) {
            out.push(d);
        }
    }
    out
}

fn filtered_versions<'a>(images: &'a [Image], distro: &str, region: &str) -> Vec<&'a Image> {
    let mut out: Vec<&'a Image> = images
        .iter()
        .filter(|i| {
            i.distribution.as_deref() == Some(distro)
                && (i.regions.is_empty() || i.regions.iter().any(|r| r == region))
        })
        .collect();
    out.sort_by(|a, b| {
        let an = a.slug.as_deref().unwrap_or(&a.name);
        let bn = b.slug.as_deref().unwrap_or(&b.name);
        compare_version_names(an, bn)
    });
    out
}

fn ordered_plan_types(sizes: &[Size]) -> Vec<(String, String)> {
    let mut seen: BTreeMap<String, String> = BTreeMap::new();
    for s in sizes {
        let slug = if s.size_type.slug.is_empty() {
            "vps".to_owned()
        } else {
            s.size_type.slug.clone()
        };
        seen.entry(slug.clone()).or_insert_with(|| {
            if s.size_type.name.is_empty() {
                slug
            } else {
                s.size_type.name.clone()
            }
        });
    }
    let mut out = Vec::new();
    for &t in PLAN_TYPE_ORDER {
        if let Some(name) = seen.remove(t) {
            out.push((t.to_owned(), name));
        }
    }
    for (slug, name) in seen {
        out.push((slug, name));
    }
    out
}

fn filtered_plans<'a>(
    sizes: &'a [Size],
    plan_type: &str,
    image: Option<&bldesk_core::pricing::ImageLike>,
) -> Vec<&'a Size> {
    sizes
        .iter()
        .filter(|s| {
            let slug = if s.size_type.slug.is_empty() {
                "vps"
            } else {
                s.size_type.slug.as_str()
            };
            slug == plan_type && !below_image_minimum(&size_to_like(s), image)
        })
        .collect()
}

fn selected_image<'a>(s: &CreateServerState, fleet: &'a FleetData) -> Option<&'a Image> {
    let versions = filtered_versions(&fleet.images, &s.distro, &s.region);
    versions
        .iter()
        .copied()
        .find(|v| v.slug.as_deref() == s.image_slug.as_deref())
        .or_else(|| versions.first().copied())
}

fn selected_size<'a>(s: &CreateServerState, fleet: &'a FleetData) -> Option<&'a Size> {
    let slug = s.size_slug.as_deref()?;
    fleet.sizes.iter().find(|x| x.slug == slug)
}

fn image_accepts_user_data(image: &Image) -> bool {
    image
        .distribution_info
        .features
        .contains(&DistributionFeature::UserData)
}

fn licences_monthly_total(s: &CreateServerState, fleet: &FleetData) -> f64 {
    let Some(img_slug) = selected_image(s, fleet).and_then(|i| i.slug.as_deref()) else {
        return 0.0;
    };
    let Some(offered) = fleet.os_software.get(img_slug) else {
        return 0.0;
    };
    s.selected_licences
        .iter()
        .filter_map(|(&sw_id, &count)| {
            if count <= 0 {
                return None;
            }
            offered
                .iter()
                .find(|l| l.software.id == sw_id)
                .map(|l| l.software.cost_per_licence_per_month * count as f64)
        })
        .sum()
}

/// Computes live monthly cost + account tax total strictly via `bldesk_core::pricing`.
/// Returns `None` if no plan is selected or `price_monthly` is missing (never `$0`).
pub fn current_pricing(
    s: &CreateServerState,
    fleet: &FleetData,
) -> Option<(ConfiguredCost, bldesk_core::pricing::BillingTotal)> {
    let sz = selected_size(s, fleet)?;
    let sz_like = size_to_like(sz);
    let img_like = selected_image(s, fleet).map(image_to_like);
    let (daily, weekly, monthly, offsite) = s.effective_backups();
    let mem = s.memory_mb.unwrap_or(sz_like.memory);
    let disk = s.disk_gb.unwrap_or_else(|| default_disk(&sz_like));
    let cost = configured_cost(&ConfiguredCostInput {
        size: &sz_like,
        image: img_like.as_ref(),
        memory_mb: mem,
        disk_gb: disk,
        ip_count: s.ip_count.max(1),
        daily_backups: daily,
        weekly_backups: weekly,
        monthly_backups: monthly,
        offsite_backups: offsite,
        transfer_tb: None,
        licences_monthly: licences_monthly_total(s, fleet),
    })?;
    let tax_like = tax_code_to_like(fleet.account.as_ref());
    let total = billing_total(cost.total, tax_like.as_ref());
    Some((cost, total))
}

fn missing_template_key_names(s: &CreateServerState, fleet: &FleetData) -> Vec<String> {
    if s.template_key_names.is_empty() || fleet.ssh_keys.is_empty() {
        return Vec::new();
    }
    s.template_key_names
        .iter()
        .filter(|want| {
            !fleet
                .ssh_keys
                .iter()
                .any(|k| k.name.as_deref() == Some(want.as_str()))
        })
        .cloned()
        .collect()
}

/// Validates form inputs and builds both the strict `CreateServerRequest` and `ConfirmRequest`.
pub fn build_create_request(
    s: &CreateServerState,
    fleet: &FleetData,
    profile_id: &str,
) -> Result<(CreateServerRequest, ConfirmRequest), String> {
    let image = selected_image(s, fleet).ok_or_else(|| "Choose an operating system.".to_owned())?;
    let img_slug = image
        .slug
        .clone()
        .ok_or_else(|| "Choose an operating system.".to_owned())?;
    let sz = selected_size(s, fleet).ok_or_else(|| "Choose a plan.".to_owned())?;
    let sz_like = size_to_like(sz);
    let img_like = image_to_like(image);
    if let Some(blocked) = plan_unavailable_reason(&sz_like, &s.region, Some(&img_like)) {
        return Err(blocked.message);
    }
    if !s.agreed {
        return Err("You need to accept the Terms of Service and refund policy.".to_owned());
    }
    let host = hostname_fields(&s.hostname.text);
    let accepts_ud = image_accepts_user_data(image);
    let user_data =
        cloud_init_to_send(accepts_ud, s.cloud_init_on, &s.cloud_init.text).map(ToOwned::to_owned);
    let (daily, weekly, monthly, offsite) = s.effective_backups();
    let mem = s.memory_mb.unwrap_or(sz_like.memory);
    let disk = s.disk_gb.unwrap_or_else(|| default_disk(&sz_like));

    let ssh_keys = if !fleet.ssh_keys.is_empty() || s.keys_touched {
        Some(
            s.selected_keys
                .iter()
                .map(|&id| IntOrString::Int(id))
                .collect(),
        )
    } else {
        None
    };

    let licenses: Vec<License> = s
        .selected_licences
        .iter()
        .filter(|&(_, &c)| c > 0)
        .map(|(&software_id, &count)| License { count, software_id })
        .collect();

    let pw_trimmed = s.password.text.trim();
    let body = CreateServerRequest {
        backups: None,
        image: IntOrString::String(img_slug.clone()),
        ipv6: None,
        licenses: (!licenses.is_empty()).then_some(licenses),
        name: host.request_name.clone(),
        options: Some(SizeOptionsRequest {
            daily_backups: Some(daily as i32),
            disk: (disk != default_disk(&sz_like)).then_some(disk as i32),
            ipv4_addresses: Some(s.ip_count.max(1) as i32),
            memory: (mem != sz_like.memory).then_some(mem as i32),
            monthly_backups: Some(monthly as i32),
            offsite_backups: Some(offsite),
            transfer: None,
            weekly_backups: Some(weekly as i32),
        }),
        password: (!pw_trimmed.is_empty()).then(|| pw_trimmed.to_owned()),
        port_blocking: None,
        region: s.region.clone(),
        separate_private_network_interface: None,
        size: sz.slug.clone(),
        ssh_keys,
        user_data,
        vpc_id: s.vpc_id,
        vpc_ipv4_address: None,
    };

    let mut changes: Vec<FieldChange> = host
        .changes
        .iter()
        .map(|c| FieldChange {
            label: c.label.clone(),
            from: None,
            to: Some(c.to.clone()),
        })
        .collect();
    changes.push(FieldChange {
        label: "Region".to_owned(),
        from: None,
        to: Some(s.region.clone()),
    });
    changes.push(FieldChange {
        label: "Size".to_owned(),
        from: None,
        to: Some(sz.slug.clone()),
    });
    changes.push(FieldChange {
        label: "Image".to_owned(),
        from: None,
        to: Some(img_slug),
    });
    if let Some((_, bt)) = current_pricing(s, fleet) {
        let note = if bt.note.is_empty() {
            String::new()
        } else {
            format!(" {}", bt.note)
        };
        changes.push(FieldChange {
            label: "Monthly total".to_owned(),
            from: None,
            to: Some(format!("${:.2}{note}", bt.total)),
        });
    }

    let req = ConfirmRequest::new("Create server", host.history_target)
        .summary("Provisions a new BinaryLane cloud server with the reviewed configuration.")
        .changes(changes)
        .severity(Severity::Normal)
        .profile(profile_id)
        .log(true);
    Ok((body, req))
}

/// Form-is-the-review helper minting `ReviewedCreateServer` directly via `ConfirmGate`.
pub fn review_create_server(
    s: &CreateServerState,
    fleet: &FleetData,
    profile_id: &str,
    history: &mut HistoryStore,
) -> Result<(ReviewedCreateServer, ChangeId, CreateServerRequest), String> {
    let (body, req) = build_create_request(s, fleet, profile_id)?;
    let target_name = req.target_name.as_deref().unwrap_or("New server");
    let (token, change_id) = ConfirmGate::approve_create_server(
        target_name,
        req.summary.as_deref().unwrap_or(""),
        req.changes,
        profile_id,
        history,
    )
    .map_err(|e| e.to_string())?;
    Ok((token, change_id, body))
}

pub(super) fn handle_msg(s: &mut AppState, msg: FleetMsg, intents: &mut Vec<AppIntent>) {
    match msg {
        FleetMsg::OpenCreateServer(tmpl) => {
            super::open_create_server(s, tmpl);
        }
        FleetMsg::CloseCreateServer => {
            s.fleet_ui.create.is_open = false;
            s.fleet_ui.create.error = None;
        }
        FleetMsg::SetCreateRegion(r) => {
            s.fleet_ui.create.region = r;
            s.fleet_ui.create.ensure_valid_selections(&s.fleet);
        }
        FleetMsg::SetCreateDistro(d) => {
            s.fleet_ui.create.distro = d;
            s.fleet_ui.create.image_slug = None;
            s.fleet_ui.create.error = None;
            s.fleet_ui.create.ensure_valid_selections(&s.fleet);
        }
        FleetMsg::SetCreateImage(slug) => {
            s.fleet_ui.create.image_slug = Some(slug);
            s.fleet_ui.create.error = None;
            s.fleet_ui.create.ensure_valid_selections(&s.fleet);
        }
        FleetMsg::SetCreatePlanType(pt) => {
            s.fleet_ui.create.plan_type = pt;
            s.fleet_ui.create.ensure_valid_selections(&s.fleet);
        }
        FleetMsg::SetCreateSize(slug) => {
            s.fleet_ui.create.size_slug = Some(slug.clone());
            s.fleet_ui.create.error = None;
            if let Some(sz) = s.fleet.sizes.iter().find(|x| x.slug == slug) {
                let sz_like = size_to_like(sz);
                let img_like = selected_image(&s.fleet_ui.create, &s.fleet).map(image_to_like);
                s.fleet_ui.create.memory_mb = Some(sz_like.memory);
                s.fleet_ui.create.disk_gb =
                    Some(default_disk(&sz_like).max(disk_floor(&sz_like, img_like.as_ref())));
            }
        }
        FleetMsg::SetCreateMemory(mem) => {
            s.fleet_ui.create.memory_mb = Some(mem);
        }
        FleetMsg::SetCreateDisk(disk) => {
            s.fleet_ui.create.disk_gb = Some(disk);
        }
        FleetMsg::ToggleCreateShowAll => {
            s.fleet_ui.create.show_all = !s.fleet_ui.create.show_all;
        }
        FleetMsg::SetCreateSimpleBackups(choice) => {
            s.fleet_ui.create.simple_backups = choice;
        }
        FleetMsg::SetCreateVpc(vpc_id) => {
            s.fleet_ui.create.vpc_id = vpc_id;
        }
        FleetMsg::ToggleCreateSshKey(key_id) => {
            s.fleet_ui.create.keys_touched = true;
            let list = &mut s.fleet_ui.create.selected_keys;
            if let Some(pos) = list.iter().position(|&id| id == key_id) {
                list.remove(pos);
            } else {
                list.push(key_id);
            }
        }
        FleetMsg::SetCreateIpCount(n) => {
            s.fleet_ui.create.ip_count = n.max(1);
        }
        FleetMsg::SetCreateDailyBackups(n) => {
            s.fleet_ui.create.daily_backups = n.min(10);
            if s.fleet_ui.create.daily_backups
                + s.fleet_ui.create.weekly_backups
                + s.fleet_ui.create.monthly_backups
                == 0
            {
                s.fleet_ui.create.offsite_backups = false;
            }
        }
        FleetMsg::SetCreateWeeklyBackups(n) => {
            s.fleet_ui.create.weekly_backups = n.min(10);
            if s.fleet_ui.create.daily_backups
                + s.fleet_ui.create.weekly_backups
                + s.fleet_ui.create.monthly_backups
                == 0
            {
                s.fleet_ui.create.offsite_backups = false;
            }
        }
        FleetMsg::SetCreateMonthlyBackups(n) => {
            s.fleet_ui.create.monthly_backups = n.min(10);
            if s.fleet_ui.create.daily_backups
                + s.fleet_ui.create.weekly_backups
                + s.fleet_ui.create.monthly_backups
                == 0
            {
                s.fleet_ui.create.offsite_backups = false;
            }
        }
        FleetMsg::ToggleCreateOffsiteBackups => {
            let total = s.fleet_ui.create.daily_backups
                + s.fleet_ui.create.weekly_backups
                + s.fleet_ui.create.monthly_backups;
            if total > 0 {
                s.fleet_ui.create.offsite_backups = !s.fleet_ui.create.offsite_backups;
            }
        }
        FleetMsg::ToggleCreateCloudInit => {
            s.fleet_ui.create.cloud_init_on = !s.fleet_ui.create.cloud_init_on;
        }
        FleetMsg::ToggleCreateLicence(sw_id) => {
            if let Some(existing) = s.fleet_ui.create.selected_licences.remove(&sw_id) {
                if existing <= 0 {
                    s.fleet_ui.create.selected_licences.insert(sw_id, 1);
                }
            } else {
                s.fleet_ui.create.selected_licences.insert(sw_id, 1);
            }
        }
        FleetMsg::ToggleCreateAgreed => {
            s.fleet_ui.create.agreed = !s.fleet_ui.create.agreed;
            if s.fleet_ui.create.agreed {
                s.fleet_ui.create.error = None;
            }
        }
        FleetMsg::SaveCreateAsTemplate => {
            let c = &s.fleet_ui.create;
            let (daily, weekly, monthly, offsite) = c.effective_backups();
            let vpc_name = c
                .vpc_id
                .and_then(|vid| s.fleet.vpcs.iter().find(|v| v.id == vid))
                .map(|v| v.name.clone());
            let key_names: Vec<String> = s
                .fleet
                .ssh_keys
                .iter()
                .filter(|k| c.selected_keys.contains(&k.id))
                .filter_map(|k| k.name.clone())
                .collect();
            let draft = ServerTemplate {
                kind: TEMPLATE_KIND.to_owned(),
                name: if c.hostname.text.trim().is_empty() {
                    "New template".to_owned()
                } else {
                    format!("{} template", c.hostname.text.trim())
                },
                description: None,
                labels: None,
                created_at: "2026-12-21T00:00:00.000Z".to_owned(),
                updated_at: None,
                source: None,
                variables: None,
                spec: bldesk_core::templates::ServerTemplateSpec {
                    region: Some(c.region.clone()),
                    size: c.size_slug.clone(),
                    image: c.image_slug.clone(),
                    options: Some(TemplateSizeOptions {
                        memory: c.memory_mb,
                        disk: c.disk_gb,
                        ipv4_addresses: Some(c.ip_count.max(1) as u32),
                        daily_backups: Some(daily as u32),
                        weekly_backups: Some(weekly as u32),
                        monthly_backups: Some(monthly as u32),
                        offsite_backups: Some(offsite),
                    }),
                    ssh_keys: Some(key_names),
                    vpc: vpc_name,
                    firewall_rules: None,
                    tags: None,
                    cloud_init: (c.cloud_init_on && !c.cloud_init.text.trim().is_empty())
                        .then(|| c.cloud_init.text.clone()),
                },
            };
            s.fleet_ui.create.is_open = false;
            templates::open_editor_draft(s, draft);
            intents.push(AppIntent::Navigate(ActiveSection::Templates));
        }
        FleetMsg::SubmitCreateServer => {
            let profile_id = s.active_profile_id();
            match build_create_request(&s.fleet_ui.create, &s.fleet, &profile_id) {
                Ok((body, req)) => {
                    let follow_up_template = s.fleet_ui.create.follow_up_template.clone();
                    s.fleet_ui.create.error = None;
                    s.fleet_ui.create.is_open = false;
                    intents.push(AppIntent::OpenConfirm(
                        req,
                        PendingMutation::CreateServer {
                            body,
                            follow_up_template,
                        },
                    ));
                }
                Err(msg) => {
                    s.fleet_ui.create.error = Some(msg);
                }
            }
        }
        _ => {}
    }
}

/// Framed modal wrapper for standalone preview and headless tests.
/// In production `@app-shell` mounts `view_body(s, cx)` inside its shared `Modal` shell.
pub fn view_modal_frame(s: &AppState, cx: &mut Cx<AppState>) -> El {
    let p = ThemePalette::for_mode(s.dark);
    col()
        .key("create-server-modal-frame")
        .w_full()
        .h_full()
        .padding(20.0)
        .center()
        .fill(Color::BLACK.alpha(0.55))
        .child(
            col()
                .w(920.0)
                .max_h(760.0)
                .radius(radius::LG)
                .fill(p.surface)
                .border(1.0, p.border)
                .child(
                    row()
                        .w_full()
                        .px(16.0)
                        .py(12.0)
                        .center_y()
                        .justify_between()
                        .child(
                            text("Add a Cloud Server")
                                .role("heading")
                                .level(1)
                                .font(type_::TITLE)
                                .color(p.text),
                        )
                        .child(
                            secondary_btn("create-modal-close", "Close", &p).on_press(
                                |st: &mut AppState| emit(st, FleetMsg::CloseCreateServer),
                            ),
                        ),
                )
                .child(divider(p.border))
                .child(
                    col()
                        .key("create-server-frame-scroll")
                        .w_full()
                        .min_h(0.0)
                        .max_h(680.0)
                        .scroll(ScrollSpec::default())
                        .child(view_body(s, cx)),
                ),
        )
}

/// Inner body rendered inside `@app-shell`'s shared `Modal` shell (never its own portal).
pub fn view_body(s: &AppState, _cx: &mut Cx<AppState>) -> El {
    let p = ThemePalette::for_mode(s.dark);
    let c = &s.fleet_ui.create;
    let fleet = &s.fleet;
    let image = selected_image(c, fleet);
    let img_like = image.map(image_to_like);
    let selected_sz = selected_size(c, fleet);
    let tax_like = tax_code_to_like(fleet.account.as_ref());
    let basis = tax_basis(tax_like.as_ref());
    let basis_suffix = if basis.is_empty() {
        String::new()
    } else {
        format!(" {basis}")
    };

    let mut body = col()
        .key("create-server-body")
        .w_full()
        .padding(16.0)
        .gap(16.0);

    // --- Step 1: Location & OS ---
    let mut region_row = row().gap(6.0).scroll_x();
    for r in &fleet.regions {
        let slug = r.slug.clone();
        region_row = region_row.child(
            choice_chip(
                format!("create-region-{}", r.slug),
                r.name.clone(),
                c.region == r.slug,
                !r.available,
                &p,
            )
            .on_press(move |st: &mut AppState| emit(st, FleetMsg::SetCreateRegion(slug.clone()))),
        );
    }

    let mut distro_row = row().gap(8.0).scroll_x();
    for d in ordered_distros(&fleet.images) {
        let d_cl = d.clone();
        let active = c.distro == d;
        distro_row = distro_row.child(
            col()
                .key(format!("create-distro-{d}"))
                .role("button")
                .label(d.clone())
                .focusable(true)
                .press_on_return()
                .cursor(Cursor::Pointer)
                .w(88.0)
                .h(78.0)
                .shrink()
                .center()
                .gap(6.0)
                .radius(6.0)
                .fill(if active {
                    if p.dark {
                        Color::srgb_u8(73, 80, 87)
                    } else {
                        p.accent_soft
                    }
                } else {
                    p.surface_alt
                })
                .border(
                    if active { 2.0 } else { 1.0 },
                    if active { p.brand_blue } else { p.border },
                )
                .hover_fill(p.hover)
                .on_press(move |st: &mut AppState| {
                    emit(st, FleetMsg::SetCreateDistro(d_cl.clone()))
                })
                .child(distro_logo_el(Some(&d), 34.0))
                .child(
                    text(d.clone())
                        .font(TextStyle::new(11.5, if active { 600.0 } else { 500.0 }))
                        .color(if active { p.text } else { p.text_muted }),
                ),
        );
    }

    let versions = filtered_versions(&fleet.images, &c.distro, &c.region);
    let mut ver_row = row().gap(6.0).scroll_x();
    for v in &versions {
        let slug = v.slug.clone().unwrap_or_default();
        let active = image.and_then(|i| i.slug.as_deref()) == v.slug.as_deref();
        ver_row = ver_row.child(
            choice_chip(
                format!("create-ver-{slug}"),
                image_display_name(v),
                active,
                false,
                &p,
            )
            .on_press(move |st: &mut AppState| emit(st, FleetMsg::SetCreateImage(slug.clone()))),
        );
    }

    body = body.child(section_box(
        1,
        "Select your location and operating system",
        None,
        col()
            .w_full()
            .gap(8.0)
            .child(text("Location").font(type_::LABEL).color(p.text_muted))
            .child(region_row)
            .child(
                text("Operating system")
                    .font(type_::LABEL)
                    .color(p.text_muted),
            )
            .child(distro_row)
            .child(
                text("Select Version")
                    .font(type_::LABEL)
                    .color(p.text_muted),
            )
            .child(ver_row),
        &p,
    ));

    // --- Step 2: Plan ---
    let mut ptype_row = row().gap(6.0).scroll_x();
    for (slug, name) in ordered_plan_types(&fleet.sizes) {
        let slug_cl = slug.clone();
        ptype_row = ptype_row.child(
            choice_chip(
                format!("create-ptype-{slug}"),
                name,
                c.plan_type == slug,
                false,
                &p,
            )
            .on_press(move |st: &mut AppState| {
                emit(st, FleetMsg::SetCreatePlanType(slug_cl.clone()))
            }),
        );
    }

    let plans = filtered_plans(&fleet.sizes, &c.plan_type, img_like.as_ref());
    let mut blocks: Vec<PlanBlock> = Vec::new();
    let mut seen_block_msgs = BTreeSet::new();

    let mut plan_table = col()
        .key("create-plan-table")
        .w_full()
        .radius(radius::SM)
        .border(1.0, p.border)
        .child(
            row()
                .w_full()
                .px(10.0)
                .py(6.0)
                .fill(p.surface_alt)
                .child(
                    text("Processor")
                        .w(130.0)
                        .font(type_::LABEL)
                        .color(p.text_muted),
                )
                .child(
                    text("Memory")
                        .w(100.0)
                        .font(type_::LABEL)
                        .color(p.text_muted),
                )
                .child(
                    text("Storage")
                        .w(120.0)
                        .font(type_::LABEL)
                        .color(p.text_muted),
                )
                .child(
                    text("Transfer")
                        .w(100.0)
                        .font(type_::LABEL)
                        .color(p.text_muted),
                )
                .child(spacer())
                .child(text("Price").font(type_::LABEL).color(p.text_muted)),
        )
        .child(divider(p.border));

    for pl in &plans {
        let pl_like = size_to_like(pl);
        let blocked = plan_unavailable_reason(&pl_like, &c.region, img_like.as_ref());
        if let Some(b) = &blocked
            && seen_block_msgs.insert(b.message.clone())
        {
            blocks.push(b.clone());
        }
        let is_sel = c.size_slug.as_deref() == Some(pl.slug.as_str());
        let mem = if is_sel {
            c.memory_mb.unwrap_or(pl_like.memory)
        } else {
            pl_like.memory
        };
        let disk = if is_sel {
            c.disk_gb.unwrap_or_else(|| default_disk(&pl_like))
        } else {
            default_disk(&pl_like)
        };
        let price_opt = plan_monthly_price(&pl_like, img_like.as_ref(), mem, disk);
        let radio_name = plan_radio_name(
            pl_like.vcpus,
            pl_like.vcpu_units.as_deref(),
            pl_like.transfer,
            mem,
            disk,
            price_opt,
        );
        let price_label = price_opt
            .map(|m| format!("${m:.2}{basis_suffix}"))
            .unwrap_or_else(|| "—".to_owned());
        let slug_cl = pl.slug.clone();

        let radio_dot = el()
            .size(14.0, 14.0)
            .radius(7.0)
            .center()
            .shrink()
            .border(
                if is_sel { 4.0 } else { 1.5 },
                if is_sel { p.brand_blue } else { p.text_dim },
            )
            .fill(if is_sel {
                Color::WHITE
            } else {
                Color::TRANSPARENT
            });

        let mut r = row()
            .key(format!("create-plan-{}", pl.slug))
            .role("radio")
            .label(radio_name)
            .w_full()
            .px(12.0)
            .py(9.0)
            .center_y()
            .fill(if is_sel {
                p.brand_blue.alpha(if p.dark { 0.22 } else { 0.12 })
            } else {
                p.surface
            })
            .child(
                row()
                    .w(130.0)
                    .gap(8.0)
                    .center_y()
                    .shrink()
                    .child(radio_dot)
                    .child(
                        text(format!(
                            "{} {}{}",
                            pl_like.vcpus,
                            pl_like.vcpu_units.as_deref().unwrap_or("VCPU"),
                            if pl_like.vcpus == 1 { "" } else { "s" }
                        ))
                        .font(TextStyle::new(12.0, if is_sel { 600.0 } else { 400.0 }))
                        .color(p.text),
                    ),
            )
            .child(
                text(format!("{} GB", mem as f64 / 1024.0))
                    .w(100.0)
                    .font(type_::LABEL)
                    .color(p.text),
            )
            .child(
                text(format!("{disk} GB"))
                    .w(120.0)
                    .font(type_::LABEL)
                    .color(p.text),
            )
            .child(
                text(format!("{:.0} GB", pl_like.transfer * 1000.0))
                    .w(100.0)
                    .font(type_::LABEL)
                    .color(p.text_muted),
            )
            .child(spacer())
            .child(text(price_label).font(type_::LABEL).color(p.text));

        if let Some(b) = blocked {
            r = r.opacity(0.45).help(b.message);
        } else {
            r = r
                .focusable(true)
                .press_on_return()
                .cursor(Cursor::Pointer)
                .hover_fill(p.hover)
                .on_press(move |st: &mut AppState| {
                    emit(st, FleetMsg::SetCreateSize(slug_cl.clone()))
                });
        }
        plan_table = plan_table.child(r).child(divider(p.border_subtle));
    }

    if !blocks.is_empty() {
        let has_cap = blocks.iter().any(is_capacity_block);
        let mut notes = col().w_full().px(10.0).py(6.0).gap(3.0).fill(p.surface_alt);
        for b in blocks.iter().filter(|b| !is_capacity_block(b)) {
            notes = notes.child(hint_text(b.message.clone(), &p));
        }
        if has_cap {
            notes = notes.child(hint_text(CAPACITY_NOTE, &p));
        }
        plan_table = plan_table.child(notes);
    }

    let mut step2 = col()
        .w_full()
        .gap(8.0)
        .child(text("Plan type").font(type_::LABEL).color(p.text_muted))
        .child(ptype_row)
        .child(plan_table);

    // Extra memory/disk steppers when selected plan offers upgrades
    if let Some(sz) = selected_sz {
        let sz_like = size_to_like(sz);
        let mem_choices = memory_choices(&sz_like, c.memory_mb);
        let dsk_choices = disk_choices(&sz_like, img_like.as_ref(), c.disk_gb);
        if mem_choices.len() > 1 {
            let mut mrow = row()
                .gap(4.0)
                .scroll_x()
                .center_y()
                .child(text("Memory:").font(type_::LABEL).color(p.text_muted));
            for m in mem_choices {
                mrow = mrow.child(
                    choice_chip(
                        format!("create-mem-{m}"),
                        format!("{} GB", m as f64 / 1024.0),
                        c.memory_mb == Some(m),
                        false,
                        &p,
                    )
                    .on_press(move |st: &mut AppState| emit(st, FleetMsg::SetCreateMemory(m))),
                );
            }
            step2 = step2.child(mrow);
        }
        if dsk_choices.len() > 1 {
            let mut drow = row()
                .gap(4.0)
                .scroll_x()
                .center_y()
                .child(text("Storage:").font(type_::LABEL).color(p.text_muted));
            for d in dsk_choices.into_iter().take(10) {
                drow = drow.child(
                    choice_chip(
                        format!("create-disk-{d}"),
                        format!("{d} GB"),
                        c.disk_gb == Some(d),
                        false,
                        &p,
                    )
                    .on_press(move |st: &mut AppState| emit(st, FleetMsg::SetCreateDisk(d))),
                );
            }
            step2 = step2.child(drow);
        }
    }
    body = body.child(section_box(
        2,
        "Choose your Cloud Server resources",
        None,
        step2,
        &p,
    ));

    // --- Step 3: Settings & Live Billing ---
    let toggle_all = secondary_btn(
        "create-toggle-all",
        if c.show_all { "Show Less" } else { "View All" },
        &p,
    )
    .on_press(|st: &mut AppState| emit(st, FleetMsg::ToggleCreateShowAll));

    let host = hostname_fields(&c.hostname.text);
    let accepts_ud = image.is_some_and(image_accepts_user_data);

    let mut step3 = col()
        .w_full()
        .gap(8.0)
        .child(text("Hostname").font(type_::LABEL).color(p.text_muted))
    .child(single_line_input(
        "create-hostname-input",
        &c.hostname,
        "server.example.com",
        &p,
        false,
        |st: &mut AppState| &mut st.fleet_ui.create.hostname,
    ))
    .child(hint_text(
        "Optional. Such as vps01.yourcompany.com. If you leave it blank, BinaryLane names the server.",
        &p,
    ));

    if host.blank && c.cloud_init_on && !c.cloud_init.text.trim().is_empty() {
        step3 = step3.child(warning_banner(
            "No hostname is set, so BinaryLane gives the server a name of its own. BLDesk does not update a hostname already written into the cloud-init.",
            &p,
        ));
    }

    // Password option
    step3 = step3
        .child(
            text("Root / admin password (optional)")
                .font(type_::LABEL)
                .color(p.text_muted),
        )
        .child(single_line_input(
            "create-password-input",
            &c.password,
            "Leave blank to email a generated password",
            &p,
            false,
            |st: &mut AppState| &mut st.fleet_ui.create.password,
        ));

    if !c.show_all {
        step3 = step3
            .child(text("Backups").font(type_::LABEL).color(p.text_muted))
            .child(
                row()
                    .gap(6.0)
                    .child(
                        choice_chip(
                            "create-bk-onsite",
                            "Onsite daily backups (2 days)",
                            c.simple_backups == SimpleBackupsChoice::Onsite,
                            false,
                            &p,
                        )
                        .on_press(|st: &mut AppState| {
                            emit(
                                st,
                                FleetMsg::SetCreateSimpleBackups(SimpleBackupsChoice::Onsite),
                            )
                        }),
                    )
                    .child(
                        choice_chip(
                            "create-bk-both",
                            "Onsite and offsite (2 days)",
                            c.simple_backups == SimpleBackupsChoice::Both,
                            false,
                            &p,
                        )
                        .on_press(|st: &mut AppState| {
                            emit(
                                st,
                                FleetMsg::SetCreateSimpleBackups(SimpleBackupsChoice::Both),
                            )
                        }),
                    )
                    .child(
                        choice_chip(
                            "create-bk-none",
                            "Backups are not required",
                            c.simple_backups == SimpleBackupsChoice::None,
                            false,
                            &p,
                        )
                        .on_press(|st: &mut AppState| {
                            emit(
                                st,
                                FleetMsg::SetCreateSimpleBackups(SimpleBackupsChoice::None),
                            )
                        }),
                    ),
            );
    } else {
        // VPC
        let mut vpc_row = row().gap(6.0).scroll_x().child(
            choice_chip("create-vpc-none", "Public", c.vpc_id.is_none(), false, &p)
                .on_press(|st: &mut AppState| emit(st, FleetMsg::SetCreateVpc(None))),
        );
        for v in &fleet.vpcs {
            let vid = v.id;
            vpc_row = vpc_row.child(
                choice_chip(
                    format!("create-vpc-{vid}"),
                    v.name.clone(),
                    c.vpc_id == Some(vid),
                    false,
                    &p,
                )
                .on_press(move |st: &mut AppState| emit(st, FleetMsg::SetCreateVpc(Some(vid)))),
            );
        }
        step3 = step3
            .child(text("Network").font(type_::LABEL).color(p.text_muted))
            .child(vpc_row);

        // SSH keys
        let missing_keys = missing_template_key_names(c, fleet);
        if !missing_keys.is_empty() {
            step3 = step3.child(warning_banner(
                format!(
                    "The template names keys this account does not have: {}.",
                    missing_keys.join(", ")
                ),
                &p,
            ));
        }
        let mut key_row = row().gap(6.0).scroll_x();
        for k in &fleet.ssh_keys {
            let kid = k.id;
            let kname = k.name.clone().unwrap_or_else(|| format!("Key #{kid}"));
            let on = c.selected_keys.contains(&kid);
            key_row = key_row.child(
                choice_chip(format!("create-key-{kid}"), kname, on, false, &p)
                    .on_press(move |st: &mut AppState| emit(st, FleetMsg::ToggleCreateSshKey(kid))),
            );
        }
        step3 = step3
            .child(text("SSH Keys").font(type_::LABEL).color(p.text_muted))
            .child(hint_text("With none selected, no SSH key is deployed.", &p))
            .child(key_row);

        // IPv4 count
        let max_ips = selected_sz
            .map(|sz| sz.options.ipv4_addresses_max.max(1) as u64)
            .unwrap_or(1);
        let mut ip_row = row().gap(6.0).scroll_x();
        for count in 1..=max_ips.min(8) {
            ip_row = ip_row.child(
                choice_chip(
                    format!("create-ip-{count}"),
                    if count == 1 {
                        "1 IP (included)".to_owned()
                    } else {
                        format!("{count} IPs")
                    },
                    c.ip_count == count,
                    false,
                    &p,
                )
                .on_press(move |st: &mut AppState| emit(st, FleetMsg::SetCreateIpCount(count))),
            );
        }
        step3 = step3
            .child(text("IP Addresses").font(type_::LABEL).color(p.text_muted))
            .child(ip_row);

        // Backups retention
        let sz_like_opt = selected_sz.map(size_to_like);
        let cur_disk = c.disk_gb.unwrap_or(0);
        let daily_label = retention_option_label(
            RetentionFrequency::Daily,
            c.daily_backups,
            cur_disk,
            sz_like_opt.as_ref(),
        );
        let weekly_label = retention_option_label(
            RetentionFrequency::Weekly,
            c.weekly_backups,
            cur_disk,
            sz_like_opt.as_ref(),
        );
        let monthly_label = retention_option_label(
            RetentionFrequency::Monthly,
            c.monthly_backups,
            cur_disk,
            sz_like_opt.as_ref(),
        );
        let d_val = c.daily_backups;
        let w_val = c.weekly_backups;
        let m_val = c.monthly_backups;
        step3 = step3
            .child(
                text("Backup retention")
                    .font(type_::LABEL)
                    .color(p.text_muted),
            )
            .child(
                row()
                    .gap(8.0)
                    .center_y()
                    .child(secondary_btn("create-daily-dec", "Daily -", &p).on_press(
                        move |st: &mut AppState| {
                            emit(st, FleetMsg::SetCreateDailyBackups(d_val.saturating_sub(1)))
                        },
                    ))
                    .child(text(daily_label).font(type_::LABEL).color(p.text))
                    .child(secondary_btn("create-daily-inc", "Daily +", &p).on_press(
                        move |st: &mut AppState| {
                            emit(st, FleetMsg::SetCreateDailyBackups(d_val + 1))
                        },
                    )),
            )
            .child(
                row()
                    .gap(8.0)
                    .center_y()
                    .child(secondary_btn("create-weekly-dec", "Weekly -", &p).on_press(
                        move |st: &mut AppState| {
                            emit(
                                st,
                                FleetMsg::SetCreateWeeklyBackups(w_val.saturating_sub(1)),
                            )
                        },
                    ))
                    .child(text(weekly_label).font(type_::LABEL).color(p.text))
                    .child(secondary_btn("create-weekly-inc", "Weekly +", &p).on_press(
                        move |st: &mut AppState| {
                            emit(st, FleetMsg::SetCreateWeeklyBackups(w_val + 1))
                        },
                    )),
            )
            .child(
                row()
                    .gap(8.0)
                    .center_y()
                    .child(
                        secondary_btn("create-monthly-dec", "Monthly -", &p).on_press(
                            move |st: &mut AppState| {
                                emit(
                                    st,
                                    FleetMsg::SetCreateMonthlyBackups(m_val.saturating_sub(1)),
                                )
                            },
                        ),
                    )
                    .child(text(monthly_label).font(type_::LABEL).color(p.text))
                    .child(
                        secondary_btn("create-monthly-inc", "Monthly +", &p).on_press(
                            move |st: &mut AppState| {
                                emit(st, FleetMsg::SetCreateMonthlyBackups(m_val + 1))
                            },
                        ),
                    ),
            )
            .child(
                choice_chip(
                    "create-offsite-toggle",
                    if c.offsite_backups {
                        "☑ Offsite Backups (enabled)"
                    } else {
                        "☐ Offsite Backups (requires on-site backups)"
                    },
                    c.offsite_backups,
                    d_val + w_val + m_val == 0,
                    &p,
                )
                .on_press(|st: &mut AppState| emit(st, FleetMsg::ToggleCreateOffsiteBackups)),
            );

        // Licences (when the image offers any)
        if let Some(img_slug) = image.and_then(|i| i.slug.as_deref())
            && let Some(offered) = fleet.os_software.get(img_slug)
            && !offered.is_empty()
        {
            let mut lrow = row().gap(6.0).scroll_x();
            for item in offered {
                let sw_id = item.software.id;
                let active = c.selected_licences.get(&sw_id).copied().unwrap_or(0) > 0;
                lrow = lrow.child(
                    choice_chip(
                        format!("create-lic-{sw_id}"),
                        format!(
                            "{} (+${:.2}/mo)",
                            item.software.name, item.software.cost_per_licence_per_month
                        ),
                        active,
                        false,
                        &p,
                    )
                    .on_press(move |st: &mut AppState| {
                        emit(st, FleetMsg::ToggleCreateLicence(sw_id))
                    }),
                );
            }
            step3 = step3
                .child(text("Licences").font(type_::LABEL).color(p.text_muted))
                .child(lrow);
        }

        // Cloud-init user data
        step3 = step3.child(
            text("Cloud-init User Data")
                .font(type_::LABEL)
                .color(p.text_muted),
        );
        if image.is_some() && !accepts_ud {
            step3 = step3.child(warning_banner(
                "This image does not accept cloud-init user data.",
                &p,
            ));
        }
        step3 = step3.child(
            choice_chip(
                "create-cloudinit-toggle",
                if c.cloud_init_on {
                    "☑ Enable Cloud-init User Data"
                } else {
                    "☐ Enable Cloud-init User Data"
                },
                c.cloud_init_on,
                !accepts_ud,
                &p,
            )
            .on_press(|st: &mut AppState| emit(st, FleetMsg::ToggleCreateCloudInit)),
        );
        if c.cloud_init_on && accepts_ud {
            step3 = step3.child(multiline_input(
                "create-cloudinit-editor",
                &c.cloud_init,
                "#cloud-config\npackages:\n  - nginx",
                120.0,
                &p,
                |st: &mut AppState| &mut st.fleet_ui.create.cloud_init,
            ));
        }
    }

    // --- Live Billing breakdown ---
    let mut billing = card(&p)
        .key("create-billing-card")
        .gap(4.0)
        .fill(p.surface_alt)
        .child(text("Billing").font(type_::LABEL).color(p.text));
    match current_pricing(c, fleet) {
        Some((cost, bt)) => {
            let note_str = if bt.note.is_empty() {
                String::new()
            } else {
                format!(" {}", bt.note)
            };
            billing = billing
                .child(billing_line("Base plan", cost.plan, &p))
                .child(if cost.memory > 0.0 {
                    billing_line("Extra memory", cost.memory, &p)
                } else {
                    el()
                })
                .child(if cost.disk > 0.0 {
                    billing_line("Extra storage", cost.disk, &p)
                } else {
                    el()
                })
                .child(if cost.surcharge > 0.0 {
                    billing_line("Image surcharge", cost.surcharge, &p)
                } else {
                    el()
                })
                .child(if cost.addresses > 0.0 {
                    billing_line("Additional IPv4", cost.addresses, &p)
                } else {
                    el()
                })
                .child(if cost.backups > 0.0 {
                    billing_line("Backups", cost.backups, &p)
                } else {
                    el()
                })
                .child(if cost.offsite > 0.0 {
                    billing_line("Offsite backups", cost.offsite, &p)
                } else {
                    el()
                })
                .child(if cost.licences > 0.0 {
                    billing_line("Licences", cost.licences, &p)
                } else {
                    el()
                })
                .child(divider(p.border))
                .child(
                    row()
                        .w_full()
                        .pt(4.0)
                        .justify_between()
                        .child(text("Monthly Total").font(type_::LABEL).color(p.text))
                        .child(
                            text(format!("${:.2}{note_str}", bt.total))
                                .font(TextStyle::new(14.0, 700.0))
                                .color(p.text),
                        ),
                );
        }
        None => {
            billing = billing
                .child(
                    row()
                        .w_full()
                        .justify_between()
                        .child(text("Monthly Total").font(type_::LABEL).color(p.text_muted))
                        .child(text("—").font(TextStyle::new(14.0, 700.0)).color(p.text_muted)),
                )
                .child(warning_banner(
                    "Pricing data is unavailable for this plan right now — total cannot be estimated.",
                    &p,
                ));
        }
    }
    billing = billing.child(hint_text(
        format!(
            "BinaryLane has no minimum contract length and you may cancel your Server any time. All component figures are before tax{}.",
            if basis.is_empty() {
                ""
            } else {
                "; tax shown on total"
            }
        ),
        &p,
    ));

    step3 = step3.child(billing);

    // Retention summary hint when backups configured
    let (d, w, m, _) = c.effective_backups();
    if d + w + m > 0 {
        let mut parts = Vec::new();
        if d > 0 {
            parts.push(retention_wording(RetentionFrequency::Daily, d));
        }
        if w > 0 {
            parts.push(retention_wording(RetentionFrequency::Weekly, w));
        }
        if m > 0 {
            parts.push(retention_wording(RetentionFrequency::Monthly, m));
        }
        step3 = step3.child(hint_text(parts.join(" · "), &p));
    }

    // Error banner
    if let Some(err) = &c.error {
        step3 = step3.child(error_banner("Cannot create server", Some(err), &p));
    }

    // Save as template + Terms + Submit
    step3 =
        step3
            .child(
                choice_chip(
                    "create-agree-terms",
                    if c.agreed {
                        "☑ I agree to the Terms of Service and refund policy."
                    } else {
                        "☐ I agree to the Terms of Service and refund policy."
                    },
                    c.agreed,
                    false,
                    &p,
                )
                .on_press(|st: &mut AppState| emit(st, FleetMsg::ToggleCreateAgreed)),
            )
            .child(
                row()
                    .w_full()
                    .justify_between()
                    .center_y()
                    .child(
                        secondary_btn(
                            "create-save-template",
                            "Save this form as a template instead",
                            &p,
                        )
                        .on_press(|st: &mut AppState| emit(st, FleetMsg::SaveCreateAsTemplate)),
                    )
                    .child(
                        row()
                            .gap(8.0)
                            .child(secondary_btn("create-cancel-btn", "Cancel", &p).on_press(
                                |st: &mut AppState| emit(st, FleetMsg::CloseCreateServer),
                            ))
                            .child(primary_btn("create-submit-btn", "Add Server", &p).on_press(
                                |st: &mut AppState| emit(st, FleetMsg::SubmitCreateServer),
                            )),
                    ),
            );

    body.child(section_box(
        3,
        "Configure your server's settings",
        Some(toggle_all),
        step3,
        &p,
    ))
}

fn section_box(
    step: u8,
    title: &'static str,
    action: Option<El>,
    content: El,
    p: &ThemePalette,
) -> El {
    let mut head = row().w_full().center_y().justify_between().child(
        row()
            .gap(8.0)
            .center_y()
            .child(
                el().size(22.0, 22.0)
                    .radius(11.0)
                    .fill(p.brand_gold)
                    .center()
                    .shrink()
                    .child(
                        text(step.to_string())
                            .font(font::BADGE)
                            .color(Color::srgb_u8(33, 37, 41)),
                    ),
            )
            .child(text(title).font(TextStyle::new(13.5, 700.0)).color(p.link)),
    );
    if let Some(act) = action {
        head = head.child(act);
    }
    col()
        .w_full()
        .gap(8.0)
        .child(head)
        .child(card(p).gap(8.0).child(content))
}

fn billing_line(label: &'static str, amount: f64, p: &ThemePalette) -> El {
    row()
        .w_full()
        .justify_between()
        .child(text(label).font(type_::LABEL).color(p.text_muted))
        .child(
            text(format!("${amount:.2}"))
                .font(type_::LABEL)
                .color(p.text),
        )
}
