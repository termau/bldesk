//! API Token Vault & Profile Switcher modal (port of BLDesk's `AuthModal.tsx`).
//!
//! Security invariants:
//! - Live-validates tokens against `GET /v2/account` off the UI thread before saving.
//! - Stores tokens via OS keyring (`Credentials::system()`) off the UI thread.
//! - Refuses unencrypted fallback unless the user explicitly opts in, and clearly labels
//!   unencrypted/unreadable profiles.
//! - Renders strictly inside `@app-shell`'s shared `Modal` overlay shell.

use bldesk_core::api::client::BinaryLaneClient;
use bldesk_core::confirm::{ChangeTarget, ChangeTargetKind, ConfirmRequest, Severity};
use bldesk_core::storage::TokenStatus;
use rune::tok::{radius, type_};
use rune::{Cursor, El, TextEdit, col, el, row, spacer, text};
use rune_kit::{Kit, Switch, TextInput};

use crate::icons::{UiIcon, logo_full_el, ui_icon};
use crate::state::{AppIntent, AppState, PendingMutation};
use crate::theme::{ThemePalette, danger_btn, primary_btn, secondary_btn, status_pill};

/// Modal state for the API Token Vault.
#[derive(Default)]
pub struct AuthState {
    pub is_open: bool,
    pub profile_name: TextEdit,
    pub token_input: TextEdit,
    pub is_default: bool,
    pub is_validating: bool,
    pub error_msg: Option<String>,
    pub success_msg: Option<String>,
    /// Existing profile `(id, name)` when replacing its API key.
    pub updating: Option<(String, String)>,
    /// Shown only after the OS keyring reports unavailable / refused save.
    pub encryption_unavailable: bool,
    pub allow_unencrypted: bool,
    /// Staged validated profile waiting for keyring save or explicit unencrypted opt-in.
    pub pending_save: Option<PendingProfileSave>,
}

#[derive(Clone, Debug)]
pub struct PendingProfileSave {
    pub profile_id: Option<String>,
    pub name: String,
    pub email: Option<String>,
    pub token: String,
    pub is_default: bool,
}

impl AuthState {
    pub fn open(&mut self, has_profiles: bool) {
        self.is_open = true;
        self.is_default = !has_profiles;
        self.error_msg = None;
        self.success_msg = None;
        self.updating = None;
        self.pending_save = None;
    }

    pub fn close(&mut self) {
        self.is_open = false;
        self.error_msg = None;
        self.success_msg = None;
        self.is_validating = false;
        self.updating = None;
        self.token_input = TextEdit::new("").secure();
        self.pending_save = None;
    }

    pub fn start_replace(&mut self, id: String, name: String) {
        self.updating = Some((id, name));
        self.token_input = TextEdit::new("").secure();
        self.error_msg = None;
        self.success_msg = None;
        self.encryption_unavailable = false;
        self.allow_unencrypted = false;
    }
}

/// Validates a BinaryLane PAT against `GET /v2/account` synchronously (call from a background thread).
pub fn validate_token_blocking(base_url: &str, token: &str) -> Result<Option<String>, String> {
    let client = BinaryLaneClient::new(token).with_base_url(base_url);
    match client.get_account() {
        Ok(account) => Ok(Some(account.email)),
        Err(e) => Err(format!(
            "API token verification failed. Please ensure the token is active and has correct permissions. ({e})"
        )),
    }
}

