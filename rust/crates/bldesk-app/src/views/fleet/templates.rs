//! Templates View (`TemplatesView.tsx`):
//! - 8 built-in starters (`bldesk_core::templates::starters`)
//! - Capture from any live server (`template_from_server`)
//! - Visual + raw YAML editor with live validation (`template_to_yaml` / `template_from_yaml`)
//! - Import / Export YAML & bundles (`templates_from_import` / `bundle_to_yaml`)
//! - Variable extraction & substitution dialog (`extract_variables` / `prefill_from_template`)
//! - Follow-up `TemplateJob` status cards (immediate local tags + 15-min firewall rules job)

use std::collections::{HashMap, HashSet};

use bldesk_core::confirm::{ConfirmRequest, Severity};
use bldesk_core::templates::jobs::{TemplateJob, TemplateJobStatus};
use bldesk_core::templates::starters::starter_templates;
use bldesk_core::templates::{
    ServerCaptureInput, ServerTemplate, ServerTemplateSpec, TEMPLATE_KIND, TemplateFirewallRule,
    TemplateSizeOptions, TemplateVariable, bundle_to_yaml, describe_template, extract_variables,
    prefill_from_template, template_from_server, template_from_yaml, template_slug,
    template_to_yaml, template_variables, templates_from_import,
};
use rune::tok::{radius, type_};
use rune::{Cursor, Cx, El, ScrollSpec, TextEdit, TextStyle, col, el, row, spacer, text};

use super::{
    FleetMsg, divider, emit, hint_text, multiline_input, notice_banner, open_create_server_prefill,
    single_line_input, warning_banner,
};
use crate::icons::{UiIcon, ui_icon};
use crate::state::{AppIntent, AppState, PendingMutation};
use crate::theme::{
    ThemePalette, badge, card, danger_btn, empty_state, error_banner, font, help_link_btn,
    page_header, primary_btn, primary_icon_btn, secondary_btn, secondary_icon_btn, status_pill,
};

/// User-saved or starter template entry shown in the Templates library.
#[derive(Clone, Debug)]
pub struct ListedTemplate {
    pub slug: String,
    pub template: ServerTemplate,
    pub builtin: bool,
    pub error: Option<String>,
}

/// Visual form vs raw YAML editor toggle inside the Template Editor.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TemplateEditorMode {
    #[default]
    Form,
    Yaml,
}

/// State of the open Template Editor dialog.
pub struct TemplateEditorState {
    pub old_slug: Option<String>,
    pub template: ServerTemplate,
    pub mode: TemplateEditorMode,
    pub name: TextEdit,
    pub description: TextEdit,
    pub labels: TextEdit,
    pub tags: TextEdit,
    pub region: TextEdit,
    pub size: TextEdit,
    pub image: TextEdit,
    pub vpc: TextEdit,
    pub cloud_init: TextEdit,
    pub yaml_text: TextEdit,
    pub error: Option<String>,
}

impl TemplateEditorState {
    fn from_template(template: ServerTemplate, old_slug: Option<String>) -> Self {
        let yaml = template_to_yaml(&template).unwrap_or_default();
        Self {
            old_slug,
            name: TextEdit::new(template.name.clone()),
            description: TextEdit::new(template.description.clone().unwrap_or_default()),
            labels: TextEdit::new(template.labels.clone().unwrap_or_default().join(", ")),
            tags: TextEdit::new(template.spec.tags.clone().unwrap_or_default().join(", ")),
            region: TextEdit::new(template.spec.region.clone().unwrap_or_default()),
            size: TextEdit::new(template.spec.size.clone().unwrap_or_default()),
            image: TextEdit::new(template.spec.image.clone().unwrap_or_default()),
            vpc: TextEdit::new(template.spec.vpc.clone().unwrap_or_default()),
            cloud_init: TextEdit::new(template.spec.cloud_init.clone().unwrap_or_default()),
            yaml_text: TextEdit::new(yaml),
            template,
            mode: TemplateEditorMode::Form,
            error: None,
        }
    }

    fn sync_form_into_template(&mut self) {
        self.template.name = self.name.text.trim().to_owned();
        let desc = self.description.text.trim();
        self.template.description = (!desc.is_empty()).then(|| desc.to_owned());
        let labels = split_csv(&self.labels.text);
        self.template.labels = (!labels.is_empty()).then_some(labels);
        let tags = split_csv(&self.tags.text);
        self.template.spec.tags = (!tags.is_empty()).then_some(tags);
        self.template.spec.region = non_empty(&self.region.text);
        self.template.spec.size = non_empty(&self.size.text);
        self.template.spec.image = non_empty(&self.image.text);
        self.template.spec.vpc = non_empty(&self.vpc.text);
        self.template.spec.cloud_init = non_empty_raw(&self.cloud_init.text);
    }

    fn sync_template_into_form(&mut self) {
        self.name.replace_text(self.template.name.clone());
        self.description
            .replace_text(self.template.description.clone().unwrap_or_default());
        self.labels
            .replace_text(self.template.labels.clone().unwrap_or_default().join(", "));
        self.tags.replace_text(
            self.template
                .spec
                .tags
                .clone()
                .unwrap_or_default()
                .join(", "),
        );
        self.region
            .replace_text(self.template.spec.region.clone().unwrap_or_default());
        self.size
            .replace_text(self.template.spec.size.clone().unwrap_or_default());
        self.image
            .replace_text(self.template.spec.image.clone().unwrap_or_default());
        self.vpc
            .replace_text(self.template.spec.vpc.clone().unwrap_or_default());
        self.cloud_init
            .replace_text(self.template.spec.cloud_init.clone().unwrap_or_default());
    }
}

/// State of the Apply Template (variable substitution) dialog.
pub struct ApplyTemplateState {
    pub template: ServerTemplate,
    pub hostname: TextEdit,
    pub vars: Vec<(TemplateVariable, TextEdit)>,
    pub error: Option<String>,
}

/// Persistent UI state for the Templates view.
#[derive(Default)]
pub struct TemplatesState {
    pub saved: Vec<ListedTemplate>,
    pub selected_slug: Option<String>,
    pub search: TextEdit,
    pub error: Option<String>,
    pub notice: Option<String>,
    pub editor: Option<TemplateEditorState>,
    pub apply: Option<ApplyTemplateState>,
    pub import_open: bool,
    pub import_text: TextEdit,
    pub capture_open: bool,
}

impl TemplatesState {
    /// Combines user-saved templates (`Mine`) with all 8 built-in starters (`Starters`).
    pub fn all_items(&self) -> Vec<ListedTemplate> {
        let own_slugs: HashSet<&str> = self.saved.iter().map(|t| t.slug.as_str()).collect();
        let mut out = self.saved.clone();
        for st in starter_templates() {
            if !own_slugs.contains(st.slug) {
                out.push(ListedTemplate {
                    slug: st.slug.to_owned(),
                    template: st.template,
                    builtin: true,
                    error: None,
                });
            }
        }
        out
    }

