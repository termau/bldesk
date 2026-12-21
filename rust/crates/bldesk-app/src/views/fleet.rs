//! Compute Fleet, Fleet Heatmap, Create Server Modal, and Templates views (owned by `@app-fleet`).
//!
//! Exports `FleetState`, `FleetMsg`, pure `update()`, and view builders wired by `@app-shell`:
//! - `view_servers(s, cx)`
//! - `view_heatmap(s, cx)`
//! - `view_templates(s, cx)`
//! - `view_create_server_body(s, cx)` (rendered inside `@app-shell`'s shared `Modal` shell)
//! - `view_create_server_modal(s, cx)` (framed wrapper for standalone preview & headless tests)

pub mod create_server;
pub mod heatmap;
pub mod server_list;
pub mod templates;

use std::time::{SystemTime, UNIX_EPOCH};

use bldesk_core::api::schema::{Account, Image, NetworkType, Server, Size, TaxCodeType};
use bldesk_core::fleet::{StatusTone, effective_status, infer_from_sample};
use bldesk_core::pricing::{
    DistributionSurcharges, ImageLike, OffsiteBackupFrequencyCost, SizeLike, SizeOptionsLike,
    SizeTypeLike, TaxCodeLike,
};
use bldesk_core::templates::{CreateServerPrefill, ServerTemplate};
use rune::tok::{radius, type_};
use rune::{Color, El, ScrollSpec, TextEdit, TextStyle, col, el, row, text, text_input};

use crate::state::{AppIntent, AppState, FleetData, ServerTab};
use crate::theme::ThemePalette;

pub use create_server::{
    CreateServerState, SimpleBackupsChoice, build_create_request, review_create_server,
    view_body as view_create_server_body, view_modal_frame as view_create_server_modal,
};
pub use heatmap::{HeatmapState, view as view_heatmap};
pub use server_list::{
    ContextMenuAnchor, ServerListState, ServersViewMode, TagEditorState, view as view_servers,
};
pub use templates::{
    ApplyTemplateState, TemplateEditorMode, TemplateEditorState, TemplatesState,
    view as view_templates,
};

/// Top-level sub-state owned by `@app-fleet` inside `AppState::fleet_ui`.
#[derive(Default)]
pub struct FleetState {
    pub list: ServerListState,
    pub heatmap: HeatmapState,
    pub create: CreateServerState,
    pub templates: TemplatesState,
    /// Intents emitted by in-tree Rune button/menu handlers waiting to be drained by `shell.rs`.
    pub pending_intents: Vec<AppIntent>,
}

impl FleetState {
    /// Drains all queued `AppIntent` values emitted by UI handlers in this slice.
    pub fn take_intents(&mut self) -> Vec<AppIntent> {
        std::mem::take(&mut self.pending_intents)
    }

    /// Returns `true` when the Create Server modal is open.
    pub fn is_create_open(&self) -> bool {
        self.create.is_open
    }
}

/// Messages handled purely by `update(state, msg) -> Vec<AppIntent>`.
#[derive(Clone, Debug)]
#[allow(clippy::large_enum_variant)]
pub enum FleetMsg {
    // --- ServerList ---
    SetSearch(String),
    SetRegionFilter(String),
    SetStatusFilter(String),
    ToggleTagFilterOpen,
    CloseTagFilter,
    ToggleTagFilterValue(String),
    ClearTagFilter,
    SetTagFilterAll(bool),
    SetViewMode(ServersViewMode),
    OpenContextMenu {
        server_id: i64,
        x: f32,
        y: f32,
    },
    CloseContextMenu,
    OpenTagEditor {
        server_id: i64,
        tag: Option<String>,
    },
    CloseTagEditor,
    SubmitAddTag,
    SubmitRenameTag,
    RequestRemoveTag {
        server_id: i64,
        tag: String,
    },
    RequestPowerAction {
        server_id: i64,
        action_type: &'static str,
    },
    RequestBackup {
        server_id: i64,
    },
    OpenServer {
        server_id: i64,
        tab: ServerTab,
    },
    OpenSsh(i64),
    OpenConsole(i64),
    CopyIp(String),
    CopyDeepLink {
        server_id: i64,
        console: bool,
    },
    OpenTemplates,

    // --- Heatmap ---
    SortHeatmap(bldesk_core::fleet::HeatmapSort),
    ToggleAlertPopup(i64),
    CloseAlertPopup,
    RefreshHeatmap,

    // --- Create Server ---
    OpenCreateServer(Option<ServerTemplate>),
    CloseCreateServer,
    SetCreateRegion(String),
    SetCreateDistro(String),
    SetCreateImage(String),
    SetCreatePlanType(String),
    SetCreateSize(String),
    SetCreateMemory(u64),
    SetCreateDisk(u64),
    ToggleCreateShowAll,
    SetCreateSimpleBackups(SimpleBackupsChoice),
    SetCreateVpc(Option<i64>),
    ToggleCreateSshKey(i64),
    SetCreateIpCount(u64),
    SetCreateDailyBackups(u64),
    SetCreateWeeklyBackups(u64),
    SetCreateMonthlyBackups(u64),
    ToggleCreateOffsiteBackups,
    ToggleCreateCloudInit,
    ToggleCreateLicence(i64),
    ToggleCreateAgreed,
    SaveCreateAsTemplate,
    SubmitCreateServer,

