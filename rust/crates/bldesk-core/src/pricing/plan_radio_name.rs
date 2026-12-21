//! The accessible name of a plan's radio in the Create Server and Change Plan tables.

/// Built from the same figures the row shows, including chosen memory and disk.
pub fn plan_radio_name(
    vcpus: u64,
    vcpu_units: Option<&str>,
    transfer_tb: f64,
    memory_mb: u64,
    disk_gb: u64,
    monthly: Option<f64>,
) -> String {
    let unit = vcpu_units.filter(|s| !s.is_empty()).unwrap_or("VCPU");
    let plural = if vcpus == 1 { "" } else { "s" };
    let cpus = format!("{vcpus} {unit}{plural}");
    let mem_gb = memory_mb as f64 / 1024.0;
    let transfer_gb = transfer_tb * 1000.0;
    let mut parts = vec![
        cpus,
        format!("{mem_gb} GB memory"),
        format!("{disk_gb} GB storage"),
        format!("{transfer_gb} GB transfer"),
    ];
    if let Some(m) = monthly {
        parts.push(format!("${m:.2} a month"));
    }
    parts.join(", ")
}