    pub fn visible_items(&self) -> Vec<ListedTemplate> {
        let q = self.search.text.trim().to_ascii_lowercase();
        let all = self.all_items();
        if q.is_empty() {
            return all;
        }
        all.into_iter()
            .filter(|i| {
                let hay = format!(
                    "{} {} {} {} {}",
                    i.template.name,
                    i.template.description.as_deref().unwrap_or(""),
                    i.template.labels.as_deref().unwrap_or(&[]).join(" "),
                    i.template.spec.image.as_deref().unwrap_or(""),
                    i.template.spec.size.as_deref().unwrap_or("")
                )
                .to_ascii_lowercase();
                hay.contains(&q)
            })
            .collect()
    }

    pub fn selected_item(&self) -> Option<ListedTemplate> {
        let all = self.all_items();
        if let Some(slug) = &self.selected_slug
            && let Some(hit) = all.iter().find(|i| &i.slug == slug)
        {
            return Some(hit.clone());
        }
        all.into_iter().next()
    }
}

fn split_csv(raw: &str) -> Vec<String> {
    raw.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .collect()
}

fn non_empty(raw: &str) -> Option<String> {
    let t = raw.trim();
    (!t.is_empty()).then(|| t.to_owned())
}

fn non_empty_raw(raw: &str) -> Option<String> {
    (!raw.trim().is_empty()).then(|| raw.to_owned())
}

fn empty_template() -> ServerTemplate {
    ServerTemplate {
        kind: TEMPLATE_KIND.to_owned(),
        name: String::new(),
        description: None,
        labels: None,
        created_at: "2026-12-21T00:00:00.000Z".to_owned(),
        updated_at: None,
        source: None,
        variables: None,
        spec: ServerTemplateSpec {
            region: Some("syd".to_owned()),
            size: Some("std-1vcpu".to_owned()),
            image: Some("ubuntu-24-04".to_owned()),
            options: Some(TemplateSizeOptions {
                ipv4_addresses: Some(1),
                ..Default::default()
            }),
            ..Default::default()
        },
    }
}

/// Opens the Template Editor pre-populated with a draft (e.g. from Create Server's "Save as template").
pub fn open_editor_draft(s: &mut AppState, draft: ServerTemplate) {
    s.fleet_ui.templates.editor = Some(TemplateEditorState::from_template(draft, None));
}