/// Renders the inner body of the shared `Modal` for the API Token Vault.
pub fn view_modal_body(
    s: &AppState,
    p: &ThemePalette,
    k: &Kit,
    on_intent: fn(&mut AppState, AppIntent),
) -> El {
    let auth = &s.shell.auth;
    let mut body = col()
        .key("auth-modal-body")
        .w_full()
        .padding(18.0)
        .gap(16.0)
        .child(
            row()
                .w_full()
                .gap(12.0)
                .center_y()
                .child(logo_full_el(28.0))
                .child(
                    col()
                        .gap(1.0)
                        .child(
                            text("API Token Vault")
                                .font(crate::theme::font::CARD_TITLE)
                                .color(p.text),
                        )
                        .child(
                            text("Tokens are encrypted in your operating system keyring.")
                                .font(crate::theme::font::SMALL)
                                .color(p.text_muted),
                        ),
                ),
        );

    // Configured accounts list
    if !s.profiles.is_empty() {
        let mut list = col().w_full().gap(6.0).child(
            text("Configured Accounts")
                .font(type_::LABEL)
                .color(p.text_muted),
        );

        for prof in &s.profiles {
            let is_active = s.active_profile.as_ref().is_some_and(|a| a.id == prof.id);
            let prof_id = prof.id.clone();
            let prof_id_rep = prof.id.clone();
            let prof_name_rep = prof.name.clone();
            let prof_name_del = prof.name.clone();
            let prof_id_del = prof.id.clone();

            let mut meta = col().grow(1.0).shrink().gap(2.0).child(
                text(prof.name.clone())
                    .font(type_::LABEL)
                    .color(if is_active { p.accent } else { p.text }),
            );
            if let Some(email) = &prof.email {
                meta = meta.child(text(email.clone()).font(type_::LABEL).color(p.text_muted));
            }
            match prof.token_status {
                TokenStatus::Unencrypted => {
                    meta = meta.child(
                        text("Token not encrypted")
                            .font(type_::LABEL)
                            .color(p.warning)
                            .help("Saved without encryption because this system had no working keyring. Replace the token once a keyring is available to encrypt it."),
                    );
                }
                TokenStatus::Unreadable => {
                    meta = meta.child(
                        text("Token needs re-entering")
                            .font(type_::LABEL)
                            .color(p.danger)
                            .help("The token could not be decrypted, for example because the keyring is locked or was replaced. Use the replace button to enter it again."),
                    );
                }
                TokenStatus::Encrypted => {}
            }

            let mut actions = row().gap(6.0).center_y().shrink();
            if is_active {
                actions = actions.child(
                    row()
                        .gap(4.0)
                        .center_y()
                        .child(ui_icon(UiIcon::ShieldCheck, 14.0, p.success))
                        .child(status_pill(
                            "Active",
                            p.success,
                            p.success_soft,
                            p.success_border,
                        )),
                );
            }
            actions = actions
                .child(
                    secondary_btn(format!("auth-replace-{}", prof.id), "Replace", p).on_press(
                        move |st: &mut AppState| {
                            st.shell
                                .auth
                                .start_replace(prof_id_rep.clone(), prof_name_rep.clone());
                        },
                    ),
                )
                .child(
                    danger_btn(format!("auth-delete-{}", prof.id), "Remove", p).on_press(
                        move |st: &mut AppState| {
                            let req = ConfirmRequest::new("Remove account profile", prof_name_del.clone())
                                .target(ChangeTarget::new(
                                    ChangeTargetKind::Account,
                                    None,
                                    prof_name_del.clone(),
                                ))
                                .summary("The saved API token for this profile is deleted from the vault. You will need to re-enter it to use the account again.")
                                .severity(Severity::Destructive)
                                .log(false);
                            let mut req = req;
                            req.confirm_label = Some("Remove profile".to_owned());
                            // Route through the shared ConfirmDialog; shell executes profile delete on confirm.
                            st.shell.pending_delete_profile_id = Some(prof_id_del.clone());
                            on_intent(
                                st,
                                AppIntent::OpenConfirm(req, PendingMutation::LocalOnly { tag_action: None }),
                            );
                        },
                    ),
                );

            let card_row = row()
                .key(format!("auth-profile-{}", prof.id))
                .w_full()
                .padding(10.0)
                .gap(10.0)
                .center_y()
                .radius(radius::SM)
                .fill(if is_active {
                    p.accent_soft
                } else {
                    p.surface_alt
                })
                .border(1.0, if is_active { p.accent } else { p.border })
                .child(
                    el().key(format!("auth-select-{}", prof.id))
                        .role("button")
                        .label(format!("Switch to account {}", prof.name))
                        .focusable(true)
                        .press_on_return()
                        .cursor(Cursor::Pointer)
                        .grow(1.0)
                        .shrink()
                        .on_press(move |st: &mut AppState| {
                            crate::shell::switch_profile(st, &prof_id);
                        })
                        .child(meta),
                )
                .child(actions);

            list = list.child(card_row);
        }

        body = body.child(list);
    }

    // Replace banner
    if let Some((_, ref name)) = auth.updating {
        let banner = row()
            .key("auth-updating-banner")
            .w_full()
            .padding(10.0)
            .gap(8.0)
            .center_y()
            .radius(radius::SM)
            .fill(p.accent_soft)
            .border(1.0, p.accent)
            .child(
                text(format!(
                    "Replacing the API key for {name}. The profile keeps its name and stays in place."
                ))
                .font(type_::LABEL)
                .color(p.accent)
                .grow(1.0)
                .shrink()
                .wrap(),
            )
            .child(
                secondary_btn("auth-cancel-replace", "Cancel", p).on_press(|st: &mut AppState| {
                    st.shell.auth.updating = None;
                }),
            );
        body = body.child(banner);
    }

    // Add / Replace token form
    let heading = if auth.updating.is_some() {
        "Replace API Token"
    } else {
        "Add BinaryLane API Token"
    };

    let form_head = row()
        .w_full()
        .center_y()
        .child(text(heading).font(type_::LABEL).color(p.text_muted))
        .child(spacer())
        .child(
            el().key("auth-open-mpanel-tokens")
                .role("link")
                .label("Generate in mPanel")
                .focusable(true)
                .press_on_return()
                .cursor(Cursor::Pointer)
                .on_press(move |st: &mut AppState| {
                    on_intent(
                        st,
                        AppIntent::OpenExternalUrl(
                            "https://home.binarylane.com.au/api-info".to_owned(),
                        ),
                    );
                })
                .child(text("Generate in mPanel").font(type_::LABEL).color(p.link)),
        );

    let mut form = col()
        .w_full()
        .gap(10.0)
        .pt(8.0)
        .child(el().w_full().h(1.0).fill(p.border_subtle))
        .child(form_head);

    if auth.updating.is_none() {
        form = form.child(
            col()
                .w_full()
                .gap(4.0)
                .child(
                    text("Account Label (optional)")
                        .font(type_::LABEL)
                        .color(p.text_muted),
                )
                .child(
                    TextInput::new(&auth.profile_name)
                        .placeholder("e.g. Production / Personal")
                        .width(None)
                        .on_edit(|st: &mut AppState| &mut st.shell.auth.profile_name)
                        .build(k)
                        .key("auth-label-input"),
                ),
        );
    }

    form = form
        .child(
            col()
                .w_full()
                .gap(4.0)
                .child(
                    text("API Token Secret")
                        .font(type_::LABEL)
                        .color(p.text_muted),
                )
                .child(
                    TextInput::new(&auth.token_input)
                        .placeholder("Paste API token secret...")
                        .width(None)
                        .on_edit(|st: &mut AppState| &mut st.shell.auth.token_input)
                        .build(k)
                        .key("auth-token-input"),
                ),
        )
        .child(
            row().w_full().gap(8.0).center_y().child(
                Switch::new(auth.is_default)
                    .label("Set as default active profile")
                    .on_toggle(|st: &mut AppState| {
                        st.shell.auth.is_default = !st.shell.auth.is_default;
                    })
                    .build(k)
                    .key("auth-default-switch"),
            ),
        );

    if auth.encryption_unavailable {
        form = form.child(
            row()
                .key("auth-unencrypted-opt-in")
                .w_full()
                .padding(10.0)
                .gap(8.0)
                .center_y()
                .radius(radius::SM)
                .fill(p.warning_soft)
                .border(1.0, p.warning.alpha(0.5))
                .child(
                    Switch::new(auth.allow_unencrypted)
                        .label("Save this token without encryption on this device")
                        .on_toggle(|st: &mut AppState| {
                            st.shell.auth.allow_unencrypted = !st.shell.auth.allow_unencrypted;
                        })
                        .build(k)
                        .key("auth-unencrypted-switch"),
                ),
        );
    }

    if let Some(err) = &auth.error_msg {
        form = form.child(
            el().key("auth-error")
                .role("alert")
                .w_full()
                .padding(8.0)
                .radius(radius::SM)
                .fill(p.danger_soft)
                .border(1.0, p.danger.alpha(0.5))
                .child(text(err.clone()).font(type_::LABEL).color(p.danger).wrap()),
        );
    }

    if let Some(ok) = &auth.success_msg {
        form = form.child(
            el().key("auth-success")
                .role("status")
                .w_full()
                .padding(8.0)
                .radius(radius::SM)
                .fill(p.success_soft)
                .border(1.0, p.success.alpha(0.5))
                .child(text(ok.clone()).font(type_::LABEL).color(p.success).wrap()),
        );
    }

    let submit_label = if auth.is_validating {
        "Verifying Live Token..."
    } else if auth.encryption_unavailable && auth.allow_unencrypted {
        "Save Token Without Encryption"
    } else {
        "Save & Encrypt Token"
    };

    let submit_btn = primary_btn("auth-submit-btn", submit_label, p).w_full();
    let submit_btn = if auth.is_validating {
        submit_btn.opacity(0.55)
    } else {
        submit_btn.on_press(|st: &mut AppState| {
            if !st.shell.auth.is_validating {
                submit_token(st);
            }
        })
    };
    form = form.child(submit_btn);

    body.child(form)
}