    // --- Templates ---
    SelectTemplate(String),
    SetTemplateSearch(String),
    ClearTemplateBanner,
    NewTemplate,
    EditTemplate(String),
    DuplicateTemplate(String),
    DeleteTemplate(String),
    ExportTemplate(String),
    ExportAllTemplates,
    ToggleImportPaste,
    SubmitImportPaste,
    ToggleCapturePicker,
    CaptureFromServer(i64),
    OpenApplyTemplate(String),
    CloseApplyTemplate,
    SubmitApplyTemplate,
    ToggleEditorYamlMode,
    CloseTemplateEditor,
    SaveTemplateEditor,
    AddEditorRule,
    RemoveEditorRule(usize),
    DeclareUndeclaredVars,
    DismissTemplateJob(String),
    RefreshTemplates,
}

/// Pure update entry point returning `AppIntent` values for `@app-shell`.
pub fn update(state: &mut AppState, msg: FleetMsg) -> Vec<AppIntent> {
    let mut intents = Vec::new();
    match msg {
        FleetMsg::SetSearch(_)
        | FleetMsg::SetRegionFilter(_)
        | FleetMsg::SetStatusFilter(_)
        | FleetMsg::ToggleTagFilterOpen
        | FleetMsg::CloseTagFilter
        | FleetMsg::ToggleTagFilterValue(_)
        | FleetMsg::ClearTagFilter
        | FleetMsg::SetTagFilterAll(_)
        | FleetMsg::SetViewMode(_)
        | FleetMsg::OpenContextMenu { .. }
        | FleetMsg::CloseContextMenu
        | FleetMsg::OpenTagEditor { .. }
        | FleetMsg::CloseTagEditor
        | FleetMsg::SubmitAddTag
        | FleetMsg::SubmitRenameTag
        | FleetMsg::RequestRemoveTag { .. }
        | FleetMsg::RequestPowerAction { .. }
        | FleetMsg::RequestBackup { .. }
        | FleetMsg::OpenServer { .. }
        | FleetMsg::OpenSsh(_)
        | FleetMsg::OpenConsole(_)
        | FleetMsg::CopyIp(_)
        | FleetMsg::CopyDeepLink { .. }
        | FleetMsg::OpenTemplates => {
            server_list::handle_msg(state, msg, &mut intents);
        }
        FleetMsg::SortHeatmap(_)
        | FleetMsg::ToggleAlertPopup(_)
        | FleetMsg::CloseAlertPopup
        | FleetMsg::RefreshHeatmap => {
            heatmap::handle_msg(state, msg, &mut intents);
        }
        FleetMsg::OpenCreateServer(_)
        | FleetMsg::CloseCreateServer
        | FleetMsg::SetCreateRegion(_)
        | FleetMsg::SetCreateDistro(_)
        | FleetMsg::SetCreateImage(_)
        | FleetMsg::SetCreatePlanType(_)
        | FleetMsg::SetCreateSize(_)
        | FleetMsg::SetCreateMemory(_)
        | FleetMsg::SetCreateDisk(_)
        | FleetMsg::ToggleCreateShowAll
        | FleetMsg::SetCreateSimpleBackups(_)
        | FleetMsg::SetCreateVpc(_)
        | FleetMsg::ToggleCreateSshKey(_)
        | FleetMsg::SetCreateIpCount(_)
        | FleetMsg::SetCreateDailyBackups(_)
        | FleetMsg::SetCreateWeeklyBackups(_)
        | FleetMsg::SetCreateMonthlyBackups(_)
        | FleetMsg::ToggleCreateOffsiteBackups
        | FleetMsg::ToggleCreateCloudInit
        | FleetMsg::ToggleCreateLicence(_)
        | FleetMsg::ToggleCreateAgreed
        | FleetMsg::SaveCreateAsTemplate
        | FleetMsg::SubmitCreateServer => {
            create_server::handle_msg(state, msg, &mut intents);
        }
        FleetMsg::SelectTemplate(_)
        | FleetMsg::SetTemplateSearch(_)
        | FleetMsg::ClearTemplateBanner
        | FleetMsg::NewTemplate
        | FleetMsg::EditTemplate(_)
        | FleetMsg::DuplicateTemplate(_)
        | FleetMsg::DeleteTemplate(_)
        | FleetMsg::ExportTemplate(_)
        | FleetMsg::ExportAllTemplates
        | FleetMsg::ToggleImportPaste
        | FleetMsg::SubmitImportPaste
        | FleetMsg::ToggleCapturePicker
        | FleetMsg::CaptureFromServer(_)
        | FleetMsg::OpenApplyTemplate(_)
        | FleetMsg::CloseApplyTemplate
        | FleetMsg::SubmitApplyTemplate
        | FleetMsg::ToggleEditorYamlMode
        | FleetMsg::CloseTemplateEditor
        | FleetMsg::SaveTemplateEditor
        | FleetMsg::AddEditorRule
        | FleetMsg::RemoveEditorRule(_)
        | FleetMsg::DeclareUndeclaredVars
        | FleetMsg::DismissTemplateJob(_)
        | FleetMsg::RefreshTemplates => {
            templates::handle_msg(state, msg, &mut intents);
        }
    }
    intents
}