pub(super) fn handle_msg(s: &mut AppState, msg: FleetMsg, intents: &mut Vec<AppIntent>) {
    match msg {
        FleetMsg::SelectTemplate(slug) => {
            s.fleet_ui.templates.selected_slug = Some(slug);
            s.fleet_ui.templates.error = None;
        }
        FleetMsg::SetTemplateSearch(q) => {
            s.fleet_ui.templates.search.replace_text(q);
        }
        FleetMsg::ClearTemplateBanner => {
            s.fleet_ui.templates.error = None;
            s.fleet_ui.templates.notice = None;
        }
        FleetMsg::NewTemplate => {
            s.fleet_ui.templates.editor =
                Some(TemplateEditorState::from_template(empty_template(), None));
        }
        FleetMsg::EditTemplate(slug) => {
            if let Some(item) = s
                .fleet_ui
                .templates
                .all_items()
                .into_iter()
                .find(|i| i.slug == slug)
            {
                let old_slug = (!item.builtin).then_some(item.slug);
                s.fleet_ui.templates.editor =
                    Some(TemplateEditorState::from_template(item.template, old_slug));
            }
        }
        FleetMsg::DuplicateTemplate(slug) => {
            if let Some(item) = s
                .fleet_ui
                .templates
                .all_items()
                .into_iter()
                .find(|i| i.slug == slug)
            {
                let mut copy = item.template;
                copy.name = if item.builtin {
                    format!("My {}", copy.name)
                } else {
                    format!("{} copy", copy.name)
                };
                copy.updated_at = None;
                if let Some(labels) = &mut copy.labels {
                    labels.retain(|l| l != "starter");
                }
                s.fleet_ui.templates.editor = Some(TemplateEditorState::from_template(copy, None));
            }
        }
        FleetMsg::DeleteTemplate(slug) => {
            let name = s
                .fleet_ui
                .templates
                .saved
                .iter()
                .find(|t| t.slug == slug)
                .map(|t| t.template.name.clone())
                .unwrap_or_else(|| slug.clone());
            s.fleet_ui.templates.saved.retain(|t| t.slug != slug);
            if s.fleet_ui.templates.selected_slug.as_deref() == Some(slug.as_str()) {
                s.fleet_ui.templates.selected_slug = None;
            }
            let req = ConfirmRequest::new("Delete template", name)
                .summary("Removes the template from this device. Servers built from it are not affected.")
                .severity(Severity::Destructive)
                .profile(s.active_profile_id())
                .log(false);
            intents.push(AppIntent::OpenConfirm(
                req,
                PendingMutation::LocalOnly { tag_action: None },
            ));
        }
        FleetMsg::ExportTemplate(slug) => {
            if let Some(item) = s
                .fleet_ui
                .templates
                .all_items()
                .into_iter()
                .find(|i| i.slug == slug)
            {
                match template_to_yaml(&item.template) {
                    Ok(yaml) => {
                        intents.push(AppIntent::ExportFile {
                            suggested_name: format!("{}.yaml", item.slug),
                            contents: yaml.into_bytes(),
                        });
                        s.fleet_ui.templates.notice =
                            Some(format!("Exported “{}” as YAML.", item.template.name));
                    }
                    Err(err) => s.fleet_ui.templates.error = Some(err),
                }
            }
        }
        FleetMsg::ExportAllTemplates => {
            let mine: Vec<ServerTemplate> = s
                .fleet_ui
                .templates
                .saved
                .iter()
                .filter(|t| t.error.is_none())
                .map(|t| t.template.clone())
                .collect();
            if mine.is_empty() {
                s.fleet_ui.templates.notice = Some(
                    "Nothing of your own to export yet — the starters ship with the app."
                        .to_owned(),
                );
            } else {
                match bundle_to_yaml(&mine) {
                    Ok(yaml) => {
                        intents.push(AppIntent::ExportFile {
                            suggested_name: "bldesk-templates.yaml".to_owned(),
                            contents: yaml.into_bytes(),
                        });
                        s.fleet_ui.templates.notice =
                            Some(format!("Exported {} template(s).", mine.len()));
                    }
                    Err(err) => s.fleet_ui.templates.error = Some(err),
                }
            }
        }
        FleetMsg::ToggleImportPaste => {
            s.fleet_ui.templates.import_open = !s.fleet_ui.templates.import_open;
            s.fleet_ui.templates.error = None;
        }
        FleetMsg::SubmitImportPaste => {
            let text = s.fleet_ui.templates.import_text.text.clone();
            match templates_from_import(&text, "Pasted template") {
                Ok(parsed) => {
                    let count = parsed.len();
                    for tmpl in parsed {
                        let slug = template_slug(&tmpl.name).unwrap_or_else(|_| {
                            format!("imported-{}", s.fleet_ui.templates.saved.len() + 1)
                        });
                        s.fleet_ui.templates.saved.retain(|x| x.slug != slug);
                        s.fleet_ui.templates.selected_slug = Some(slug.clone());
                        s.fleet_ui.templates.saved.push(ListedTemplate {
                            slug,
                            template: tmpl,
                            builtin: false,
                            error: None,
                        });
                    }
                    s.fleet_ui.templates.import_open = false;
                    s.fleet_ui.templates.import_text.clear();
                    s.fleet_ui.templates.error = None;
                    s.fleet_ui.templates.notice = Some(format!(
                        "Imported {count} template{}.",
                        if count == 1 { "" } else { "s" }
                    ));
                }
                Err(err) => s.fleet_ui.templates.error = Some(err),
            }
        }
        FleetMsg::ToggleCapturePicker => {
            s.fleet_ui.templates.capture_open = !s.fleet_ui.templates.capture_open;
        }
        FleetMsg::CaptureFromServer(server_id) => {
            let Some(srv) = s.fleet.server(server_id) else {
                return;
            };
            let vpc_name = srv
                .vpc_id
                .and_then(|vid| s.fleet.vpcs.iter().find(|v| v.id == vid))
                .map(|v| v.name.clone());
            let fw_rules = s.fleet.server_firewalls.get(&server_id).map(|rules| {
                rules
                    .iter()
                    .map(|r| TemplateFirewallRule {
                        action: r.action.as_str().to_owned(),
                        protocol: r.protocol.as_str().to_owned(),
                        destination_ports: r
                            .destination_ports
                            .clone()
                            .filter(|list| !list.is_empty()),
                        source_addresses: r.source_addresses.clone(),
                        destination_addresses: r.destination_addresses.clone(),
                        description: r.description.clone(),
                    })
                    .collect()
            });
            let user_data = s.fleet.server_user_data.get(&server_id).cloned();
            let tags = s.tags.get(&server_id).cloned().unwrap_or_default();
            let pub_v4 = srv
                .networks
                .v4
                .iter()
                .filter(|n| n.r#type == bldesk_core::api::schema::NetworkType::Public)
                .count() as u32;
            let captured = template_from_server(&ServerCaptureInput {
                id: srv.id,
                name: srv.name.clone(),
                region_slug: Some(srv.region.slug.clone()),
                region_name: Some(srv.region.name.clone()),
                size_slug: Some(srv.size_slug.clone()),
                image_slug: srv.image.slug.clone(),
                memory: Some(srv.memory.max(0) as u64),
                disk: Some(srv.disk.max(0) as u64),
                public_ipv4_count: pub_v4,
                options: srv
                    .selected_size_options
                    .as_ref()
                    .map(|o| TemplateSizeOptions {
                        memory: Some(srv.memory.max(0) as u64),
                        disk: Some(srv.disk.max(0) as u64),
                        ipv4_addresses: Some(o.ipv4_addresses.max(1) as u32),
                        daily_backups: Some(o.daily_backups.max(0) as u32),
                        weekly_backups: Some(o.weekly_backups.max(0) as u32),
                        monthly_backups: Some(o.monthly_backups.max(0) as u32),
                        offsite_backups: Some(o.offsite_backups),
                    }),
                firewall_rules: fw_rules,
                user_data,
                vpc_name,
                ssh_key_names: Vec::new(),
                tags,
            });
            s.fleet_ui.templates.capture_open = false;
            s.fleet_ui.templates.editor = Some(TemplateEditorState::from_template(captured, None));
        }
        FleetMsg::OpenApplyTemplate(slug) => {
            if let Some(item) = s
                .fleet_ui
                .templates
                .all_items()
                .into_iter()
                .find(|i| i.slug == slug)
            {
                let vars = template_variables(&item.template)
                    .into_iter()
                    .map(|v| {
                        let edit = TextEdit::new(v.default.clone().unwrap_or_default());
                        (v, edit)
                    })
                    .collect();
                s.fleet_ui.templates.apply = Some(ApplyTemplateState {
                    template: item.template,
                    hostname: TextEdit::default(),
                    vars,
                    error: None,
                });
            }
        }
        FleetMsg::CloseApplyTemplate => {
            s.fleet_ui.templates.apply = None;
        }
        FleetMsg::SubmitApplyTemplate => {
            let Some(apply) = s.fleet_ui.templates.apply.as_mut() else {
                return;
            };
            let hostname = apply.hostname.text.trim().to_owned();
            if hostname.is_empty() {
                apply.error = Some("The new server needs a hostname.".to_owned());
                return;
            }
            let mut vals = HashMap::new();
            let mut missing = Vec::new();
            for (var, edit) in &apply.vars {
                let v = edit.text.trim().to_owned();
                if var.required && v.is_empty() {
                    missing.push(var.label.clone().unwrap_or_else(|| var.name.clone()));
                }
                if !v.is_empty() {
                    vals.insert(var.name.clone(), v);
                }
            }
            if !missing.is_empty() {
                apply.error = Some(format!("Fill in {}.", missing.join(", ")));
                return;
            }
            let tmpl = apply.template.clone();
            match prefill_from_template(&tmpl, &hostname, &vals) {
                Ok(prefill) => {
                    s.fleet_ui.templates.apply = None;
                    open_create_server_prefill(s, &prefill, Some(tmpl));
                    intents.push(AppIntent::StatusToast(
                        "Create Server pre-filled from template.".to_owned(),
                    ));
                }
                Err(err) => {
                    apply.error = Some(err);
                }
            }
        }
        FleetMsg::ToggleEditorYamlMode => {
            let Some(ed) = s.fleet_ui.templates.editor.as_mut() else {
                return;
            };
            ed.error = None;
            if ed.mode == TemplateEditorMode::Form {
                ed.sync_form_into_template();
                match template_to_yaml(&ed.template) {
                    Ok(yaml) => {
                        ed.yaml_text.replace_text(yaml);
                        ed.mode = TemplateEditorMode::Yaml;
                    }
                    Err(err) => ed.error = Some(err),
                }
            } else {
                match template_from_yaml(&ed.yaml_text.text) {
                    Ok(parsed) => {
                        ed.template = parsed;
                        ed.sync_template_into_form();
                        ed.mode = TemplateEditorMode::Form;
                    }
                    Err(err) => ed.error = Some(err),
                }
            }
        }
        FleetMsg::CloseTemplateEditor => {
            s.fleet_ui.templates.editor = None;
        }
        FleetMsg::SaveTemplateEditor => {
            let Some(ed) = s.fleet_ui.templates.editor.as_mut() else {
                return;
            };
            if ed.mode == TemplateEditorMode::Yaml {
                match template_from_yaml(&ed.yaml_text.text) {
                    Ok(parsed) => {
                        ed.template = parsed;
                        ed.sync_template_into_form();
                    }
                    Err(err) => {
                        ed.error = Some(err);
                        return;
                    }
                }
            } else {
                ed.sync_form_into_template();
            }

            if ed.template.name.trim().is_empty() {
                ed.error = Some("Give the template a name.".to_owned());
                return;
            }
            if let Some(ci) = ed.template.spec.cloud_init.as_deref() {
                let t = ci.trim_start();
                if !t.starts_with("#cloud-config")
                    && !t.starts_with("#!")
                    && !t.starts_with("#include")
                    && !t
                        .to_ascii_lowercase()
                        .starts_with("content-type: multipart")
                {
                    ed.error = Some(
                        "Cloud-init user data should start with \"#cloud-config\" (or a shebang for a plain script)."
                            .to_owned(),
                    );
                    return;
                }
            }
            let slug = match template_slug(&ed.template.name) {
                Ok(sl) => sl,
                Err(err) => {
                    ed.error = Some(err);
                    return;
                }
            };
            let old_slug = ed.old_slug.clone();
            let saved_template = ed.template.clone();
            let saved_name = saved_template.name.clone();
            s.fleet_ui.templates.editor = None;
            if let Some(old) = old_slug {
                s.fleet_ui.templates.saved.retain(|x| x.slug != old);
            }
            s.fleet_ui.templates.saved.retain(|x| x.slug != slug);
            s.fleet_ui.templates.saved.push(ListedTemplate {
                slug: slug.clone(),
                template: saved_template,
                builtin: false,
                error: None,
            });
            s.fleet_ui.templates.selected_slug = Some(slug);
            s.fleet_ui.templates.notice = Some(format!("Saved “{saved_name}”."));
        }
        FleetMsg::AddEditorRule => {
            if let Some(ed) = s.fleet_ui.templates.editor.as_mut() {
                let rules = ed.template.spec.firewall_rules.get_or_insert_with(Vec::new);
                rules.push(TemplateFirewallRule {
                    action: "accept".to_owned(),
                    protocol: "tcp".to_owned(),
                    destination_ports: Some(vec!["22".to_owned()]),
                    source_addresses: vec!["0.0.0.0/0".to_owned()],
                    destination_addresses: vec!["0.0.0.0/0".to_owned()],
                    description: Some("SSH".to_owned()),
                });
            }
        }
        FleetMsg::RemoveEditorRule(idx) => {
            if let Some(ed) = s.fleet_ui.templates.editor.as_mut()
                && let Some(rules) = ed.template.spec.firewall_rules.as_mut()
                && idx < rules.len()
            {
                rules.remove(idx);
            }
        }
        FleetMsg::DeclareUndeclaredVars => {
            if let Some(ed) = s.fleet_ui.templates.editor.as_mut() {
                ed.sync_form_into_template();
                let found = extract_variables(ed.template.spec.cloud_init.as_deref().unwrap_or(""));
                let vars = ed.template.variables.get_or_insert_with(Vec::new);
                for name in found {
                    if !vars.iter().any(|v| v.name == name) {
                        vars.push(TemplateVariable {
                            name,
                            label: None,
                            description: None,
                            default: None,
                            secret: false,
                            required: true,
                        });
                    }
                }
            }
        }
        FleetMsg::DismissTemplateJob(job_id) => {
            s.template_jobs.retain(|j| j.id != job_id);
        }
        FleetMsg::RefreshTemplates => {
            s.fleet_ui.templates.error = None;
        }
        _ => {}
    }
}

/// Templates View (`TemplatesView.tsx`).
pub fn view(s: &AppState, _cx: &mut Cx<AppState>) -> El {
    let p = ThemePalette::for_mode(s.dark);
    let visible = s.fleet_ui.templates.visible_items();
    let selected = s.fleet_ui.templates.selected_item();

    let mut page = col()
        .key("templates-view")
        .w_full()
        .h_full()
        .scroll(ScrollSpec::default())
        .padding(18.0)
        .gap(12.0)
        .fill(p.bg);

    // Header matching templates-dark.png
    page = page.child(
        page_header(
            UiIcon::LayoutTemplate,
            "Templates",
            None,
            Some("A template is a whole server: plan, image, network, firewall rules, tags and cloud-init with variables. Build one, fill in the blanks, get the same box every time."),
            None,
            &p,
        )
        .key("templates-header"),
    );

    // Toolbar row
    page = page.child(
        row()
            .key("templates-toolbar")
            .w_full()
            .gap(8.0)
            .center_y()
            .child(
                secondary_icon_btn("tmpl-capture-btn", UiIcon::Server, "Capture server", &p)
                    .on_press(|st: &mut AppState| emit(st, FleetMsg::ToggleCapturePicker)),
            )
            .child(
                secondary_icon_btn("tmpl-paste-btn", UiIcon::Copy, "Paste", &p)
                    .on_press(|st: &mut AppState| emit(st, FleetMsg::ToggleImportPaste)),
            )
            .child(
                secondary_icon_btn("tmpl-export-all", UiIcon::Download, "Export all", &p)
                    .on_press(|st: &mut AppState| emit(st, FleetMsg::ExportAllTemplates)),
            )
            .child(
                primary_icon_btn("tmpl-new-btn", UiIcon::Plus, "New template", &p)
                    .on_press(|st: &mut AppState| emit(st, FleetMsg::NewTemplate)),
            )
            .child(
                help_link_btn("tmpl-help", "templates", &p).on_press(|st: &mut AppState| {
                    st.fleet_ui
                        .pending_intents
                        .push(AppIntent::OpenHelp("templates".to_owned()));
                }),
            ),
    );

    if let Some(err) = &s.fleet_ui.templates.error {
        page = page.child(error_banner("Template error", Some(err), &p));
    }
    if let Some(notice) = &s.fleet_ui.templates.notice {
        page = page.child(notice_banner(notice.clone(), &p));
    }

    // Follow-up TemplateJob status cards
    if !s.template_jobs.is_empty() {
        let mut jobs_col = col().key("template-jobs").w_full().gap(6.0);
        for job in &s.template_jobs {
            jobs_col = jobs_col.child(view_template_job_card(job, &p));
        }
        page = page.child(jobs_col);
    }

    // Capture from live server picker
    if s.fleet_ui.templates.capture_open {
        let mut cap = card(&p).key("tmpl-capture-picker").gap(8.0).child(
            row()
                .w_full()
                .justify_between()
                .center_y()
                .child(
                    text("Capture template from an existing server")
                        .font(type_::LABEL)
                        .color(p.text),
                )
                .child(
                    secondary_btn("tmpl-capture-close", "Close", &p)
                        .on_press(|st: &mut AppState| emit(st, FleetMsg::ToggleCapturePicker)),
                ),
        );
        if s.fleet.servers.is_empty() {
            cap = cap.child(hint_text("No servers available to capture.", &p));
        } else {
            let mut r = row().gap(6.0).scroll_x().w_full();
            for srv in &s.fleet.servers {
                let id = srv.id;
                r = r.child(
                    secondary_btn(
                        format!("tmpl-cap-{}", srv.id),
                        format!("{} (#{id})", srv.name),
                        &p,
                    )
                    .on_press(move |st: &mut AppState| emit(st, FleetMsg::CaptureFromServer(id))),
                );
            }
            cap = cap.child(r);
        }
        page = page.child(cap);
    }

    // Paste import panel
    if s.fleet_ui.templates.import_open {
        page =
            page.child(
                card(&p)
                    .key("tmpl-import-panel")
                    .gap(8.0)
                    .child(
                        text("Paste a template YAML, bundle, or #cloud-config")
                            .font(type_::LABEL)
                            .color(p.text),
                    )
                    .child(multiline_input(
                        "tmpl-import-input",
                        &s.fleet_ui.templates.import_text,
                        "#cloud-config\npackages:\n  - nginx",
                        130.0,
                        &p,
                        |st: &mut AppState| &mut st.fleet_ui.templates.import_text,
                    ))
                    .child(
                        row()
                            .gap(8.0)
                            .justify_end()
                            .child(secondary_btn("tmpl-import-cancel", "Cancel", &p).on_press(
                                |st: &mut AppState| emit(st, FleetMsg::ToggleImportPaste),
                            ))
                            .child(primary_btn("tmpl-import-submit", "Import", &p).on_press(
                                |st: &mut AppState| emit(st, FleetMsg::SubmitImportPaste),
                            )),
                    ),
            );
    }

    // Apply Template variables dialog
    if let Some(apply) = &s.fleet_ui.templates.apply {
        page = page.child(view_apply_panel(apply, &p));
    }

    // Template Editor panel
    if let Some(ed) = &s.fleet_ui.templates.editor {
        page = page.child(view_editor_panel(ed, &p));
    }

    // Two-column library + detail layout
    let mut list_panel = col()
        .key("templates-library")
        .w(240.0)
        .shrink()
        .min_h(320.0)
        .gap(8.0)
        .padding(10.0)
        .radius(radius::MD)
        .fill(p.surface)
        .border(1.0, p.border)
        .child(single_line_input(
            "tmpl-search-input",
            &s.fleet_ui.templates.search,
            "Search templates",
            &p,
            false,
            |st: &mut AppState| &mut st.fleet_ui.templates.search,
        ));

    if visible.is_empty() {
        list_panel = list_panel.child(hint_text("No templates match.", &p));
    } else {
        for builtin_group in [false, true] {
            let group: Vec<&ListedTemplate> = visible
                .iter()
                .filter(|i| i.builtin == builtin_group)
                .collect();
            if group.is_empty() {
                continue;
            }
            list_panel = list_panel.child(
                row()
                    .gap(5.0)
                    .center_y()
                    .pt(4.0)
                    .child(ui_icon(
                        if builtin_group {
                            UiIcon::Layers
                        } else {
                            UiIcon::LayoutTemplate
                        },
                        11.0,
                        p.text_dim,
                    ))
                    .child(
                        text(if builtin_group {
                            "STARTERS"
                        } else {
                            "YOUR TEMPLATES"
                        })
                        .font(font::TINY)
                        .color(p.text_dim),
                    ),
            );
            for item in group {
                let is_sel = selected.as_ref().is_some_and(|cur| cur.slug == item.slug);
                let slug_cl = item.slug.clone();
                list_panel = list_panel.child(
                    el().key(format!("tmpl-item-{}", item.slug))
                        .role("button")
                        .label(item.template.name.clone())
                        .focusable(true)
                        .press_on_return()
                        .cursor(Cursor::Pointer)
                        .w_full()
                        .px(9.0)
                        .py(7.0)
                        .radius(radius::SM)
                        .fill(if is_sel {
                            p.surface_alt
                        } else {
                            rune::Color::TRANSPARENT
                        })
                        .border_sides(
                            [0.0, 0.0, 0.0, if is_sel { 2.0 } else { 0.0 }],
                            p.brand_blue,
                        )
                        .hover_fill(p.hover)
                        .on_press(move |st: &mut AppState| {
                            emit(st, FleetMsg::SelectTemplate(slug_cl.clone()))
                        })
                        .child(
                            col()
                                .w_full()
                                .gap(2.0)
                                .child(
                                    text(item.template.name.clone())
                                        .font(TextStyle::new(
                                            12.5,
                                            if is_sel { 600.0 } else { 500.0 },
                                        ))
                                        .color(if is_sel { p.text } else { p.text_muted })
                                        .truncate(),
                                )
                                .child(
                                    text(describe_template(&item.template))
                                        .font(TextStyle::new(10.5, 400.0))
                                        .color(p.text_dim)
                                        .truncate(),
                                ),
                        ),
                );
            }
        }
    }

    let detail_panel = match selected {
        Some(item) => view_template_detail(&item, &p),
        None => empty_state(
            "Pick a template.",
            "Select a starter or saved template to inspect it.",
            &p,
        ),
    };

    page.child(
        row()
            .key("templates-main-split")
            .w_full()
            .gap(12.0)
            .child(list_panel)
            .child(col().grow(1.0).shrink().child(detail_panel)),
    )
}

fn view_template_job_card(job: &TemplateJob, p: &ThemePalette) -> El {
    let (label, fg, bg) = match job.status {
        TemplateJobStatus::Waiting => ("Waiting (15 min max)", p.info, p.info_soft),
        TemplateJobStatus::Applying => ("Applying firewall", p.warning, p.warning_soft),
        TemplateJobStatus::Done => ("Done", p.success, p.success_soft),
        TemplateJobStatus::Failed => ("Failed", p.danger, p.danger_soft),
    };
    let job_id = job.id.clone();
    let id_text = job
        .server_id
        .map(|id| format!(" #{id}"))
        .unwrap_or_default();
    let mut r = row()
        .key(format!("tmpl-job-{}", job.id))
        .w_full()
        .px(10.0)
        .py(8.0)
        .gap(10.0)
        .center_y()
        .radius(radius::SM)
        .fill(bg)
        .border(1.0, fg.alpha(0.4))
        .child(badge(label, fg, p.surface))
        .child(
            text(format!(
                "{}{id_text} from “{}” — {}",
                job.server_name, job.template_name, job.detail
            ))
            .font(type_::LABEL)
            .color(p.text)
            .wrap(),
        )
        .child(spacer());
    if matches!(
        job.status,
        TemplateJobStatus::Done | TemplateJobStatus::Failed
    ) {
        r = r.child(
            secondary_btn(format!("tmpl-job-dismiss-{}", job.id), "Dismiss", p).on_press(
                move |st: &mut AppState| emit(st, FleetMsg::DismissTemplateJob(job_id.clone())),
            ),
        );
    }
    r
}

fn view_template_detail(item: &ListedTemplate, p: &ThemePalette) -> El {
    let t = &item.template;
    let s = &t.spec;
    let vars = template_variables(t);
    let slug_apply = item.slug.clone();
    let slug_edit = item.slug.clone();
    let slug_dup = item.slug.clone();
    let slug_exp = item.slug.clone();
    let slug_del = item.slug.clone();

    let mut actions = row().gap(8.0).child(
        primary_icon_btn("tmpl-detail-apply", UiIcon::Plus, "New server from this", p).on_press(
            move |st: &mut AppState| emit(st, FleetMsg::OpenApplyTemplate(slug_apply.clone())),
        ),
    );
    if !item.builtin {
        actions = actions.child(secondary_btn("tmpl-detail-edit", "Edit", p).on_press(
            move |st: &mut AppState| emit(st, FleetMsg::EditTemplate(slug_edit.clone())),
        ));
    }
    actions = actions
        .child(
            secondary_icon_btn(
                "tmpl-detail-dup",
                UiIcon::Copy,
                if item.builtin {
                    "Make mine"
                } else {
                    "Duplicate"
                },
                p,
            )
            .on_press(move |st: &mut AppState| {
                emit(st, FleetMsg::DuplicateTemplate(slug_dup.clone()))
            }),
        )
        .child(
            secondary_icon_btn("tmpl-detail-export", UiIcon::Download, "Export", p).on_press(
                move |st: &mut AppState| emit(st, FleetMsg::ExportTemplate(slug_exp.clone())),
            ),
        );
    if !item.builtin {
        actions = actions.child(danger_btn("tmpl-detail-delete", "Delete", p).on_press(
            move |st: &mut AppState| emit(st, FleetMsg::DeleteTemplate(slug_del.clone())),
        ));
    }

    let mut header_badges = row().gap(8.0).center_y().child(
        text(t.name.clone())
            .font(TextStyle::new(16.0, 700.0))
            .color(p.text),
    );
    if item.builtin {
        header_badges = header_badges.child(status_pill(
            "STARTER",
            p.brand_gold,
            p.brand_gold.alpha(0.18),
            p.brand_gold.alpha(0.35),
        ));
    }
    for l in t.labels.as_deref().unwrap_or(&[]) {
        if l != "starter" {
            header_badges = header_badges.child(status_pill(
                l.clone(),
                p.text_muted,
                p.surface_alt,
                p.border_subtle,
            ));
        }
    }

    let opts = s.options.as_ref();
    let mem_disk = opts
        .and_then(|o| o.memory.zip(o.disk))
        .map(|(m, d)| format!("{m} MB / {d} GB"));
    let ipv4_count = opts.and_then(|o| o.ipv4_addresses).map(|n| n.to_string());
    let backups_str = opts.map(|o| {
        let d = o.daily_backups.unwrap_or(0);
        let w = o.weekly_backups.unwrap_or(0);
        let m = o.monthly_backups.unwrap_or(0);
        if d + w + m == 0 {
            "none".to_owned()
        } else {
            format!("{d}d / {w}w / {m}m")
        }
    });
    let ssh_keys_str = s
        .ssh_keys
        .as_ref()
        .filter(|k| !k.is_empty())
        .map(|k| k.join(", "));
    let tags_line = s.tags.as_ref().filter(|tags| !tags.is_empty()).map(|tags| {
        format!(
            "Tags applied locally: {}",
            tags.iter()
                .map(|tg| format!("@{tg}"))
                .collect::<Vec<_>>()
                .join(" ")
        )
    });

    let mut server_card = card(p)
        .gap(10.0)
        .child(
            row()
                .gap(6.0)
                .center_y()
                .child(ui_icon(UiIcon::Server, 14.0, p.link))
                .child(text("Server").font(font::CARD_TITLE).color(p.text)),
        )
        .child(
            row()
                .w_full()
                .gap(8.0)
                .child(stat_box("REGION", s.region.as_deref(), p))
                .child(stat_box("PLAN", s.size.as_deref(), p))
                .child(stat_box("IMAGE", s.image.as_deref(), p))
                .child(stat_box("MEMORY / DISK", mem_disk.as_deref(), p)),
        )
        .child(
            row()
                .w_full()
                .gap(8.0)
                .child(stat_box("IPV4 ADDRESSES", ipv4_count.as_deref(), p))
                .child(stat_box("BACKUPS", backups_str.as_deref(), p))
                .child(stat_box("VPC", s.vpc.as_deref(), p))
                .child(stat_box("SSH KEYS", ssh_keys_str.as_deref(), p)),
        );
    if let Some(tl) = tags_line {
        server_card = server_card.child(hint_text(tl, p));
    }

    let mut root = col()
        .key(format!("tmpl-detail-{}", item.slug))
        .w_full()
        .shrink()
        .gap(12.0)
        .child(
            card(p)
                .gap(8.0)
                .child(header_badges)
                .child(
                    t.description
                        .as_deref()
                        .map(|d| hint_text(d, p))
                        .unwrap_or_else(el),
                )
                .child(actions),
        )
        .child(server_card);

    // Firewall rules card
    let rule_count = s.firewall_rules.as_ref().map(|r| r.len()).unwrap_or(0);
    let mut fw_card = card(p).gap(6.0).child(
        row()
            .gap(6.0)
            .center_y()
            .child(ui_icon(UiIcon::Shield, 14.0, p.link))
            .child(text("Firewall rules").font(font::CARD_TITLE).color(p.text))
            .child(
                text(format!(
                    "({rule_count}, applied top to bottom, first match wins)"
                ))
                .font(font::SMALL)
                .color(p.text_dim),
            ),
    );
    if let Some(rules) = s.firewall_rules.as_deref().filter(|r| !r.is_empty()) {
        fw_card = fw_card
            .child(
                row()
                    .w_full()
                    .gap(8.0)
                    .py(3.0)
                    .child(
                        text("ACTION")
                            .w(52.0)
                            .shrink()
                            .font(font::TINY)
                            .color(p.text_dim),
                    )
                    .child(
                        text("PROTO")
                            .w(44.0)
                            .shrink()
                            .font(font::TINY)
                            .color(p.text_dim),
                    )
                    .child(
                        text("PORTS")
                            .w(104.0)
                            .shrink()
                            .font(font::TINY)
                            .color(p.text_dim),
                    )
                    .child(
                        text("FROM")
                            .w(124.0)
                            .shrink()
                            .font(font::TINY)
                            .color(p.text_dim),
                    )
                    .child(
                        text("DESCRIPTION")
                            .grow(1.0)
                            .shrink()
                            .font(font::TINY)
                            .color(p.text_dim),
                    ),
            )
            .child(divider(p.border));
        for (idx, r) in rules.iter().enumerate() {
            let ports = r
                .destination_ports
                .as_ref()
                .map(|list| list.join(", "))
                .unwrap_or_else(|| "any".to_owned());
            let fg = if r.action == "drop" {
                p.danger
            } else {
                p.success
            };
            fw_card = fw_card
                .child(
                    row()
                        .key(format!("tmpl-fw-{idx}"))
                        .w_full()
                        .gap(8.0)
                        .py(4.0)
                        .child(
                            text(r.action.clone())
                                .w(52.0)
                                .shrink()
                                .font(TextStyle::new(11.5, 600.0))
                                .color(fg),
                        )
                        .child(
                            text(r.protocol.clone())
                                .w(44.0)
                                .shrink()
                                .font(TextStyle::new(11.0, 400.0).mono())
                                .color(p.text),
                        )
                        .child(
                            text(ports)
                                .w(104.0)
                                .shrink()
                                .font(TextStyle::new(11.0, 400.0).mono())
                                .color(p.text)
                                .wrap(),
                        )
                        .child(
                            text(r.source_addresses.join(", "))
                                .w(124.0)
                                .shrink()
                                .font(TextStyle::new(11.0, 400.0).mono())
                                .color(p.text_muted)
                                .wrap(),
                        )
                        .child(
                            text(r.description.clone().unwrap_or_default())
                                .font(TextStyle::new(11.0, 400.0))
                                .color(p.text_muted)
                                .grow(1.0)
                                .shrink()
                                .wrap(),
                        ),
                )
                .child(divider(p.border_subtle));
        }
    } else {
        fw_card = fw_card.child(hint_text(
            "None — the server keeps whatever BinaryLane's default is (everything open).",
            p,
        ));
    }
    root = root.child(fw_card);

    // Variables card
    let mut vars_card = card(p).gap(8.0).child(
        row()
            .gap(6.0)
            .center_y()
            .child(ui_icon(UiIcon::Terminal, 14.0, p.link))
            .child(text("Variables").font(font::CARD_TITLE).color(p.text))
            .child(
                text(format!("({}, asked for when you apply)", vars.len()))
                    .font(font::SMALL)
                    .color(p.text_dim),
            ),
    );
    if vars.is_empty() {
        vars_card = vars_card.child(hint_text("None. {{hostname}} is always available.", p));
    } else {
        for chunk in vars.chunks(2) {
            let mut vrow = row().w_full().gap(8.0);
            for v in chunk {
                let mut line = row().gap(6.0).center_y().child(
                    text(format!("{{{{{}}}}}", v.name))
                        .font(TextStyle::new(11.5, 600.0).mono())
                        .color(p.text),
                );
                if v.secret {
                    line = line.child(badge("secret", p.warning, p.warning_soft));
                }
                if !v.required {
                    line = line.child(badge("optional", p.text_muted, p.surface_alt));
                }
                let desc = v
                    .description
                    .clone()
                    .or_else(|| v.label.clone())
                    .unwrap_or_default();
                let desc_full = if let Some(def) = &v.default {
                    format!("{desc} default {def}")
                } else {
                    desc
                };
                vrow = vrow.child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .px(10.0)
                        .py(8.0)
                        .gap(3.0)
                        .radius(radius::SM)
                        .fill(p.surface_alt)
                        .border(1.0, p.border_subtle)
                        .child(line)
                        .child(hint_text(desc_full, p)),
                );
            }
            if chunk.len() == 1 {
                vrow = vrow.child(el().grow(1.0).min_w(0.0));
            }
            vars_card = vars_card.child(vrow);
        }
    }
    root = root.child(vars_card);

    // Cloud-init card
    let mut ci_card = card(p)
        .gap(6.0)
        .child(text("Cloud-init").font(type_::LABEL).color(p.text));
    if let Some(ci) = &s.cloud_init {
        ci_card = ci_card.child(
            col()
                .w_full()
                .max_h(260.0)
                .scroll(ScrollSpec::default())
                .padding(8.0)
                .radius(radius::SM)
                .fill(p.surface_alt)
                .border(1.0, p.border_subtle)
                .child(
                    text(ci.clone())
                        .font(TextStyle::new(11.0, 400.0).mono())
                        .color(p.text)
                        .wrap(),
                ),
        );
    } else {
        ci_card = ci_card.child(hint_text(
            "No user data. The server boots the stock image.",
            p,
        ));
    }
    root.child(ci_card)
}