/// Validates input fields locally, then kicks off live `GET /v2/account` validation off the UI thread.
pub fn submit_token(s: &mut AppState) {
    s.shell.auth.error_msg = None;
    s.shell.auth.success_msg = None;

    let clean_token = s.shell.auth.token_input.text.trim().to_owned();
    if clean_token.is_empty() {
        s.shell.auth.error_msg = Some("Please enter a valid BinaryLane API token.".to_owned());
        return;
    }

    if s.shell.auth.updating.is_none() {
        let wanted = s.shell.auth.profile_name.text.trim().to_ascii_lowercase();
        if !wanted.is_empty()
            && let Some(clash) = s
                .profiles
                .iter()
                .find(|p| p.name.trim().to_ascii_lowercase() == wanted)
        {
            s.shell.auth.error_msg = Some(format!(
                "A profile named \"{}\" already exists. Use the update action on that profile to replace its API key.",
                clash.name
            ));
            return;
        }
    }

    // If we already validated this token and the user explicitly opted into unencrypted storage,
    // persist immediately without re-hitting `/v2/account`.
    if s.shell.auth.encryption_unavailable
        && s.shell.auth.allow_unencrypted
        && let Some(pending) = s.shell.auth.pending_save.take()
    {
        crate::shell::persist_profile(s, pending, true);
        return;
    }

    s.shell.auth.is_validating = true;
    let base_url = s.api_base_url.clone();
    let updating = s.shell.auth.updating.clone();
    let raw_label = s.shell.auth.profile_name.text.trim().to_owned();
    let is_default = s.shell.auth.is_default;
    let tx = s.shell.auth_tx.clone();
    std::thread::spawn(move || {
        let res = validate_token_blocking(&base_url, &clean_token).map(|email| {
            let name = updating
                .as_ref()
                .map(|(_, n)| n.clone())
                .filter(|n| !n.is_empty())
                .or_else(|| (!raw_label.is_empty()).then_some(raw_label))
                .or_else(|| email.clone())
                .unwrap_or_else(|| "BinaryLane Account".to_owned());
            PendingProfileSave {
                profile_id: updating.map(|(id, _)| id),
                name,
                email,
                token: clean_token,
                is_default,
            }
        });
        let _ = tx.send(res);
    });
}