/// Dispatches a `FleetMsg` from an in-tree Rune callback and queues any emitted `AppIntent`s
/// on `state.fleet_ui.pending_intents` (while immediately applying local-safe UI intents).
pub(crate) fn emit(state: &mut AppState, msg: FleetMsg) {
    let intents = update(state, msg);
    for intent in intents {
        match &intent {
            AppIntent::Navigate(section) => {
                state.nav.section = *section;
            }
            AppIntent::OpenServer(id, tab) => {
                state.nav.selected_server_id = Some(*id);
                state.nav.server_tab = *tab;
            }
            AppIntent::OpenCreateServer(tmpl) => {
                open_create_server(state, tmpl.clone());
            }
            AppIntent::StatusToast(msg) => {
                state.toast = Some(msg.clone());
            }
            _ => {}
        }
        state.fleet_ui.pending_intents.push(intent);
    }
}

/// Opens the Create Server modal, optionally pre-filled from a `ServerTemplate`.
pub fn open_create_server(state: &mut AppState, template: Option<ServerTemplate>) {
    let prefill = template.as_ref().map(|t| CreateServerPrefill {
        hostname: String::new(),
        region: t.spec.region.clone(),
        size_slug: t.spec.size.clone(),
        image_slug: t.spec.image.clone(),
        options: t.spec.options.clone(),
        vpc_name: t.spec.vpc.clone(),
        ssh_key_names: t.spec.ssh_keys.clone(),
        firewall_rules: t.spec.firewall_rules.clone().unwrap_or_default(),
        tags: t.spec.tags.clone().unwrap_or_default(),
        cloud_init: t.spec.cloud_init.clone(),
    });
    state
        .fleet_ui
        .create
        .open(&state.fleet, prefill.as_ref(), template);
}

/// Opens the Create Server modal with an already-rendered `CreateServerPrefill` (e.g. from Templates Apply).
pub fn open_create_server_prefill(
    state: &mut AppState,
    prefill: &CreateServerPrefill,
    template: Option<ServerTemplate>,
) {
    state
        .fleet_ui
        .create
        .open(&state.fleet, Some(prefill), template);
}

// ---------------------------------------------------------------------------
// Shared Fleet helpers
// ---------------------------------------------------------------------------

pub(crate) fn current_unix_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
pub(crate) fn current_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Reference timestamp (ms) for evaluating cached sample-set freshness.
/// When data came from an API fetch (`last_refresh_unix`), compare each sample's
/// `period.end` against the time that fetch happened rather than an unboundedly
/// later wall clock so an idle window never falsely infers running servers as `Stopped`.
pub(crate) fn sample_reference_ms(fleet: &FleetData, now_ms: i64) -> i64 {
    fleet
        .last_refresh_unix
        .map(|ts| (ts as i64).saturating_mul(1000).min(now_ms))
        .unwrap_or(now_ms)
}

/// Effective server status string combining API status with inferred sample freshness.
pub(crate) fn server_effective_status<'a>(
    server: &'a Server,
    fleet: &FleetData,
    now_ms: i64,
) -> &'a str {
    let ref_ms = sample_reference_ms(fleet, now_ms);
    let inferred = fleet
        .latest_sample_sets
        .get(&server.id)
        .map(|ss| infer_from_sample(Some(ss.period.end.as_str()), ref_ms));
    let api_status = server.status.as_str();
    match effective_status(api_status, inferred) {
        "active" => "active",
        "off" => "off",
        "new" => "new",
        "archive" => "archive",
        _ => api_status,
    }
}

pub(crate) fn status_colors(tone: StatusTone, p: &ThemePalette) -> (Color, Color) {
    match tone {
        StatusTone::Running => (p.success, p.success_soft),
        StatusTone::Building => (p.warning, p.warning_soft),
        StatusTone::Archived => (p.danger, p.danger_soft),
        StatusTone::Stopped => (p.text_muted, p.surface_alt),
        StatusTone::Unknown => (p.text_dim, p.surface_alt),
    }
}