fn stat_box(label: &'static str, value: Option<&str>, p: &ThemePalette) -> El {
    col()
        .grow(1.0)
        .px(8.0)
        .py(6.0)
        .radius(radius::SM)
        .fill(p.surface_alt)
        .border(1.0, p.border_subtle)
        .child(
            text(label)
                .font(TextStyle::new(10.0, 500.0))
                .color(p.text_dim),
        )
        .child(
            text(value.unwrap_or("form default").to_owned())
                .font(TextStyle::new(11.5, 500.0).mono())
                .color(if value.is_some() { p.text } else { p.text_dim }),
        )
}

fn view_apply_panel(apply: &ApplyTemplateState, p: &ThemePalette) -> El {
    let mut panel = card(p)
        .key("tmpl-apply-panel")
        .gap(10.0)
        .border(1.0, p.accent.alpha(0.5))
        .child(
            text(format!("New server from “{}”", apply.template.name))
                .font(TextStyle::new(14.0, 700.0))
                .color(p.text),
        )
        .child(hint_text(
            "The create form opens next with everything filled in, so you can still change your mind before anything is built.",
            p,
        ))
        .child(
            col()
                .gap(3.0)
                .child(text("Hostname").font(type_::LABEL).color(p.text_muted))
                .child(single_line_input(
                    "tmpl-apply-hostname",
                    &apply.hostname,
                    "web-01",
                    p,
                    false,
                    |st: &mut AppState| {
                        &mut st
                            .fleet_ui
                            .templates
                            .apply
                            .as_mut()
                            .expect("apply open")
                            .hostname
                    },
                )),
        );

    for (idx, (var, edit)) in apply.vars.iter().enumerate() {
        let mut fld = col()
            .key(format!("tmpl-apply-var-{idx}"))
            .gap(3.0)
            .child(
                text(format!(
                    "{}{}",
                    var.label.as_deref().unwrap_or(&var.name),
                    if var.required { "" } else { " (optional)" }
                ))
                .font(type_::LABEL)
                .color(p.text_muted),
            )
            .child(single_line_input(
                format!("tmpl-apply-var-input-{idx}"),
                edit,
                var.name.as_str(),
                p,
                !var.secret,
                move |st: &mut AppState| {
                    &mut st
                        .fleet_ui
                        .templates
                        .apply
                        .as_mut()
                        .expect("apply open")
                        .vars[idx]
                        .1
                },
            ));
        if var.secret {
            fld = fld.child(warning_banner(
                "Goes into the server's user data only. Copy it somewhere safe now; BLDesk does not keep it.",
                p,
            ));
        }
        panel = panel.child(fld);
    }

    if let Some(err) = &apply.error {
        panel = panel.child(text(err.clone()).font(type_::LABEL).color(p.danger));
    }

    panel.child(
        row()
            .gap(8.0)
            .justify_end()
            .child(
                secondary_btn("tmpl-apply-cancel", "Cancel", p)
                    .on_press(|st: &mut AppState| emit(st, FleetMsg::CloseApplyTemplate)),
            )
            .child(
                primary_btn("tmpl-apply-submit", "Continue to create", p)
                    .on_press(|st: &mut AppState| emit(st, FleetMsg::SubmitApplyTemplate)),
            ),
    )
}

