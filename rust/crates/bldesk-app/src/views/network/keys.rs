//! SSH Public Keys (`SshKeysManager.tsx` + `GenerateKeyPairDialog.tsx`).
//!
//! Account public keys list, add key (paste or import from `~/.ssh/*.pub`), copy public key,
//! rename, set default for new servers, delete key, and `GenerateKeyPairDialog` invoking system
//! `ssh-keygen` into `~/.ssh` via `async_io` (desktop only).

use bldesk_core::api::schema::{SshKeyRequest, UpdateSshKeyRequest};
use bldesk_core::confirm::{
    ChangeTarget, ChangeTargetKind, ConfirmRequest, FieldChange, Severity, TargetId,
};
use bldesk_core::ssh::validate_key_name;
use rune::tok::{radius, type_};
use rune::{El, TextEdit, col, el, row, text};
use rune_kit::{Badge, BadgeVariant, Button, ButtonVariant, ControlSize, Kit, Switch, TextInput};

use crate::icons::UiIcon;
use crate::state::{AppIntent, AppState, PendingMutation};
use crate::theme::{self, ThemePalette};

#[derive(Clone, Debug)]
pub struct LocalPubKey {
    pub name: String,
    pub public_key: String,
}

pub struct SshKeysViewState {
    pub add_open: bool,
    pub new_name: TextEdit,
    pub new_pubkey: TextEdit,
    pub new_default: bool,
    pub add_error: Option<String>,
    pub editing_id: Option<i64>,
    pub edit_name: TextEdit,
    pub edit_default: bool,
    pub gen_open: bool,
    pub gen_name: TextEdit,
    pub gen_comment: TextEdit,
    pub gen_error: Option<String>,
    pub local_keys: Vec<LocalPubKey>,
    pub scanned_local: bool,
}

impl Default for SshKeysViewState {
    fn default() -> Self {
        Self {
            add_open: false,
            new_name: TextEdit::new(""),
            new_pubkey: TextEdit::new(""),
            new_default: false,
            add_error: None,
            editing_id: None,
            edit_name: TextEdit::new(""),
            edit_default: false,
            gen_open: false,
            gen_name: TextEdit::new(""),
            gen_comment: TextEdit::new(""),
            gen_error: None,
            local_keys: Vec::new(),
            scanned_local: false,
        }
    }
}

impl SshKeysViewState {
    /// Scans `~/.ssh/*.pub` for importable public keys (desktop only; safe on missing dir).
    pub fn scan_local_ssh_dir(&mut self) {
        self.scanned_local = true;
        self.local_keys.clear();
        let Some(home) = std::env::var_os("HOME") else {
            return;
        };
        let dir = std::path::PathBuf::from(home).join(".ssh");
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("pub") {
                continue;
            }
            let name = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("key")
                .to_owned();
            if let Ok(content) = std::fs::read_to_string(&path) {
                let trimmed = content.trim().to_owned();
                if !trimmed.is_empty() {
                    self.local_keys.push(LocalPubKey {
                        name,
                        public_key: trimmed,
                    });
                }
            }
        }
        self.local_keys.sort_by(|a, b| a.name.cmp(&b.name));
    }
}