pub(crate) fn public_ipv4s(server: &Server) -> Vec<&str> {
    server
        .networks
        .v4
        .iter()
        .filter(|n| n.r#type == NetworkType::Public)
        .map(|n| n.ip_address.as_str())
        .collect()
}

pub(crate) fn private_ipv4s(server: &Server) -> Vec<&str> {
    server
        .networks
        .v4
        .iter()
        .filter(|n| n.r#type == NetworkType::Private)
        .map(|n| n.ip_address.as_str())
        .collect()
}

pub(crate) fn primary_ipv4(server: &Server) -> Option<&str> {
    public_ipv4s(server).into_iter().next()
}

pub(crate) fn vpc_name(fleet: &FleetData, vpc_id: i64) -> Option<&str> {
    fleet
        .vpcs
        .iter()
        .find(|v| v.id == vpc_id)
        .map(|v| v.name.as_str())
}

pub(crate) fn image_display_name(image: &Image) -> String {
    image
        .full_name
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| (!image.name.trim().is_empty()).then_some(image.name.as_str()))
        .or(image.slug.as_deref())
        .unwrap_or("Linux")
        .to_owned()
}

pub(crate) fn size_to_like(size: &Size) -> SizeLike {
    let opts = &size.options;
    let price_monthly =
        (size.price_monthly.is_finite() && size.price_monthly > 0.0).then_some(size.price_monthly);
    SizeLike {
        slug: size.slug.clone(),
        memory: size.memory.max(0) as u64,
        disk: size.disk.max(0) as u64,
        vcpus: size.vcpus.max(0) as u64,
        vcpu_units: (!size.vcpu_units.trim().is_empty()).then(|| size.vcpu_units.clone()),
        transfer: size.transfer,
        storage_description: size.storage_description.clone(),
        cpu_description: size.cpu_description.clone(),
        price_monthly,
        available: Some(size.available),
        regions: Some(size.regions.clone()),
        regions_out_of_stock: size.regions_out_of_stock.clone(),
        size_type: Some(SizeTypeLike {
            slug: (!size.size_type.slug.is_empty()).then(|| size.size_type.slug.clone()),
            name: (!size.size_type.name.is_empty()).then(|| size.size_type.name.clone()),
        }),
        options: Some(SizeOptionsLike {
            memory_max: (opts.memory_max > 0).then_some(opts.memory_max as u64),
            memory_cost_per_additional_megabyte: Some(opts.memory_cost_per_additional_megabyte),
            disk_min: (opts.disk_min > 0).then_some(opts.disk_min as u64),
            disk_max: (opts.disk_max > 0).then_some(opts.disk_max as u64),
            disk_cost_per_additional_gigabyte: Some(opts.disk_cost_per_additional_gigabyte),
            restricted_disk_values: opts
                .restricted_disk_values
                .as_ref()
                .map(|vals| vals.iter().filter(|&&v| v > 0).map(|&v| v as u64).collect()),
            ipv4_addresses_cost_per_address: Some(opts.ipv4_addresses_cost_per_address),
            daily_backups: Some(opts.daily_backups.max(0) as u64),
            weekly_backups: Some(opts.weekly_backups.max(0) as u64),
            monthly_backups: Some(opts.monthly_backups.max(0) as u64),
            backups_cost_per_backup_per_gigabyte: Some(opts.backups_cost_per_backup_per_gigabyte),
            offsite_backups_cost_per_gigabyte: Some(opts.offsite_backups_cost_per_gigabyte),
            offsite_backup_frequency_cost: Some(OffsiteBackupFrequencyCost {
                daily_per_gigabyte: Some(opts.offsite_backup_frequency_cost.daily_per_gigabyte),
                weekly_per_gigabyte: Some(opts.offsite_backup_frequency_cost.weekly_per_gigabyte),
                monthly_per_gigabyte: Some(opts.offsite_backup_frequency_cost.monthly_per_gigabyte),
            }),
            transfer_max: Some(opts.transfer_max),
            transfer_cost_per_additional_gigabyte: Some(opts.transfer_cost_per_additional_gigabyte),
        }),
    }
}

pub(crate) fn image_to_like(image: &Image) -> ImageLike {
    ImageLike {
        slug: image.slug.clone(),
        distribution: image.distribution.clone(),
        min_disk_size: (image.min_disk_size > 0).then_some(image.min_disk_size as u64),
        min_memory_megabytes: image
            .min_memory_megabytes
            .filter(|&v| v > 0)
            .map(|v| v as u64),
        regions: Some(image.regions.clone()),
        distribution_surcharges: image.distribution_surcharges.as_ref().map(|s| {
            DistributionSurcharges {
                surcharge_base_cost: s.surcharge_base_cost,
                surcharge_per_memory_megabyte: s.surcharge_per_memory_megabyte,
                surcharge_per_memory_max_megabytes: s
                    .surcharge_per_memory_max_megabytes
                    .map(|v| v as f64),
                surcharge_per_vcpu: s.surcharge_per_vcpu,
                surcharge_min_vcpu: s.surcharge_min_vcpu.map(|v| v as f64),
            }
        }),
    }
}

pub(crate) fn tax_code_to_like(account: Option<&Account>) -> Option<TaxCodeLike> {
    let tc = &account?.tax_code;
    let tax_type = match tc.r#type {
        TaxCodeType::None => "none",
        TaxCodeType::Scalar => "scalar",
    };
    Some(TaxCodeLike {
        name: (!tc.name.trim().is_empty()).then(|| tc.name.clone()),
        tax_type: Some(tax_type.to_owned()),
        fixed_percent: tc.fixed_percent,
    })
}