fn view_editor_panel(ed: &TemplateEditorState, p: &ThemePalette) -> El {
    let title = if ed.old_slug.is_some() {
        format!("Edit “{}”", ed.template.name)
    } else {
        "New template".to_owned()
    };
    let undeclared = extract_variables(&ed.cloud_init.text);

    let mut panel = card(p)
        .key("tmpl-editor-panel")
        .gap(10.0)
        .border(1.0, p.accent.alpha(0.5))
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .child(text(title).font(TextStyle::new(14.0, 700.0)).color(p.text))
                .child(
                    secondary_btn(
                        "tmpl-editor-mode-toggle",
                        if ed.mode == TemplateEditorMode::Form {
                            "Switch to YAML"
                        } else {
                            "Switch to Form"
                        },
                        p,
                    )
                    .on_press(|st: &mut AppState| emit(st, FleetMsg::ToggleEditorYamlMode)),
                ),
        );

    if ed.mode == TemplateEditorMode::Yaml {
        panel = panel
            .child(hint_text(
                "Edit the BLDesk template YAML directly. Validated when switching back to Form or saving.",
                p,
            ))
            .child(multiline_input(
                "tmpl-editor-yaml",
                &ed.yaml_text,
                "kind: bldesk/server-template@1",
                220.0,
                p,
                |st: &mut AppState| {
                    &mut st
                        .fleet_ui
                        .templates
                        .editor
                        .as_mut()
                        .expect("editor open")
                        .yaml_text
                },
            ));
    } else {
        panel = panel
            .child(
                row()
                    .w_full()
                    .gap(8.0)
                    .child(editor_field(
                        "Name",
                        "tmpl-ed-name",
                        &ed.name,
                        "Web server",
                        p,
                        |st| &mut st.fleet_ui.templates.editor.as_mut().expect("editor").name,
                    ))
                    .child(editor_field(
                        "Description",
                        "tmpl-ed-desc",
                        &ed.description,
                        "What this builds",
                        p,
                        |st| {
                            &mut st
                                .fleet_ui
                                .templates
                                .editor
                                .as_mut()
                                .expect("editor")
                                .description
                        },
                    )),
            )
            .child(
                row()
                    .w_full()
                    .gap(8.0)
                    .child(editor_field(
                        "Region",
                        "tmpl-ed-region",
                        &ed.region,
                        "syd",
                        p,
                        |st| {
                            &mut st
                                .fleet_ui
                                .templates
                                .editor
                                .as_mut()
                                .expect("editor")
                                .region
                        },
                    ))
                    .child(editor_field(
                        "Plan",
                        "tmpl-ed-size",
                        &ed.size,
                        "std-1vcpu",
                        p,
                        |st| &mut st.fleet_ui.templates.editor.as_mut().expect("editor").size,
                    ))
                    .child(editor_field(
                        "Image",
                        "tmpl-ed-image",
                        &ed.image,
                        "ubuntu-24-04",
                        p,
                        |st| &mut st.fleet_ui.templates.editor.as_mut().expect("editor").image,
                    ))
                    .child(editor_field(
                        "Tags",
                        "tmpl-ed-tags",
                        &ed.tags,
                        "web, prod",
                        p,
                        |st| &mut st.fleet_ui.templates.editor.as_mut().expect("editor").tags,
                    )),
            )
            .child(
                row()
                    .w_full()
                    .center_y()
                    .justify_between()
                    .child(
                        text("Cloud-init user data")
                            .font(type_::LABEL)
                            .color(p.text_muted),
                    )
                    .child(
                        row()
                            .gap(6.0)
                            .child(if !undeclared.is_empty() {
                                secondary_btn(
                                    "tmpl-ed-declare-vars",
                                    format!("Declare {}", undeclared.join(", ")),
                                    p,
                                )
                                .on_press(|st: &mut AppState| {
                                    emit(st, FleetMsg::DeclareUndeclaredVars)
                                })
                            } else {
                                el()
                            })
                            .child(
                                secondary_btn("tmpl-ed-add-rule", "+ Firewall rule", p).on_press(
                                    |st: &mut AppState| emit(st, FleetMsg::AddEditorRule),
                                ),
                            ),
                    ),
            )
            .child(multiline_input(
                "tmpl-editor-cloud-init",
                &ed.cloud_init,
                "#cloud-config\npackages:\n  - nginx",
                140.0,
                p,
                |st: &mut AppState| {
                    &mut st
                        .fleet_ui
                        .templates
                        .editor
                        .as_mut()
                        .expect("editor open")
                        .cloud_init
                },
            ));
    }

    if let Some(err) = &ed.error {
        panel = panel.child(text(err.clone()).font(type_::LABEL).color(p.danger));
    }

    panel.child(
        row()
            .gap(8.0)
            .justify_end()
            .child(
                secondary_btn("tmpl-editor-cancel", "Cancel", p)
                    .on_press(|st: &mut AppState| emit(st, FleetMsg::CloseTemplateEditor)),
            )
            .child(
                primary_btn("tmpl-editor-save", "Save template", p)
                    .on_press(|st: &mut AppState| emit(st, FleetMsg::SaveTemplateEditor)),
            ),
    )
}

fn editor_field(
    label: &'static str,
    key: &'static str,
    edit: &TextEdit,
    placeholder: &'static str,
    p: &ThemePalette,
    accessor: impl for<'a> Fn(&'a mut AppState) -> &'a mut TextEdit + 'static,
) -> El {
    col()
        .grow(1.0)
        .gap(2.0)
        .child(
            text(label)
                .font(TextStyle::new(10.5, 500.0))
                .color(p.text_muted),
        )
        .child(single_line_input(
            key,
            edit,
            placeholder,
            p,
            false,
            accessor,
        ))
}