pub fn view(
    state: &AppState,
    p: &ThemePalette,
    k: &Kit,
    on_intent: fn(&mut AppState, AppIntent),
) -> El {
    let st = &state.network.keys;
    let keys = &state.fleet.ssh_keys;

    let right_controls = row()
        .gap(8.0)
        .center_y()
        .shrink()
        .child(
            theme::secondary_icon_btn("keys-scan-local", UiIcon::Refresh, "Scan ~/.ssh", p)
                .on_press(|app: &mut AppState| {
                    app.network.keys.scan_local_ssh_dir();
                }),
        )
        .child(
            theme::secondary_icon_btn("keys-gen-toggle", UiIcon::KeyRound, "Generate Key Pair", p)
                .on_press(|app: &mut AppState| {
                    let s = &mut app.network.keys;
                    s.gen_open = !s.gen_open;
                    s.add_open = false;
                    s.gen_error = None;
                }),
        )
        .child(
            theme::primary_icon_btn(
                "keys-add-toggle",
                if st.add_open { UiIcon::X } else { UiIcon::Plus },
                if st.add_open { "Close" } else { "Add SSH Key" },
                p,
            )
            .on_press(|app: &mut AppState| {
                let s = &mut app.network.keys;
                s.add_open = !s.add_open;
                s.gen_open = false;
                s.add_error = None;
            }),
        )
        .child(
            theme::help_link_btn("keys-help", "keys", p).on_press(move |app: &mut AppState| {
                on_intent(app, AppIntent::OpenHelp("keys".to_owned()));
            }),
        );

    let header = theme::page_header(
        UiIcon::Key,
        "SSH Public Keys",
        Some(keys.len().to_string()),
        Some("Manage your SSH public keys for passwordless authentication to your cloud servers."),
        Some(right_controls),
        p,
    )
    .key("keys-header");

    let mut page = col()
        .key("keys-page")
        .w_full()
        .h_full()
        .min_h(0.0)
        .scroll(rune::ScrollSpec::default())
        .padding(18.0)
        .gap(12.0)
        .fill(p.bg)
        .child(header);

    // Generate Key Pair Dialog (inline panel calling system ssh-keygen via async_io)
    if st.gen_open {
        let mut gcard = theme::card(p)
            .key("keys-gen-dialog")
            .gap(8.0)
            .child(text("Generate Key Pair").font(type_::LABEL).color(p.text))
            .child(
                text("The private key is saved to ~/.ssh on this device and never leaves it. Only the public key is added to your account.")
                    .font(k.ty.small)
                    .color(p.text_muted)
                    .wrap(),
            );
        if let Some(err) = &st.gen_error {
            gcard = gcard.child(theme::error_banner("Invalid key name", Some(err), p));
        }
        gcard = gcard
            .child(
                row()
                    .w_full()
                    .gap(8.0)
                    .flex_wrap()
                    .child(
                        col()
                            .grow(1.0)
                            .min_w(180.0)
                            .gap(2.0)
                            .child(text("Name").font(k.ty.small).color(p.text_muted))
                            .child(
                                TextInput::new(&st.gen_name)
                                    .placeholder("bldesk-ed25519")
                                    .width(None)
                                    .on_edit(|app: &mut AppState| &mut app.network.keys.gen_name)
                                    .build(k)
                                    .key("keys-gen-name"),
                            ),
                    )
                    .child(
                        col()
                            .grow(1.0)
                            .min_w(180.0)
                            .gap(2.0)
                            .child(
                                text("Comment (optional)")
                                    .font(k.ty.small)
                                    .color(p.text_muted),
                            )
                            .child(
                                TextInput::new(&st.gen_comment)
                                    .placeholder("me@workstation")
                                    .width(None)
                                    .on_edit(|app: &mut AppState| &mut app.network.keys.gen_comment)
                                    .build(k)
                                    .key("keys-gen-comment"),
                            ),
                    ),
            )
            .child(
                row()
                    .w_full()
                    .gap(8.0)
                    .justify_end()
                    .child(
                        Button::new("Cancel")
                            .variant(ButtonVariant::Ghost)
                            .control_size(ControlSize::Small)
                            .on_press(|app: &mut AppState| app.network.keys.gen_open = false)
                            .build(k),
                    )
                    .child(
                        Button::new("Generate")
                            .variant(ButtonVariant::Contrast)
                            .control_size(ControlSize::Small)
                            .on_press(move |app: &mut AppState| {
                                let name = app.network.keys.gen_name.text.trim().to_owned();
                                let comment = app.network.keys.gen_comment.text.trim().to_owned();
                                if let Err(e) = validate_key_name(&name) {
                                    app.network.keys.gen_error = Some(e);
                                    return;
                                }
                                app.network.keys.gen_open = false;
                                app.network.keys.gen_error = None;
                                on_intent(app, AppIntent::GenerateKeyPair { name, comment });
                            })
                            .build(k)
                            .key("keys-gen-submit"),
                    ),
            );
        page = page.child(gcard);
    }

    // Add Key Form
    if st.add_open {
        let mut acard = theme::card(p)
            .key("keys-add-form")
            .gap(8.0)
            .child(text("Add Public SSH Key").font(type_::LABEL).color(p.text));
        if let Some(err) = &st.add_error {
            acard = acard.child(theme::error_banner("Invalid SSH key", Some(err), p));
        }
        acard = acard
            .child(
                col()
                    .w_full()
                    .gap(2.0)
                    .child(text("Key Name").font(k.ty.small).color(p.text_muted))
                    .child(
                        TextInput::new(&st.new_name)
                            .placeholder("e.g. Workstation")
                            .width(None)
                            .on_edit(|app: &mut AppState| &mut app.network.keys.new_name)
                            .build(k)
                            .key("keys-add-name"),
                    ),
            )
            .child(
                col()
                    .w_full()
                    .gap(2.0)
                    .child(
                        text("Public Key (ssh-ed25519 or ssh-rsa)")
                            .font(k.ty.small)
                            .color(p.text_muted),
                    )
                    .child(
                        TextInput::new(&st.new_pubkey)
                            .placeholder("ssh-ed25519 AAAAC3NzaC1lZDI1NTE5...")
                            .width(None)
                            .on_edit(|app: &mut AppState| &mut app.network.keys.new_pubkey)
                            .build(k)
                            .key("keys-add-pubkey"),
                    ),
            )
            .child(
                Switch::new(st.new_default)
                    .label("Select this SSH Key for all new Cloud Server Installations")
                    .on_toggle(|app: &mut AppState| {
                        app.network.keys.new_default = !app.network.keys.new_default;
                    })
                    .build(k),
            )
            .child(
                row()
                    .w_full()
                    .gap(8.0)
                    .justify_end()
                    .child(
                        Button::new("Cancel")
                            .variant(ButtonVariant::Ghost)
                            .control_size(ControlSize::Small)
                            .on_press(|app: &mut AppState| app.network.keys.add_open = false)
                            .build(k),
                    )
                    .child(
                        Button::new("Save SSH Key")
                            .variant(ButtonVariant::Contrast)
                            .control_size(ControlSize::Small)
                            .on_press(move |app: &mut AppState| {
                                let name = app.network.keys.new_name.text.trim().to_owned();
                                let pubkey = app.network.keys.new_pubkey.text.trim().to_owned();
                                let default = app.network.keys.new_default;
                                if name.is_empty() || pubkey.is_empty() {
                                    app.network.keys.add_error =
                                        Some("Key name and public key are required.".to_owned());
                                    return;
                                }
                                let profile = app.active_profile_id();
                                let req = ConfirmRequest::new("Add SSH key", &name)
                                    .profile(profile)
                                    .target(ChangeTarget::new(
                                        ChangeTargetKind::SshKey,
                                        None,
                                        &name,
                                    ))
                                    .severity(Severity::Normal)
                                    .changes(vec![FieldChange {
                                        label: "Default for new installations".to_owned(),
                                        from: None,
                                        to: Some(if default { "Yes" } else { "No" }.to_owned()),
                                    }]);
                                app.network.keys.add_open = false;
                                app.network.keys.new_name = TextEdit::new("");
                                app.network.keys.new_pubkey = TextEdit::new("");
                                app.network.keys.new_default = false;
                                on_intent(
                                    app,
                                    AppIntent::OpenConfirm(
                                        req,
                                        PendingMutation::CreateSshKey {
                                            body: SshKeyRequest {
                                                name,
                                                public_key: pubkey,
                                                default: default.then_some(true),
                                            },
                                        },
                                    ),
                                );
                            })
                            .build(k)
                            .key("keys-add-submit"),
                    ),
            );
        page = page.child(acard);
    }

    // Local ~/.ssh auto-discovery card
    if !st.local_keys.is_empty() {
        let mut lcard = theme::card(p).key("keys-local-card").gap(8.0).child(
            text("Discovered in your local ~/.ssh folder")
                .font(type_::LABEL)
                .color(p.text),
        );
        let mut grid = row().w_full().gap(8.0).flex_wrap();
        for lk in &st.local_keys {
            let linked = keys
                .iter()
                .any(|k| k.public_key.trim() == lk.public_key.trim());
            let lk_name = lk.name.clone();
            let lk_pub = lk.public_key.clone();
            let preview: String = lk.public_key.chars().take(28).collect();
            grid = grid.child(
                row()
                    .px(10.0)
                    .py(6.0)
                    .gap(8.0)
                    .center_y()
                    .radius(radius::SM)
                    .fill(p.surface_alt)
                    .border(1.0, p.border_subtle)
                    .child(
                        col()
                            .gap(1.0)
                            .child(text(lk.name.clone()).font(type_::LABEL).color(p.text))
                            .child(
                                text(format!("{preview}…"))
                                    .font(k.ty.mono)
                                    .color(p.text_dim),
                            ),
                    )
                    .child(if linked {
                        Badge::new("Linked").variant(BadgeVariant::Success).build(k)
                    } else {
                        Button::new("Import")
                            .variant(ButtonVariant::Contrast)
                            .control_size(ControlSize::Mini)
                            .on_press(move |app: &mut AppState| {
                                let profile = app.active_profile_id();
                                let req = ConfirmRequest::new("Add SSH key", &lk_name)
                                    .profile(profile)
                                    .target(ChangeTarget::new(
                                        ChangeTargetKind::SshKey,
                                        None,
                                        &lk_name,
                                    ))
                                    .severity(Severity::Normal)
                                    .summary("Imported from ~/.ssh");
                                on_intent(
                                    app,
                                    AppIntent::OpenConfirm(
                                        req,
                                        PendingMutation::CreateSshKey {
                                            body: SshKeyRequest {
                                                name: lk_name.clone(),
                                                public_key: lk_pub.clone(),
                                                default: None,
                                            },
                                        },
                                    ),
                                );
                            })
                            .build(k)
                    }),
            );
        }
        lcard = lcard.child(grid);
        page = page.child(lcard);
    }

    // Account SSH Keys table
    let mut table = col()
        .key("keys-table-card")
        .w_full()
        .radius(radius::MD)
        .fill(p.surface)
        .border(1.0, p.border)
        .child(
            el().w_full()
                .px(12.0)
                .py(8.0)
                .fill(p.surface_alt)
                .border_sides([0.0, 0.0, 1.0, 0.0], p.border_subtle)
                .child(
                    text(format!("Account SSH Keys ({})", keys.len()))
                        .font(type_::LABEL)
                        .color(p.text),
                ),
        );

    if keys.is_empty() {
        table = table.child(
            el().padding(24.0).center().child(
                text("No SSH keys registered in BinaryLane.")
                    .font(k.ty.small)
                    .color(p.text_muted),
            ),
        );
    } else {
        for key in keys {
            let kid = key.id;
            let kname = key.name.clone().unwrap_or_else(|| format!("Key #{kid}"));
            let kpub = key.public_key.clone();
            let kfp = key.fingerprint.clone();
            let is_default = key.default;
            let pub_short: String = kpub.chars().take(34).collect();
            let is_editing = st.editing_id == Some(kid);

            let kname_edit = kname.clone();
            let kname_del = kname.clone();
            let kpub_copy = kpub.clone();

            let mut row_box = col()
                .key(format!("ssh-key-{kid}"))
                .w_full()
                .px(12.0)
                .py(10.0)
                .gap(6.0)
                .border_sides([0.0, 0.0, 1.0, 0.0], p.border_subtle)
                .child(
                    row()
                        .w_full()
                        .gap(10.0)
                        .center_y()
                        .flex_wrap()
                        .child(
                            col()
                                .grow(1.0)
                                .min_w(160.0)
                                .gap(2.0)
                                .child(
                                    row()
                                        .gap(6.0)
                                        .center_y()
                                        .child(
                                            text(kname.clone())
                                                .font(type_::LABEL)
                                                .color(p.link),
                                        )
                                        .child(if is_default {
                                            theme::status_pill(
                                                "Default",
                                                p.success,
                                                p.success_soft,
                                                p.success_border,
                                            )
                                        } else {
                                            el()
                                        }),
                                )
                                .child(text(kfp).font(k.ty.mono).color(p.text_muted))
                                .child(
                                    text(format!("{pub_short}…"))
                                        .font(k.ty.mono)
                                        .color(p.text_dim),
                                ),
                        )
                        .child(
                            theme::secondary_icon_btn(
                                format!("ssh-copy-{kid}"),
                                UiIcon::Copy,
                                "Copy",
                                p,
                            )
                            .on_press(move |app: &mut AppState| {
                                on_intent(
                                    app,
                                    AppIntent::CopyText {
                                        label: "SSH public key".to_owned(),
                                        text: kpub_copy.clone(),
                                    },
                                );
                            }),
                        )
                        .child(
                            Button::new("Edit")
                                .variant(ButtonVariant::Outline)
                                .control_size(ControlSize::Mini)
                                .on_press(move |app: &mut AppState| {
                                    let s = &mut app.network.keys;
                                    s.editing_id = Some(kid);
                                    s.edit_name = TextEdit::new(kname_edit.clone());
                                    s.edit_default = is_default;
                                })
                                .build(k),
                        )
                        .child(
                            Button::new("Delete")
                                .variant(ButtonVariant::Outline)
                                .control_size(ControlSize::Mini)
                                .on_press(move |app: &mut AppState| {
                                    let profile = app.active_profile_id();
                                    let mut req = ConfirmRequest::new("Delete SSH key", &kname_del)
                                        .profile(profile)
                                        .target(ChangeTarget::new(
                                            ChangeTargetKind::SshKey,
                                            Some(TargetId::Number(kid)),
                                            &kname_del,
                                        ))
                                        .severity(Severity::Destructive)
                                        .summary(
                                            "Removes the public key from your BinaryLane account. Servers that already have it installed keep it.",
                                        );
                                    req.confirm_label = Some("Delete key".to_owned());
                                    on_intent(
                                        app,
                                        AppIntent::OpenConfirm(
                                            req,
                                            PendingMutation::DeleteSshKey { key_id: kid },
                                        ),
                                    );
                                })
                                .build(k),
                        ),
                );

            if is_editing {
                let old_name = kname.clone();
                row_box = row_box.child(
                    row()
                        .w_full()
                        .gap(8.0)
                        .center_y()
                        .flex_wrap()
                        .child(
                            TextInput::new(&st.edit_name)
                                .placeholder("Key name")
                                .width(Some(200.0))
                                .on_edit(|app: &mut AppState| &mut app.network.keys.edit_name)
                                .build(k),
                        )
                        .child(
                            Switch::new(st.edit_default)
                                .label("Default for new servers")
                                .on_toggle(|app: &mut AppState| {
                                    app.network.keys.edit_default = !app.network.keys.edit_default;
                                })
                                .build(k),
                        )
                        .child(
                            Button::new("Update")
                                .variant(ButtonVariant::Contrast)
                                .control_size(ControlSize::Mini)
                                .on_press(move |app: &mut AppState| {
                                    let new_name =
                                        app.network.keys.edit_name.text.trim().to_owned();
                                    let new_def = app.network.keys.edit_default;
                                    if new_name.is_empty() {
                                        return;
                                    }
                                    let mut changes = Vec::new();
                                    if new_name != old_name {
                                        changes.push(FieldChange {
                                            label: "Name".to_owned(),
                                            from: Some(old_name.clone()),
                                            to: Some(new_name.clone()),
                                        });
                                    }
                                    if new_def != is_default {
                                        changes.push(FieldChange {
                                            label: "Default for new installations".to_owned(),
                                            from: Some(
                                                if is_default { "Yes" } else { "No" }.to_owned(),
                                            ),
                                            to: Some(if new_def { "Yes" } else { "No" }.to_owned()),
                                        });
                                    }
                                    app.network.keys.editing_id = None;
                                    if changes.is_empty() {
                                        return;
                                    }
                                    let profile = app.active_profile_id();
                                    let mut req = ConfirmRequest::new("Edit SSH key", &old_name)
                                        .profile(profile)
                                        .target(ChangeTarget::new(
                                            ChangeTargetKind::SshKey,
                                            Some(TargetId::Number(kid)),
                                            &old_name,
                                        ))
                                        .severity(Severity::Normal)
                                        .changes(changes);
                                    req.confirm_label = Some("Update key".to_owned());
                                    on_intent(
                                        app,
                                        AppIntent::OpenConfirm(
                                            req,
                                            PendingMutation::UpdateSshKey {
                                                key_id: kid,
                                                body: UpdateSshKeyRequest {
                                                    name: new_name,
                                                    default: (new_def != is_default)
                                                        .then_some(new_def),
                                                },
                                            },
                                        ),
                                    );
                                })
                                .build(k),
                        )
                        .child(
                            Button::new("Cancel")
                                .variant(ButtonVariant::Ghost)
                                .control_size(ControlSize::Mini)
                                .on_press(|app: &mut AppState| app.network.keys.editing_id = None)
                                .build(k),
                        ),
                );
            }
            table = table.child(row_box);
        }
    }

    page.child(table)
}
