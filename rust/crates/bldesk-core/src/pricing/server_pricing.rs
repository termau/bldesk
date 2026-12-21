//! Pricing and availability for the create-server and change-plan forms.
//!
//! Plan prices (`price_monthly`, `price_hourly`) and add-on costs from the sizes endpoint
//! are **before tax**. No monetary values, unit rates, or tax rates are hardcoded in this
//! module: all pricing inputs come from the API structs, and `billing_total` applies only
//! the account's own tax code.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DistributionSurcharges {
    pub surcharge_base_cost: Option<f64>,
    pub surcharge_per_memory_megabyte: Option<f64>,
    pub surcharge_per_memory_max_megabytes: Option<f64>,
    pub surcharge_per_vcpu: Option<f64>,
    pub surcharge_min_vcpu: Option<f64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct OffsiteBackupFrequencyCost {
    pub daily_per_gigabyte: Option<f64>,
    pub weekly_per_gigabyte: Option<f64>,
    pub monthly_per_gigabyte: Option<f64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SizeOptionsLike {
    pub memory_max: Option<u64>,
    pub memory_cost_per_additional_megabyte: Option<f64>,
    pub disk_min: Option<u64>,
    pub disk_max: Option<u64>,
    pub disk_cost_per_additional_gigabyte: Option<f64>,
    pub restricted_disk_values: Option<Vec<u64>>,
    pub ipv4_addresses_cost_per_address: Option<f64>,
    pub daily_backups: Option<u64>,
    pub weekly_backups: Option<u64>,
    pub monthly_backups: Option<u64>,
    pub backups_cost_per_backup_per_gigabyte: Option<f64>,
    pub offsite_backups_cost_per_gigabyte: Option<f64>,
    pub offsite_backup_frequency_cost: Option<OffsiteBackupFrequencyCost>,
    pub transfer_max: Option<f64>,
    pub transfer_cost_per_additional_gigabyte: Option<f64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SizeTypeLike {
    pub slug: Option<String>,
    pub name: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SizeLike {
    pub slug: String,
    pub memory: u64,
    pub disk: u64,
    pub vcpus: u64,
    pub vcpu_units: Option<String>,
    pub transfer: f64,
    pub storage_description: Option<String>,
    pub cpu_description: Option<String>,
    /// Base monthly price before tax from the sizes endpoint.
    /// `None` when missing so absent pricing data never silently becomes zero.
    pub price_monthly: Option<f64>,
    pub available: Option<bool>,
    pub regions: Option<Vec<String>>,
    pub regions_out_of_stock: Option<Vec<String>>,
    pub size_type: Option<SizeTypeLike>,
    pub options: Option<SizeOptionsLike>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ImageLike {
    pub slug: Option<String>,
    pub distribution: Option<String>,
    pub min_disk_size: Option<u64>,
    pub min_memory_megabytes: Option<u64>,
    pub regions: Option<Vec<String>>,
    pub distribution_surcharges: Option<DistributionSurcharges>,
}

/// Image surcharge for a given amount of memory and vCPU count.
pub fn image_surcharge(image: Option<&ImageLike>, memory_mb: u64, vcpus: u64) -> f64 {
    let Some(s) = image.and_then(|img| img.distribution_surcharges.as_ref()) else {
        return 0.0;
    };
    let mut total = s.surcharge_base_cost.unwrap_or(0.0);
    if let Some(per_mb) = s.surcharge_per_memory_megabyte
        && per_mb != 0.0
    {
        let cap = s
            .surcharge_per_memory_max_megabytes
            .unwrap_or(memory_mb as f64);
        total += (memory_mb as f64).min(cap) * per_mb;
    }
    if let Some(per_vcpu) = s.surcharge_per_vcpu
        && per_vcpu != 0.0
    {
        let billable = (vcpus as f64).max(s.surcharge_min_vcpu.unwrap_or(0.0));
        total += billable * per_vcpu;
    }
    total
}

/// Monthly price of a plan including any image surcharge, before tax, at the chosen memory/disk.
/// Returns `None` if `size.price_monthly` is missing (never silently becomes zero).
pub fn plan_monthly_price(
    size: &SizeLike,
    image: Option<&ImageLike>,
    memory_mb: u64,
    disk_gb: u64,
) -> Option<f64> {
    let base = size.price_monthly?;
    let o = size.options.as_ref();
    let extra_memory = memory_mb.saturating_sub(size.memory) as f64
        * o.and_then(|x| x.memory_cost_per_additional_megabyte)
            .unwrap_or(0.0);
    let extra_disk = disk_gb.saturating_sub(size.disk) as f64
        * o.and_then(|x| x.disk_cost_per_additional_gigabyte)
            .unwrap_or(0.0);
    Some(base + extra_memory + extra_disk + image_surcharge(image, memory_mb, size.vcpus))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PlanBlockKind {
    Retired,
    Region,
    Stock,
    Memory,
    Disk,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanBlock {
    pub kind: PlanBlockKind,
    pub message: String,
}

/// Why a plan can't be used right now, or `None` when it can.
pub fn plan_unavailable_reason(
    size: &SizeLike,
    region: &str,
    image: Option<&ImageLike>,
) -> Option<PlanBlock> {
    if size.available == Some(false) {
        return Some(PlanBlock {
            kind: PlanBlockKind::Retired,
            message: "This plan is no longer offered.".to_string(),
        });
    }
    if let Some(regions) = &size.regions
        && !regions.iter().any(|r| r == region)
    {
        return Some(PlanBlock {
            kind: PlanBlockKind::Region,
            message: "Not offered in this region.".to_string(),
        });
    }
    if let Some(oos) = &size.regions_out_of_stock
        && oos.iter().any(|r| r == region)
    {
        return Some(PlanBlock {
            kind: PlanBlockKind::Stock,
            message: "Out of stock in this region.".to_string(),
        });
    }
    if let Some(min_mem) = image.and_then(|i| i.min_memory_megabytes)
        && min_mem > 0
        && size.memory < min_mem
    {
        let dist = image
            .and_then(|i| i.distribution.as_deref())
            .filter(|s| !s.is_empty())
            .unwrap_or("This image");
        return Some(PlanBlock {
            kind: PlanBlockKind::Memory,
            message: format!(
                "{dist} needs at least {} GB memory.",
                min_mem as f64 / 1024.0
            ),
        });
    }
    let disk_cap = size
        .options
        .as_ref()
        .and_then(|o| o.disk_max)
        .unwrap_or(size.disk);
    if let Some(min_disk) = image.and_then(|i| i.min_disk_size)
        && min_disk > 0
        && disk_cap < min_disk
    {
        let dist = image
            .and_then(|i| i.distribution.as_deref())
            .filter(|s| !s.is_empty())
            .unwrap_or("This image");
        return Some(PlanBlock {
            kind: PlanBlockKind::Disk,
            message: format!("{dist} needs at least {min_disk} GB storage."),
        });
    }
    None
}

/// True when a plan is too small for the image at all.
pub fn below_image_minimum(size: &SizeLike, image: Option<&ImageLike>) -> bool {
    if let Some(min_mem) = image.and_then(|i| i.min_memory_megabytes)
        && min_mem > 0
        && size.memory < min_mem
    {
        return true;
    }
    let disk_cap = size
        .options
        .as_ref()
        .and_then(|o| o.disk_max)
        .unwrap_or(size.disk);
    if let Some(min_disk) = image.and_then(|i| i.min_disk_size)
        && min_disk > 0
        && disk_cap < min_disk
    {
        return true;
    }
    false
}

/// True when a block is about capacity rather than the chosen image.
pub fn is_capacity_block(b: &PlanBlock) -> bool {
    matches!(
        b.kind,
        PlanBlockKind::Stock | PlanBlockKind::Region | PlanBlockKind::Retired
    )
}

/// Selectable memory steps for a plan, doubling from included memory to cap.
pub fn memory_choices(size: &SizeLike, keep: Option<u64>) -> Vec<u64> {
    let max = size
        .options
        .as_ref()
        .and_then(|o| o.memory_max)
        .unwrap_or(size.memory);
    let mut out = BTreeSet::new();
    let mut m = size.memory;
    if m > 0 {
        while m <= max {
            out.insert(m);
            match m.checked_mul(2) {
                Some(next) if next > m => m = next,
                _ => break,
            }
        }
    }
    out.insert(max);
    if let Some(k) = keep
        && k > 0
    {
        out.insert(k);
    }
    out.into_iter().collect()
}

fn disk_steps(max: u64) -> Vec<u64> {
    let mut out = Vec::new();
    let mut d = 5u64;
    while d <= max {
        out.push(d);
        d += if d < 60 {
            5
        } else if d < 200 {
            10
        } else {
            100
        };
    }
    out
}

/// A plan's default storage: the amount it includes.
pub fn default_disk(size: &SizeLike) -> u64 {
    size.disk
}

/// The smallest storage a plan can have with this image.
pub fn disk_floor(size: &SizeLike, image: Option<&ImageLike>) -> u64 {
    let plan_min = size
        .options
        .as_ref()
        .and_then(|o| o.disk_min)
        .unwrap_or(size.disk);
    let img_min = image.and_then(|i| i.min_disk_size).unwrap_or(0);
    plan_min.max(img_min)
}

/// Selectable storage sizes for a plan and image.
pub fn disk_choices(size: &SizeLike, image: Option<&ImageLike>, keep: Option<u64>) -> Vec<u64> {
    let o = size.options.as_ref();
    let extra = keep.unwrap_or_else(|| default_disk(size));
    if let Some(restricted) = o
        .and_then(|x| x.restricted_disk_values.as_ref())
        .filter(|v| !v.is_empty())
    {
        let mut set: BTreeSet<u64> = restricted.iter().copied().collect();
        if extra > 0 {
            set.insert(extra);
        }
        return set.into_iter().collect();
    }
    let min = disk_floor(size, image);
    let max = o.and_then(|x| x.disk_max).unwrap_or(size.disk);
    let mut set: BTreeSet<u64> = disk_steps(max).into_iter().filter(|&d| d >= min).collect();
    if max >= min {
        set.insert(max);
    }
    if extra > 0 && extra <= max {
        set.insert(extra);
    }
    set.into_iter().collect()
}

/// Every monthly component of a configured server, before tax.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConfiguredCost {
    pub plan: f64,
    pub memory: f64,
    pub disk: f64,
    pub surcharge: f64,
    pub addresses: f64,
    pub backups: f64,
    pub offsite: f64,
    pub transfer: f64,
    pub licences: f64,
    pub total: f64,
}

#[derive(Debug, Clone)]
pub struct ConfiguredCostInput<'a> {
    pub size: &'a SizeLike,
    pub image: Option<&'a ImageLike>,
    pub memory_mb: u64,
    pub disk_gb: u64,
    pub ip_count: u64,
    pub daily_backups: u64,
    pub weekly_backups: u64,
    pub monthly_backups: u64,
    pub offsite_backups: bool,
    /// Total monthly transfer in TB. Defaults to the plan's included allowance.
    pub transfer_tb: Option<f64>,
    /// Monthly cost of the selected licences before tax, if any.
    pub licences_monthly: f64,
}

/// Compute monthly component breakdown before tax.
/// Returns `None` if `size.price_monthly` is missing so absent data never silently becomes zero.
pub fn configured_cost(i: &ConfiguredCostInput<'_>) -> Option<ConfiguredCost> {
    let plan = i.size.price_monthly?;
    let o = i.size.options.as_ref();
    let memory = i.memory_mb.saturating_sub(i.size.memory) as f64
        * o.and_then(|x| x.memory_cost_per_additional_megabyte)
            .unwrap_or(0.0);
    let disk = i.disk_gb.saturating_sub(i.size.disk) as f64
        * o.and_then(|x| x.disk_cost_per_additional_gigabyte)
            .unwrap_or(0.0);
    let surcharge = image_surcharge(i.image, i.memory_mb, i.size.vcpus);
    let addresses = i.ip_count.saturating_sub(1) as f64
        * o.and_then(|x| x.ipv4_addresses_cost_per_address)
            .unwrap_or(0.0);

    // On-site backups charge only beyond what the plan includes.
    let chargeable = i
        .daily_backups
        .saturating_sub(o.and_then(|x| x.daily_backups).unwrap_or(0))
        + i.weekly_backups
            .saturating_sub(o.and_then(|x| x.weekly_backups).unwrap_or(0))
        + i.monthly_backups
            .saturating_sub(o.and_then(|x| x.monthly_backups).unwrap_or(0));
    let backups = chargeable as f64
        * i.disk_gb as f64
        * o.and_then(|x| x.backups_cost_per_backup_per_gigabyte)
            .unwrap_or(0.0);

    // Off-site backups multiply raw selected count (matching mPanel) plus first enabled frequency surcharge.
    let selected_backups = i.daily_backups + i.weekly_backups + i.monthly_backups;
    let offsite = if i.offsite_backups && selected_backups > 0 {
        let f = o.and_then(|x| x.offsite_backup_frequency_cost.as_ref());
        let frequency_rate = if i.daily_backups > 0 {
            f.and_then(|x| x.daily_per_gigabyte).unwrap_or(0.0)
        } else if i.weekly_backups > 0 {
            f.and_then(|x| x.weekly_per_gigabyte).unwrap_or(0.0)
        } else {
            f.and_then(|x| x.monthly_per_gigabyte).unwrap_or(0.0)
        };
        selected_backups as f64
            * i.disk_gb as f64
            * o.and_then(|x| x.offsite_backups_cost_per_gigabyte)
                .unwrap_or(0.0)
            + frequency_rate * i.disk_gb as f64
    } else {
        0.0
    };

    let transfer_tb = i.transfer_tb.unwrap_or(i.size.transfer);
    let transfer = (transfer_tb - i.size.transfer).max(0.0)
        * 1000.0
        * o.and_then(|x| x.transfer_cost_per_additional_gigabyte)
            .unwrap_or(0.0);

    let licences = i.licences_monthly;
    let total =
        plan + memory + disk + surcharge + addresses + backups + offsite + transfer + licences;

    Some(ConfiguredCost {
        plan,
        memory,
        disk,
        surcharge,
        addresses,
        backups,
        offsite,
        transfer,
        licences,
        total,
    })
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SelectedSizeOptionsLike {
    pub ipv4_addresses: Option<u64>,
    pub daily_backups: Option<u64>,
    pub weekly_backups: Option<u64>,
    pub monthly_backups: Option<u64>,
    pub offsite_backups: Option<bool>,
    pub transfer: Option<f64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct BilledNetworkV4 {
    #[serde(rename = "type")]
    pub network_type: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct BilledServer {
    pub size: Option<SizeLike>,
    pub image: Option<ImageLike>,
    pub memory: Option<u64>,
    pub disk: Option<u64>,
    pub selected_size_options: Option<SelectedSizeOptionsLike>,
    pub public_v4_count: Option<u64>,
}

/// What a server bills each month, before tax, from what it is set up with now.
/// `None` when the server has no plan (or its plan has no price).
pub fn current_monthly_cost(
    server: &BilledServer,
    licences_monthly: f64,
) -> Option<ConfiguredCost> {
    let size = server.size.as_ref()?;
    let current = server.selected_size_options.as_ref();
    let public_ips = server.public_v4_count.unwrap_or(0);
    let ip_count = current.and_then(|c| c.ipv4_addresses).unwrap_or(public_ips);
    configured_cost(&ConfiguredCostInput {
        size,
        image: server.image.as_ref(),
        memory_mb: server.memory.unwrap_or(0),
        disk_gb: server.disk.unwrap_or(0),
        ip_count: if ip_count == 0 { 1 } else { ip_count },
        daily_backups: current.and_then(|c| c.daily_backups).unwrap_or(0),
        weekly_backups: current.and_then(|c| c.weekly_backups).unwrap_or(0),
        monthly_backups: current.and_then(|c| c.monthly_backups).unwrap_or(0),
        offsite_backups: current.and_then(|c| c.offsite_backups).unwrap_or(false),
        transfer_tb: current.and_then(|c| c.transfer).or(Some(size.transfer)),
        licences_monthly,
    })
}

/// The transfer allowance to send with a resize.
pub fn transfer_for_resize(
    target_size: &SizeLike,
    current_transfer_tb: Option<f64>,
    size_changed: bool,
) -> f64 {
    if size_changed {
        return target_size.transfer;
    }
    let max = target_size
        .options
        .as_ref()
        .and_then(|o| o.transfer_max)
        .unwrap_or(target_size.transfer);
    let wanted = current_transfer_tb.unwrap_or(target_size.transfer);
    wanted.max(target_size.transfer).min(max)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetentionFrequency {
    Daily,
    Weekly,
    Monthly,
}

impl RetentionFrequency {
    pub fn as_str(self) -> &'static str {
        match self {
            RetentionFrequency::Daily => "daily",
            RetentionFrequency::Weekly => "weekly",
            RetentionFrequency::Monthly => "monthly",
        }
    }

    fn unit(self) -> &'static str {
        match self {
            RetentionFrequency::Daily => "day",
            RetentionFrequency::Weekly => "week",
            RetentionFrequency::Monthly => "month",
        }
    }
}

/// "Take daily backups, stored for 2 days".
pub fn retention_wording(frequency: RetentionFrequency, count: u64) -> String {
    let unit = frequency.unit();
    let plural = if count == 1 { "" } else { "s" };
    format!(
        "Take {} backups, stored for {count} {unit}{plural}",
        frequency.as_str()
    )
}

/// Backup retention choice label matching the web panel.
/// Returns `None` if `size` is missing or does not provide the backup rate when `count > included`.
pub fn retention_option_label(
    frequency: RetentionFrequency,
    count: u64,
    disk_gb: u64,
    size: Option<&SizeLike>,
) -> String {
    if count == 0 {
        return format!("Do not take a {} backup", frequency.as_str());
    }
    let o = size.and_then(|s| s.options.as_ref());
    let included = match frequency {
        RetentionFrequency::Daily => o.and_then(|x| x.daily_backups),
        RetentionFrequency::Weekly => o.and_then(|x| x.weekly_backups),
        RetentionFrequency::Monthly => o.and_then(|x| x.monthly_backups),
    }
    .unwrap_or(0);
    let chargeable = count.saturating_sub(included);
    if chargeable == 0 {
        return format!("{} (+$0.00 per month)", retention_wording(frequency, count));
    }
    match o.and_then(|x| x.backups_cost_per_backup_per_gigabyte) {
        Some(rate) => {
            let cost = chargeable as f64 * disk_gb as f64 * rate;
            format!(
                "{} (+${cost:.2} per month)",
                retention_wording(frequency, count)
            )
        }
        None => format!("{} (before tax)", retention_wording(frequency, count)),
    }
}

/// The account's tax code (`Account.tax_code`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TaxCodeLike {
    pub name: Option<String>,
    #[serde(rename = "type")]
    pub tax_type: Option<String>,
    pub fixed_percent: Option<f64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BillingTotal {
    pub total: f64,
    pub tax: Option<f64>,
    pub note: String,
}

/// Monthly total from amount before tax and the account's own tax code. Never assumes a tax rate.
pub fn billing_total(monthly_before_tax: f64, tax_code: Option<&TaxCodeLike>) -> BillingTotal {
    let Some(tc) = tax_code else {
        return BillingTotal {
            total: monthly_before_tax,
            tax: None,
            note: "before tax".to_string(),
        };
    };
    if tc.tax_type.as_deref() == Some("none") {
        return BillingTotal {
            total: monthly_before_tax,
            tax: Some(0.0),
            note: String::new(),
        };
    }
    if tc.tax_type.as_deref() == Some("scalar")
        && let Some(percent) = tc.fixed_percent
        && percent.is_finite()
        && percent >= 0.0
    {
        let tax = monthly_before_tax * (percent / 100.0);
        let name = tc
            .name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("tax");
        return BillingTotal {
            total: monthly_before_tax + tax,
            tax: Some(tax),
            note: format!("(incl. ${tax:.2} {name})"),
        };
    }
    BillingTotal {
        total: monthly_before_tax,
        tax: None,
        note: "before tax".to_string(),
    }
}

/// `"incl. GST"` when the account's tax is added, `""` when none, `"before tax"` when unknown.
pub fn tax_basis(tax_code: Option<&TaxCodeLike>) -> String {
    let bt = billing_total(1.0, tax_code);
    match bt.tax {
        None => "before tax".to_string(),
        Some(0.0) => String::new(),
        Some(_) => {
            let name = tax_code
                .and_then(|tc| tc.name.as_deref())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("tax");
            format!("incl. {name}")
        }
    }
}

/// Order image versions newest first, with base releases ahead of licensed variants.
pub fn compare_version_names(a: &str, b: &str) -> std::cmp::Ordering {
    let version_of = |s: &str| -> Vec<u64> {
        let bytes = s.as_bytes();
        let Some(start) = bytes.iter().position(|c| c.is_ascii_digit()) else {
            return Vec::new();
        };
        let mut end = start;
        while end < bytes.len() {
            if bytes[end].is_ascii_digit()
                || (bytes[end] == b'.' && end + 1 < bytes.len() && bytes[end + 1].is_ascii_digit())
            {
                end += 1;
            } else {
                break;
            }
        }
        s[start..end]
            .split('.')
            .filter_map(|p| p.parse::<u64>().ok())
            .collect()
    };

    let va = version_of(a);
    let vb = version_of(b);
    for i in 0..va.len().max(vb.len()) {
        let da = va.get(i).copied().unwrap_or(0);
        let db = vb.get(i).copied().unwrap_or(0);
        if db != da {
            return db.cmp(&da);
        }
    }
    let lts = |s: &str| {
        if s.to_ascii_lowercase().contains("lts") {
            0
        } else {
            1
        }
    };
    let lo = lts(a).cmp(&lts(b));
    if lo != std::cmp::Ordering::Equal {
        return lo;
    }
    let variant = |s: &str| if s.contains('+') { 1 } else { 0 };
    let vo = variant(a).cmp(&variant(b));
    if vo != std::cmp::Ordering::Equal {
        return vo;
    }
    a.cmp(b)
}