pub(crate) fn parse_hex_color(hex: &str) -> Option<Color> {
    let h = hex.strip_prefix('#').unwrap_or(hex);
    if h.len() != 6 {
        return None;
    }
    let r = u8::from_str_radix(&h[0..2], 16).ok()?;
    let g = u8::from_str_radix(&h[2..4], 16).ok()?;
    let b = u8::from_str_radix(&h[4..6], 16).ok()?;
    Some(Color::srgb_u8(r, g, b))
}

/// Compact single-line styled text field wired to an `AppState` `TextEdit`.
pub(crate) fn single_line_input(
    key: impl Into<String>,
    edit: &TextEdit,
    placeholder: &str,
    p: &ThemePalette,
    mono: bool,
    accessor: impl for<'a> Fn(&'a mut AppState) -> &'a mut TextEdit + 'static,
) -> El {
    let key_str = key.into();
    let k = p.to_kit();
    let inner = if mono {
        let style = TextStyle::new(12.0, 400.0).mono();
        el().w_full()
            .px(8.0)
            .py(5.0)
            .radius(radius::SM)
            .fill(p.surface_alt)
            .border(1.0, p.border)
            .child(
                text_input(edit, style)
                    .key(key_str)
                    .w_full()
                    .label(placeholder.to_owned())
                    .color(p.text)
                    .placeholder(placeholder, p.text_dim)
                    .on_edit(accessor),
            )
    } else {
        rune_kit::TextInput::new(edit)
            .placeholder(placeholder)
            .width(None)
            .on_edit(accessor)
            .build(&k)
            .key(key_str)
            .w_full()
            .label(placeholder.to_owned())
    };
    el().w_full().shrink().child(inner)
}

/// Multi-line monospace editor box wired to an `AppState` `TextEdit`.
pub(crate) fn multiline_input(
    key: impl Into<String>,
    edit: &TextEdit,
    placeholder: &str,
    min_h: f32,
    p: &ThemePalette,
    accessor: impl for<'a> Fn(&'a mut AppState) -> &'a mut TextEdit + 'static,
) -> El {
    let style = TextStyle::new(11.5, 400.0).mono();
    col()
        .w_full()
        .min_h(min_h)
        .max_h(min_h + 140.0)
        .scroll(ScrollSpec::default())
        .px(8.0)
        .py(6.0)
        .radius(radius::SM)
        .fill(p.surface_alt)
        .border(1.0, p.border)
        .child(
            text_input(edit, style)
                .key(key.into())
                .w_full()
                .min_h(min_h - 12.0)
                .label(placeholder.to_owned())
                .return_inserts_newline(true)
                .color(p.text)
                .placeholder(placeholder, p.text_dim)
                .on_edit(accessor),
        )
}

/// Small toggleable pill chip button.
pub(crate) fn choice_chip(
    key: impl Into<String>,
    label: impl Into<String>,
    selected: bool,
    disabled: bool,
    p: &ThemePalette,
) -> El {
    let label_str = label.into();
    let (fg, bg, border) = if selected {
        (Color::WHITE, p.accent, p.accent)
    } else {
        (p.text, p.surface_alt, p.border)
    };
    let mut node = el()
        .key(key.into())
        .role("button")
        .label(label_str.clone())
        .px(10.0)
        .py(5.0)
        .radius(radius::SM)
        .fill(bg)
        .border(1.0, border)
        .center()
        .shrink()
        .child(text(label_str).font(type_::LABEL).color(fg));
    if disabled {
        node = node.opacity(0.45);
    } else {
        node = node
            .focusable(true)
            .press_on_return()
            .hover_fill(bg.brightness(1.08))
            .press_fill(bg.brightness(0.92));
    }
    node
}

/// Thin horizontal divider line.
pub(crate) fn divider(color: Color) -> El {
    el().w_full().h(1.0).fill(color)
}

/// Small muted hint caption.
pub(crate) fn hint_text(msg: impl Into<String>, p: &ThemePalette) -> El {
    text(msg.into())
        .font(TextStyle::new(11.0, 400.0))
        .color(p.text_muted)
        .wrap()
}

/// Amber warning notice box.
pub(crate) fn warning_banner(msg: impl Into<String>, p: &ThemePalette) -> El {
    row()
        .role("alert")
        .w_full()
        .px(10.0)
        .py(7.0)
        .gap(8.0)
        .radius(radius::SM)
        .fill(p.warning_soft)
        .border(1.0, p.warning.alpha(0.45))
        .child(
            text(msg.into())
                .font(TextStyle::new(11.5, 400.0))
                .color(p.warning)
                .wrap(),
        )
}

