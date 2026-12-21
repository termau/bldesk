//! Advanced (hypervisor-level) server features, as the web panel presents them.

use std::collections::BTreeSet;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FeatureDescriptor {
    pub slug: &'static str,
    pub label: &'static str,
    pub hint: &'static str,
    pub linux_only: bool,
}

/// Customer-facing features, in the order the web panel lists them.
pub fn customer_features() -> &'static [FeatureDescriptor] {
    &[
        FeatureDescriptor {
            slug: "emulated-hyperv",
            label: "Enable HyperV extensions",
            hint: "Recommended for Windows",
            linux_only: false,
        },
        FeatureDescriptor {
            slug: "emulated-devices",
            label: "Enable Emulated devices",
            hint: "IDE HDD and Intel E1000 NIC",
            linux_only: false,
        },
        FeatureDescriptor {
            slug: "driver-disk",
            label: "Attach Windows driver CD",
            hint: "Use with System Recovery",
            linux_only: false,
        },
        FeatureDescriptor {
            slug: "cloud-init",
            label: "Enable Cloud-Init Datasource",
            hint: "Provides a datasource for the cloud-init service.",
            linux_only: true,
        },
        FeatureDescriptor {
            slug: "emulated-tpm",
            label: "Enable TPM v1.2",
            hint: "Provides an emulated TPM v1.2 device to your Cloud Server. Warning: the TPM state is not backed up",
            linux_only: false,
        },
        FeatureDescriptor {
            slug: "unset-uuid",
            label: "Disable BIOS UUID",
            hint: "Disables the unique ID used to identify the Cloud Server",
            linux_only: false,
        },
    ]
}

fn is_windows(distribution: Option<&str>) -> bool {
    distribution.is_some_and(|d| d.to_ascii_lowercase().contains("windows"))
}

/// The features to show for a server, given what the platform offers for it.
pub fn visible_features(
    available: &[String],
    distribution: Option<&str>,
) -> Vec<&'static FeatureDescriptor> {
    let offered: BTreeSet<&str> = available.iter().map(String::as_str).collect();
    let win = is_windows(distribution);
    customer_features()
        .iter()
        .filter(|f| offered.contains(f.slug) && !(f.linux_only && win))
        .collect()
}

/// Merge selected visible features with any hidden currently-enabled features so saves never wipe them.
pub fn merge_hidden_features(
    selected_visible: &[String],
    currently_enabled: &[String],
    shown: &[&FeatureDescriptor],
) -> Vec<String> {
    let shown_slugs: BTreeSet<&str> = shown.iter().map(|f| f.slug).collect();
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for f in selected_visible.iter().chain(
        currently_enabled
            .iter()
            .filter(|f| !shown_slugs.contains(f.as_str())),
    ) {
        if seen.insert(f.as_str()) {
            out.push(f.clone());
        }
    }
    out
}

/// `pc_i440fx_7point2point1` -> `pc-i440fx-7.2.1`.
pub fn format_machine_type(slug: &str) -> String {
    slug.replace('_', "-").replace("point", ".")
}