/// Green notice banner.
pub(crate) fn notice_banner(msg: impl Into<String>, p: &ThemePalette) -> El {
    row()
        .w_full()
        .px(10.0)
        .py(7.0)
        .gap(8.0)
        .radius(radius::SM)
        .fill(p.success_soft)
        .border(1.0, p.success.alpha(0.45))
        .child(
            text(msg.into())
                .font(TextStyle::new(11.5, 400.0))
                .color(p.success)
                .wrap(),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use bldesk_core::api::schema::{ThresholdAlert, ThresholdAlertType};
    use bldesk_core::confirm::{ConfirmGate, HistoryStore};
    use bldesk_core::fleet::HeatmapSort;
    use bldesk_core::pricing::plan_radio_name;
    use bldesk_core::templates::starters::starter_templates;
    use bldesk_core::templates::{template_from_yaml, template_to_yaml};
    use rune::{App, AppSpec, Env};

    fn make_test_state() -> AppState {
        let mut s = AppState::new(
            bldesk_core::api::DEFAULT_BASE_URL.to_owned(),
            None,
            true,
            true,
        );
        s.load_demo_fixture();
        s.tags.insert(1001, vec!["web".into(), "prod".into()]);
        s.tags.insert(1002, vec!["db".into(), "prod".into()]);
        s.tag_colors.insert("web".into(), "blue".into());
        s.tag_colors.insert("db".into(), "amber".into());
        s.tag_colors.insert("prod".into(), "green".into());
        s.fleet.server_threshold_alerts.insert(
            1002,
            vec![ThresholdAlert {
                alert_type: ThresholdAlertType::Cpu,
                current_value: Some(95),
                description: "CPU usage".into(),
                enabled: true,
                last_cleared: None,
                last_raised: Some("2026-12-21T00:04:00Z".into()),
                name: "CPU".into(),
                unit: "%".into(),
                value: 80,
            }],
        );
        s
    }

    fn run_headless(
        state: AppState,
        size: (f32, f32),
        view: fn(&AppState, &mut rune::Cx<AppState>) -> El,
    ) -> Vec<String> {
        let app = App::new(AppSpec::new(
            "test-fleet",
            size,
            || {
                AppState::new(
                    bldesk_core::api::DEFAULT_BASE_URL.to_owned(),
                    None,
                    true,
                    true,
                )
            },
            view,
        ))
        .init(move || state)
        .strict_keys(true);
        let mut rt = app.headless_runtime(size, Env::new(true, 1.0));
        rt.frame(0.0);
        rt.duplicate_keys()
            .iter()
            .map(|d| format!("{d:?}"))
            .collect()
    }

    #[test]
    fn server_list_filters_grid_list_toggle_and_context_menu() {
        let mut s = make_test_state();
        assert_eq!(
            server_list::filtered_servers(&s, current_unix_ms()).len(),
            4
        );

        // Search by @tag prefix
        let _ = update(&mut s, FleetMsg::SetSearch("@db".into()));
        let filtered = server_list::filtered_servers(&s, current_unix_ms());
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].name, "db-syd-01");

        // Search by region + clear search
        let _ = update(&mut s, FleetMsg::SetSearch(String::new()));
        let _ = update(&mut s, FleetMsg::SetRegionFilter("mel".into()));
        assert_eq!(
            server_list::filtered_servers(&s, current_unix_ms()).len(),
            1
        );
        let _ = update(&mut s, FleetMsg::SetRegionFilter("all".into()));

        // Tag filter Any vs All
        let _ = update(&mut s, FleetMsg::ToggleTagFilterValue("web".into()));
        let _ = update(&mut s, FleetMsg::ToggleTagFilterValue("prod".into()));
        assert_eq!(
            server_list::filtered_servers(&s, current_unix_ms()).len(),
            2
        );
        let _ = update(&mut s, FleetMsg::SetTagFilterAll(true));
        assert_eq!(
            server_list::filtered_servers(&s, current_unix_ms()).len(),
            1
        );
        let _ = update(&mut s, FleetMsg::ClearTagFilter);

        // Power action MUST emit AppIntent::OpenConfirm (never bypass ConfirmDialog)
        let intents = update(
            &mut s,
            FleetMsg::RequestPowerAction {
                server_id: 1001,
                action_type: "reboot",
            },
        );
        assert!(matches!(intents.as_slice(), [AppIntent::OpenConfirm(req, _)] if req.log));

        // Local tag edit MUST emit OpenConfirm with log: false
        s.fleet_ui.list.tag_editor = Some(TagEditorState {
            server_id: 1001,
            original_tag: None,
            input: TextEdit::new("edge"),
            error: None,
        });
        let tag_intents = update(&mut s, FleetMsg::SubmitAddTag);
        assert!(matches!(tag_intents.as_slice(), [AppIntent::OpenConfirm(req, _)] if !req.log));

        // Grid & Table headless renders with zero duplicate keys
        let _ = update(&mut s, FleetMsg::SetViewMode(ServersViewMode::Grid));
        let _ = update(
            &mut s,
            FleetMsg::OpenContextMenu {
                server_id: 1001,
                x: 200.0,
                y: 180.0,
            },
        );
        let dups_grid = run_headless(s, (1024.0, 680.0), view_servers);
        assert!(dups_grid.is_empty(), "grid duplicate keys: {dups_grid:?}");

        let mut s_table = make_test_state();
        let _ = update(&mut s_table, FleetMsg::SetViewMode(ServersViewMode::Table));
        let dups_table = run_headless(s_table, (1280.0, 840.0), view_servers);
        assert!(
            dups_table.is_empty(),
            "table duplicate keys: {dups_table:?}"
        );
    }

    #[test]
    fn heatmap_sorting_and_alert_popup_render() {
        let mut s = make_test_state();
        let _ = update(
            &mut s,
            FleetMsg::SortHeatmap(HeatmapSort::Metric(bldesk_core::fleet::HeatmapMetric::Cpu)),
        );
        // Second click flips sort direction
        let _ = update(
            &mut s,
            FleetMsg::SortHeatmap(HeatmapSort::Metric(bldesk_core::fleet::HeatmapMetric::Cpu)),
        );
        assert!(!s.fleet_ui.heatmap.ascending);

        // Toggle threshold alert bell popup for db-syd-01 (#1002)
        let _ = update(&mut s, FleetMsg::ToggleAlertPopup(1002));
        assert_eq!(s.fleet_ui.heatmap.open_alert_server_id, Some(1002));

        let rows = heatmap::sorted_rows(&s, current_unix_ms());
        assert_eq!(rows.len(), 4);

        let dups = run_headless(s, (1024.0, 680.0), view_heatmap);
        assert!(dups.is_empty(), "heatmap duplicate keys: {dups:?}");
    }

    #[test]
    fn create_server_pricing_tax_missing_price_and_validation() {
        let mut s = make_test_state();
        open_create_server(&mut s, None);

        // Without account tax_code, billing_total MUST label "before tax" (never guess a tax rate)
        s.fleet.account = None;
        let cost = create_server::current_pricing(&s.fleet_ui.create, &s.fleet)
            .expect("demo fixture size has synthetic price");
        assert!(cost.0.total > 0.0);
        assert_eq!(cost.1.note, "before tax");

        // Ensure plan_radio_name includes row figures
        let sz = s
            .fleet
            .sizes
            .iter()
            .find(|x| x.slug == "std-1vcpu")
            .unwrap();
        let radio = plan_radio_name(
            sz.vcpus as u64,
            Some(&sz.vcpu_units),
            sz.transfer,
            sz.memory as u64,
            sz.disk as u64,
            Some(sz.price_monthly),
        );
        assert!(radio.contains("10.00"));
        assert!(radio.contains("GB memory"));

        // Submit without agreeing to terms MUST fail validation
        let intents = update(&mut s, FleetMsg::SubmitCreateServer);
        assert!(intents.is_empty());
        assert!(s.fleet_ui.create.error.is_some());

        // Agree and verify review_create_server mints ReviewedCreateServer via ConfirmGate
        let _ = update(&mut s, FleetMsg::ToggleCreateAgreed);
        s.fleet_ui.create.hostname.replace_text("app-syd-01");
        let mut history = HistoryStore::in_memory();
        let reviewed =
            review_create_server(&s.fleet_ui.create, &s.fleet, "acct-test", &mut history)
                .expect("valid create server form mints review token");
        assert_eq!(reviewed.2.name.as_deref(), Some("app-syd-01"));
        assert_eq!(history.list("acct-test", 5).len(), 1);

        // Also ConfirmGate OpenConfirm path on submit button
        let intents_ok = update(&mut s, FleetMsg::SubmitCreateServer);
        assert!(matches!(
            intents_ok.as_slice(),
            [AppIntent::OpenConfirm(_, _)]
        ));

        // Missing pricing data returns None (shows —, never $0)
        if let Some(first) = s.fleet.sizes.first_mut() {
            first.price_monthly = 0.0;
        }
        let _ = update(&mut s, FleetMsg::SetCreateSize("std-1vcpu".into()));
        assert!(create_server::current_pricing(&s.fleet_ui.create, &s.fleet).is_none());

        // Headless modal render has zero duplicate keys
        let dups = run_headless(s, (1280.0, 840.0), view_create_server_modal);
        assert!(dups.is_empty(), "create modal duplicate keys: {dups:?}");
    }

    #[test]
    fn templates_starters_capture_yaml_and_apply() {
        let starters = starter_templates();
        assert_eq!(starters.len(), 8);

        let mut s = make_test_state();
        // Capture from live server #1001
        let _ = update(&mut s, FleetMsg::CaptureFromServer(1001));
        assert!(s.fleet_ui.templates.editor.is_some());
        let captured_yaml = s
            .fleet_ui
            .templates
            .editor
            .as_ref()
            .unwrap()
            .yaml_text
            .text
            .clone();
        assert!(template_from_yaml(&captured_yaml).is_ok());

        // Save captured template
        let _ = update(&mut s, FleetMsg::SaveTemplateEditor);
        assert_eq!(s.fleet_ui.templates.saved.len(), 1);

        // Check every starter serializes cleanly to YAML
        for st in &starters {
            assert!(template_to_yaml(&st.template).is_ok());
        }

        // Open apply modal for a starter, supply hostname + vars
        let first_slug = starters[0].slug.to_owned();
        let _ = update(&mut s, FleetMsg::OpenApplyTemplate(first_slug.clone()));
        assert!(s.fleet_ui.templates.apply.is_some());
        if let Some(apply) = s.fleet_ui.templates.apply.as_mut() {
            apply.hostname.replace_text("web-new-01");
        }
        let _ = update(&mut s, FleetMsg::SubmitApplyTemplate);
        assert!(s.fleet_ui.create.is_open);

        // Render with a TemplateJob status card
        s.template_jobs
            .push(bldesk_core::templates::jobs::TemplateJob::start(
                bldesk_core::templates::jobs::TemplateJobRequest {
                    id: "job-test-1".into(),
                    template_name: starters[0].template.name.clone(),
                    profile_id: Some("default".into()),
                    server_id: Some(1005),
                    server_name: "web-new-01".into(),
                    now_epoch_secs: current_unix_secs(),
                    firewall_rules: vec![],
                    tags: vec!["web".into()],
                },
            ));
        let dups = run_headless(s, (1280.0, 840.0), view_templates);
        assert!(dups.is_empty(), "templates duplicate keys: {dups:?}");

        // Verify ConfirmGate is available for template tests without unused warnings
        let _ = std::any::type_name::<ConfirmGate>();
    }

    #[test]
    fn create_server_applies_account_tax_code_strictly() {
        let mut s = make_test_state();
        if let Some(acct) = s.fleet.account.as_mut() {
            acct.tax_code.name = "GST".into();
            acct.tax_code.r#type = TaxCodeType::Scalar;
            acct.tax_code.fixed_percent = Some(10.0);
        }
        open_create_server(&mut s, None);
        let (cost, bt) =
            create_server::current_pricing(&s.fleet_ui.create, &s.fleet).expect("pricing present");
        let expected_tax = cost.total * 0.10;
        assert!((bt.total - (cost.total + expected_tax)).abs() < 1e-6);
        assert!(bt.note.contains("GST"), "unexpected note: {}", bt.note);
    }

    #[test]
    fn idle_window_does_not_falsely_mark_running_servers_stopped() {
        let mut s = make_test_state();
        // Simulate a fetch that ran 2.5 hours ago when the sample was only 3s old.
        let fetched_unix_secs: u64 = 1_797_818_653;
        s.fleet.last_refresh_unix = Some(fetched_unix_secs);
        if let Some(ss) = s.fleet.latest_sample_sets.get_mut(&1001) {
            // 2026-12-21T02:04:10Z (3s before fetched_unix_secs)
            ss.period.end = "2026-12-21T02:04:10Z".to_owned();
        }
        if let Some(ss) = s.fleet.latest_sample_sets.get_mut(&1002) {
            // 45 minutes older than fetched_unix_secs -> genuinely stopped at fetch time.
            ss.period.end = "2026-12-21T01:19:00Z".to_owned();
        }
        let now_ms = (fetched_unix_secs as i64 + 9_000) * 1000; // 2.5 hours later
        let srv_running = s.fleet.server(1001).unwrap();
        let srv_stopped = s.fleet.server(1002).unwrap();
        assert_eq!(
            server_effective_status(srv_running, &s.fleet, now_ms),
            "active"
        );
        assert_eq!(
            server_effective_status(srv_stopped, &s.fleet, now_ms),
            "off"
        );
        let rows = heatmap::sorted_rows(&s, now_ms);
        let row_running = rows.iter().find(|r| r.server.id == 1001).unwrap();
        assert_eq!(
            row_running.cells.cpu.state,
            bldesk_core::fleet::HeatmapCellState::Ok
        );
    }

    #[test]
    fn templates_yaml_validation_rejects_invalid_document() {
        let mut s = make_test_state();
        let _ = update(&mut s, FleetMsg::NewTemplate);
        if let Some(ed) = s.fleet_ui.templates.editor.as_mut() {
            ed.mode = TemplateEditorMode::Yaml;
            ed.yaml_text.replace_text("not_a_valid_template: true\n");
        }
        let _ = update(&mut s, FleetMsg::SaveTemplateEditor);
        assert!(s.fleet_ui.templates.editor.is_some());
        assert!(
            s.fleet_ui
                .templates
                .editor
                .as_ref()
                .unwrap()
                .error
                .is_some()
        );
    }
}
