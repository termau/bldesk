//! Account Details (`AccountOverview.tsx`) & Usage, Billing & Invoices (`BillingOverview.tsx`).
//!
//! Strictly read-only API fields, honest `—` placeholders when figures are absent (never `$0`),
//! email verification / 2FA warnings, unpaid/payment-failed alert banner, paginated invoices
//! table with status badges, and external mPanel links.

use bldesk_core::api::schema::{AccountStatus, PaymentMethod};
use rune::tok::{radius, type_};
use rune::{Color, Cursor, El, col, el, row, spacer, text};

use crate::icons::UiIcon;
use crate::state::{AppIntent, AppState};
use crate::theme::{self, ThemePalette};

const MPANEL_URL: &str = "https://home.binarylane.com.au";
const INVOICES_PER_PAGE: usize = 20;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BillingTab {
    #[default]
    Pending,
    Invoices,
    Payment,
}

#[derive(Default)]
pub struct BillingViewState {
    pub tab: BillingTab,
    pub page: usize,
}

fn payment_label(m: PaymentMethod) -> &'static str {
    match m {
        PaymentMethod::CreditCard => "Credit card",
        PaymentMethod::Paypal => "PayPal",
    }
}

fn account_status_pill(status: AccountStatus, p: &ThemePalette) -> El {
    match status {
        AccountStatus::Active => {
            theme::status_pill("Active", p.success, p.success_soft, p.success_border)
        }
        AccountStatus::Incomplete => {
            theme::status_pill("Incomplete", p.warning, p.warning_soft, p.warning_border)
        }
        AccountStatus::Warning => {
            theme::status_pill("Warning", p.warning, p.warning_soft, p.warning_border)
        }
        AccountStatus::Locked => {
            theme::status_pill("Locked", p.danger, p.danger_soft, p.danger_border)
        }
    }
}

fn external_link_row(
    key: &'static str,
    icon: UiIcon,
    label: &'static str,
    url: String,
    p: &ThemePalette,
    on_intent: fn(&mut AppState, AppIntent),
) -> El {
    row()
        .key(key)
        .role("link")
        .label(label)
        .focusable(true)
        .press_on_return()
        .cursor(Cursor::Pointer)
        .w_full()
        .py(7.0)
        .gap(8.0)
        .center_y()
        .radius(4.0)
        .hover_fill(p.hover)
        .on_press(move |app: &mut AppState| {
            on_intent(app, AppIntent::OpenExternalUrl(url.clone()));
        })
        .child(crate::icons::ui_icon(icon, 14.0, p.text_muted))
        .child(text(label).font(theme::font::BODY).color(p.link))
        .child(spacer())
        .child(crate::icons::ui_icon(
            UiIcon::ExternalLink,
            12.0,
            p.text_dim,
        ))
}

fn inline_link_btn(
    key: &'static str,
    label: &'static str,
    url: String,
    p: &ThemePalette,
    on_intent: fn(&mut AppState, AppIntent),
) -> El {
    row()
        .key(key)
        .role("link")
        .label(label)
        .focusable(true)
        .press_on_return()
        .cursor(Cursor::Pointer)
        .gap(4.0)
        .center_y()
        .shrink()
        .on_press(move |app: &mut AppState| {
            on_intent(app, AppIntent::OpenExternalUrl(url.clone()));
        })
        .child(text(label).font(theme::font::SMALL).color(p.link))
        .child(crate::icons::ui_icon(UiIcon::ExternalLink, 11.0, p.link))
}

pub fn view_account(
    state: &AppState,
    p: &ThemePalette,
    on_intent: fn(&mut AppState, AppIntent),
) -> El {
    let account = state.fleet.account.as_ref();
    let balance = state.fleet.balance.as_ref();

    let header = theme::page_header(
        UiIcon::UserCircle,
        "Account Details",
        None,
        Some("Account status and security, as reported by the BinaryLane API."),
        Some(theme::help_link_btn("account-help", "account", p).on_press(
            move |app: &mut AppState| {
                on_intent(app, AppIntent::OpenHelp("account".to_owned()));
            },
        )),
        p,
    )
    .key("account-header");

    let mut page = col()
        .key("account-page")
        .w_full()
        .h_full()
        .min_h(0.0)
        .scroll(rune::ScrollSpec::default())
        .padding(18.0)
        .gap(14.0)
        .fill(p.bg)
        .child(header);

    if let Some(acct) = account {
        if !acct.email_verified {
            page = page.child(
                row()
                    .role("alert")
                    .w_full()
                    .padding(10.0)
                    .radius(radius::SM)
                    .fill(p.warning_soft)
                    .border(1.0, p.warning.alpha(0.45))
                    .child(
                        text("Email address is unverified. Unverified accounts may be subject to restrictions.")
                            .font(type_::LABEL)
                            .color(p.warning)
                            .wrap(),
                    ),
            );
        }
        if !acct.two_factor_authentication_enabled {
            page = page.child(
                row()
                    .role("alert")
                    .w_full()
                    .padding(10.0)
                    .radius(radius::SM)
                    .fill(p.warning_soft)
                    .border(1.0, p.warning.alpha(0.45))
                    .child(
                        text("Two-factor authentication is not enabled. Enable an authenticator app in mPanel to protect your account.")
                            .font(type_::LABEL)
                            .color(p.warning)
                            .wrap(),
                    ),
            );
        }
    }

    let tax_str = account
        .map(|a| match a.tax_code.fixed_percent {
            Some(pct) => format!("{} ({pct}%)", a.tax_code.name),
            None => a.tax_code.name.clone(),
        })
        .unwrap_or_else(|| "—".to_owned());

    let account_card = theme::card(p)
        .key("account-card")
        .gap(8.0)
        .child(
            row()
                .w_full()
                .pb(8.0)
                .gap(8.0)
                .center_y()
                .border_sides([0.0, 0.0, 1.0, 0.0], p.border_subtle)
                .child(crate::icons::ui_icon(UiIcon::UserCircle, 15.0, p.link))
                .child(text("Account").font(theme::font::CARD_TITLE).color(p.text)),
        )
        .child(theme::key_value_row(
            "Email",
            account.map(|a| a.email.as_str()).unwrap_or("—"),
            p,
        ))
        .child(
            row()
                .w_full()
                .justify_between()
                .center_y()
                .py(4.0)
                .child(
                    text("Email verified")
                        .font(type_::LABEL)
                        .color(p.text_muted),
                )
                .child(match account.map(|a| a.email_verified) {
                    Some(true) => {
                        theme::status_pill("Verified", p.success, p.success_soft, p.success_border)
                    }
                    Some(false) => theme::status_pill(
                        "Unverified",
                        p.warning,
                        p.warning_soft,
                        p.warning_border,
                    ),
                    None => text("—").font(type_::BODY).color(p.text_dim),
                }),
        )
        .child(
            row()
                .w_full()
                .justify_between()
                .center_y()
                .py(4.0)
                .child(text("Status").font(type_::LABEL).color(p.text_muted))
                .child(match account {
                    Some(a) => account_status_pill(a.status, p),
                    None => text("—").font(type_::BODY).color(p.text_dim),
                }),
        )
        .child(theme::key_value_row("Tax code", tax_str, p))
        .child(theme::key_value_row(
            "Additional IPv4 limit",
            account
                .map(|a| a.additional_ipv4_limit.to_string())
                .unwrap_or_else(|| "—".to_owned()),
            p,
        ))
        .child(
            row()
                .w_full()
                .pt(8.0)
                .gap(6.0)
                .center_y()
                .flex_wrap()
                .border_sides([1.0, 0.0, 0.0, 0.0], p.border_subtle)
                .child(
                    text("Name, organisation, phone and address are managed on the web.")
                        .font(theme::font::SMALL)
                        .color(p.text_dim),
                )
                .child(inline_link_btn(
                    "acct-mpanel-contact",
                    "Update contact information",
                    format!("{MPANEL_URL}/account"),
                    p,
                    on_intent,
                )),
        );

    let security_card = theme::card(p)
        .key("account-security-card")
        .gap(6.0)
        .child(
            row()
                .w_full()
                .pb(8.0)
                .gap(8.0)
                .center_y()
                .border_sides([0.0, 0.0, 1.0, 0.0], p.border_subtle)
                .child(crate::icons::ui_icon(
                    UiIcon::ShieldCheck,
                    15.0,
                    p.success,
                ))
                .child(text("Security").font(theme::font::CARD_TITLE).color(p.text)),
        )
        .child(
            row()
                .w_full()
                .justify_between()
                .center_y()
                .py(6.0)
                .child(
                    text("Two-factor auth")
                        .font(type_::LABEL)
                        .color(p.text_muted),
                )
                .child(match account.map(|a| a.two_factor_authentication_enabled) {
                    Some(true) => {
                        theme::status_pill("Enabled", p.success, p.success_soft, p.success_border)
                    }
                    Some(false) => theme::status_pill(
                        "Not enabled",
                        p.warning,
                        p.warning_soft,
                        p.warning_border,
                    ),
                    None => text("—").font(type_::BODY).color(p.text_dim),
                }),
        )
        .child(el().w_full().h(1.0).fill(p.border_subtle))
        .child(external_link_row(
            "acct-sec-2fa",
            UiIcon::Lock,
            "Configure authenticator app",
            format!("{MPANEL_URL}/account"),
            p,
            on_intent,
        ))
        .child(external_link_row(
            "acct-sec-pw",
            UiIcon::KeyRound,
            "Change password",
            format!("{MPANEL_URL}/account"),
            p,
            on_intent,
        ))
        .child(external_link_row(
            "acct-sec-tokens",
            UiIcon::Key,
            "Manage API access tokens",
            format!("{MPANEL_URL}/api-info"),
            p,
            on_intent,
        ))
        .child(external_link_row(
            "acct-sec-news",
            UiIcon::List,
            "Newsletter options",
            format!("{MPANEL_URL}/account"),
            p,
            on_intent,
        ))
        .child(
            col()
                .w_full()
                .pt(8.0)
                .gap(4.0)
                .border_sides([1.0, 0.0, 0.0, 0.0], p.border_subtle)
                .child(
                    text("Authenticator, password, API tokens and newsletter settings are managed on the web.")
                        .font(theme::font::SMALL)
                        .color(p.text_dim)
                        .wrap(),
                )
                .child(inline_link_btn(
                    "acct-sec-settings-link",
                    "Update account settings",
                    format!("{MPANEL_URL}/account"),
                    p,
                    on_intent,
                )),
        );

    let methods_str = account
        .map(|a| {
            if a.configured_payment_methods.is_empty() {
                "None configured".to_owned()
            } else {
                a.configured_payment_methods
                    .iter()
                    .copied()
                    .map(payment_label)
                    .collect::<Vec<_>>()
                    .join(", ")
            }
        })
        .unwrap_or_else(|| "—".to_owned());

    let payment_card = theme::card(p)
        .key("account-payment-card")
        .gap(8.0)
        .child(
            row()
                .w_full()
                .pb(8.0)
                .gap(8.0)
                .center_y()
                .border_sides([0.0, 0.0, 1.0, 0.0], p.border_subtle)
                .child(crate::icons::ui_icon(UiIcon::Receipt, 15.0, p.link))
                .child(text("Payment").font(theme::font::CARD_TITLE).color(p.text)),
        )
        .child(
            row()
                .w_full()
                .justify_between()
                .center_y()
                .py(4.0)
                .child(
                    text("Configured methods")
                        .font(type_::LABEL)
                        .color(p.text_muted),
                )
                .child(theme::status_pill(
                    methods_str,
                    p.link,
                    p.accent_soft,
                    p.info_border,
                )),
        )
        .child(
            row()
                .w_full()
                .justify_between()
                .center_y()
                .py(4.0)
                .child(
                    text("Available credit")
                        .font(type_::LABEL)
                        .color(p.text_muted),
                )
                .child(
                    text(
                        balance
                            .map(|b| format!("${:.2}", b.available_credit))
                            .unwrap_or_else(|| "—".to_owned()),
                    )
                    .font(type_::MONO_CAPTION)
                    .color(p.success),
                ),
        )
        .child(
            row()
                .w_full()
                .justify_between()
                .center_y()
                .py(4.0)
                .child(
                    text("Unbilled charges")
                        .font(type_::LABEL)
                        .color(p.text_muted),
                )
                .child(
                    text(
                        balance
                            .map(|b| format!("${:.2}", b.unbilled_total))
                            .unwrap_or_else(|| "—".to_owned()),
                    )
                    .font(type_::MONO_CAPTION)
                    .color(p.text),
                ),
        )
        .child(
            row()
                .w_full()
                .pt(8.0)
                .gap(6.0)
                .center_y()
                .flex_wrap()
                .border_sides([1.0, 0.0, 0.0, 0.0], p.border_subtle)
                .child(
                    text("Payment methods are managed on the web.")
                        .font(theme::font::SMALL)
                        .color(p.text_dim),
                )
                .child(inline_link_btn(
                    "acct-mpanel-pay",
                    "Change billing details",
                    format!("{MPANEL_URL}/billing/payment-details"),
                    p,
                    on_intent,
                )),
        );

    page.child(
        row()
            .w_full()
            .gap(14.0)
            .flex_wrap()
            .child(
                col()
                    .grow(1.15)
                    .min_w(300.0)
                    .gap(14.0)
                    .child(account_card)
                    .child(payment_card),
            )
            .child(col().grow(1.0).min_w(280.0).gap(14.0).child(security_card)),
    )
}

pub fn view_billing(
    state: &AppState,
    p: &ThemePalette,
    on_intent: fn(&mut AppState, AppIntent),
) -> El {
    let st = &state.network.billing;
    let balance = state.fleet.balance.as_ref();
    let unpaid = &state.fleet.unpaid_invoices;
    let invoices = &state.fleet.invoices;
    let account = state.fleet.account.as_ref();

    let total_alloc_gb: i64 = state
        .fleet
        .data_usage
        .values()
        .map(|u| u.transfer_gigabytes)
        .sum();
    let total_used_gb: f64 = state
        .fleet
        .data_usage
        .values()
        .map(|u| u.current_transfer_usage_gigabytes)
        .sum();
    let has_usage = !state.fleet.data_usage.is_empty();

    let header = theme::page_header(
        UiIcon::Receipt,
        "Usage, Billing & Invoices",
        None,
        Some("Real-time account balance, pooled bandwidth, and tax invoice history."),
        Some(theme::help_link_btn("billing-help", "billing", p).on_press(
            move |app: &mut AppState| {
                on_intent(app, AppIntent::OpenHelp("billing".to_owned()));
            },
        )),
        p,
    )
    .key("billing-header");

    let mut page = col()
        .key("billing-page")
        .w_full()
        .h_full()
        .min_h(0.0)
        .scroll(rune::ScrollSpec::default())
        .padding(18.0)
        .gap(14.0)
        .fill(p.bg)
        .child(header);

    // Unpaid / payment-failed alert banner
    if !unpaid.is_empty() {
        let total_unpaid: f64 = unpaid.iter().map(|i| i.amount).sum();
        page = page.child(
            row()
                .key("billing-unpaid-alert")
                .role("alert")
                .w_full()
                .padding(12.0)
                .gap(10.0)
                .center_y()
                .radius(radius::MD)
                .fill(p.warning_soft)
                .border(1.0, p.warning.alpha(0.55))
                .child(
                    col()
                        .grow(1.0)
                        .gap(2.0)
                        .child(
                            text(format!(
                                "{} invoice{} unpaid after a failed payment attempt",
                                unpaid.len(),
                                if unpaid.len() == 1 { "" } else { "s" }
                            ))
                            .font(type_::LABEL)
                            .color(p.warning),
                        )
                        .child(
                            text(format!("Totalling ${total_unpaid:.2} AUD."))
                                .font(type_::BODY)
                                .color(p.text),
                        ),
                )
                .child(
                    theme::primary_btn("billing-pay-mpanel", "Pay in mPanel ↗", p).on_press(
                        move |app: &mut AppState| {
                            on_intent(
                                app,
                                AppIntent::OpenExternalUrl(format!("{MPANEL_URL}/billing")),
                            );
                        },
                    ),
                ),
        );
    }

    // Top 3 summary cards (honest "—" when missing, never "$0")
    let usage_pct = if total_alloc_gb > 0 {
        (total_used_gb / total_alloc_gb as f64).clamp(0.0, 1.0) as f32
    } else {
        0.0
    };
    let summary_row = row()
        .w_full()
        .gap(12.0)
        .flex_wrap()
        .child(
            theme::card(p)
                .grow(1.0)
                .min_w(190.0)
                .gap(6.0)
                .child(
                    row()
                        .w_full()
                        .justify_between()
                        .center_y()
                        .child(
                            text("Available Credit")
                                .font(type_::LABEL)
                                .color(p.text_muted),
                        )
                        .child(crate::icons::ui_icon(UiIcon::Receipt, 15.0, p.success)),
                )
                .child(
                    text(
                        balance
                            .map(|b| format!("${:.2} AUD", b.available_credit))
                            .unwrap_or_else(|| "—".to_owned()),
                    )
                    .font(type_::TITLE)
                    .color(p.text),
                )
                .child(
                    text("Current balance available on account")
                        .font(theme::font::SMALL)
                        .color(p.text_dim),
                ),
        )
        .child(
            theme::card(p)
                .grow(1.0)
                .min_w(190.0)
                .gap(6.0)
                .child(
                    row()
                        .w_full()
                        .justify_between()
                        .center_y()
                        .child(
                            text("Pending Charges")
                                .font(type_::LABEL)
                                .color(p.text_muted),
                        )
                        .child(crate::icons::ui_icon(UiIcon::Activity, 15.0, p.link)),
                )
                .child(
                    text(
                        balance
                            .map(|b| format!("${:.2} AUD", b.unbilled_total))
                            .unwrap_or_else(|| "—".to_owned()),
                    )
                    .font(type_::TITLE)
                    .color(p.text),
                )
                .child(
                    text("Current billing cycle accrued usage")
                        .font(theme::font::SMALL)
                        .color(p.text_dim),
                ),
        )
        .child(
            theme::card(p)
                .grow(1.0)
                .min_w(190.0)
                .gap(6.0)
                .child(
                    row()
                        .w_full()
                        .justify_between()
                        .center_y()
                        .child(
                            text("Pooled Bandwidth")
                                .font(type_::LABEL)
                                .color(p.text_muted),
                        )
                        .child(crate::icons::ui_icon(UiIcon::HardDrive, 15.0, p.link)),
                )
                .child(
                    text(if has_usage {
                        format!("{total_used_gb:.1} / {total_alloc_gb} GB")
                    } else {
                        "—".to_owned()
                    })
                    .font(type_::TITLE)
                    .color(p.text),
                )
                .child(
                    el().w_full().h(4.0).radius(2.0).fill(p.surface_alt).child(
                        el().w_frac(usage_pct.max(if has_usage { 0.02 } else { 0.0 }))
                            .h(4.0)
                            .radius(2.0)
                            .fill(p.brand_blue),
                    ),
                ),
        );
    page = page.child(summary_row);

    // Tab bar
    let charge_count = balance.map(|b| b.charges.len()).unwrap_or(0);
    let tab_bar = row()
        .w_full()
        .gap(4.0)
        .border_sides([0.0, 0.0, 1.0, 0.0], p.border)
        .child(billing_tab_btn(
            "billing-tab-pending",
            &format!("Pending Charges ({charge_count})"),
            st.tab == BillingTab::Pending,
            p,
            |app| app.network.billing.tab = BillingTab::Pending,
        ))
        .child(billing_tab_btn(
            "billing-tab-invoices",
            &format!("Invoices ({})", invoices.len()),
            st.tab == BillingTab::Invoices,
            p,
            |app| app.network.billing.tab = BillingTab::Invoices,
        ))
        .child(billing_tab_btn(
            "billing-tab-payment",
            "Payment Details",
            st.tab == BillingTab::Payment,
            p,
            |app| app.network.billing.tab = BillingTab::Payment,
        ));

    let mut detail = theme::card(p).key("billing-detail").gap(8.0).child(tab_bar);

    match st.tab {
        BillingTab::Pending => {
            let charges = balance.map(|b| b.charges.as_slice()).unwrap_or(&[]);
            if balance.is_none() {
                detail = detail.child(
                    text("Couldn't load the pending charges.")
                        .font(type_::BODY)
                        .color(p.text_muted),
                );
            } else if charges.is_empty() {
                detail = detail.child(
                    text("No pending charges for the current billing cycle.")
                        .font(type_::BODY)
                        .color(p.text_muted),
                );
            } else {
                for (i, ch) in charges.iter().enumerate() {
                    detail = detail.child(
                        row()
                            .key(format!("charge-{i}"))
                            .w_full()
                            .py(6.0)
                            .gap(10.0)
                            .center_y()
                            .border_sides([0.0, 0.0, 1.0, 0.0], p.border_subtle)
                            .child(
                                text(ch.description.clone())
                                    .font(type_::BODY)
                                    .color(p.text)
                                    .grow(1.0),
                            )
                            .child(if ch.ongoing {
                                theme::status_pill("Ongoing", p.link, p.accent_soft, p.info_border)
                            } else {
                                theme::status_pill(
                                    "Awaiting invoicing",
                                    p.text_muted,
                                    p.surface_alt,
                                    p.border,
                                )
                            })
                            .child(
                                text(format!("${:.2}", ch.total))
                                    .font(type_::MONO_CAPTION)
                                    .color(p.text),
                            ),
                    );
                }
            }
        }
        BillingTab::Invoices => {
            if invoices.is_empty() {
                detail = detail.child(
                    text("No past invoices found.")
                        .font(type_::BODY)
                        .color(p.text_muted),
                );
            } else {
                let page_count = invoices.len().div_ceil(INVOICES_PER_PAGE).max(1);
                let current_page = st.page.clamp(1, page_count);
                let start = (current_page - 1) * INVOICES_PER_PAGE;
                let end = (start + INVOICES_PER_PAGE).min(invoices.len());

                for inv in &invoices[start..end] {
                    let url = inv
                        .invoice_view_url
                        .clone()
                        .or_else(|| inv.invoice_download_url.clone())
                        .unwrap_or_else(|| format!("{MPANEL_URL}/billing"));
                    let inv_num = if inv.invoice_number.is_empty() {
                        format!("#{}", inv.invoice_id)
                    } else {
                        inv.invoice_number.clone()
                    };
                    detail = detail.child(
                        row()
                            .key(format!("inv-{}", inv.invoice_id))
                            .w_full()
                            .py(7.0)
                            .gap(10.0)
                            .center_y()
                            .border_sides([0.0, 0.0, 1.0, 0.0], p.border_subtle)
                            .child(text(inv_num).font(type_::LABEL).color(p.accent).w(120.0))
                            .child(
                                text(inv.created.chars().take(10).collect::<String>())
                                    .font(type_::BODY)
                                    .color(p.text_muted)
                                    .w(100.0),
                            )
                            .child(
                                text(format!("${:.2} AUD", inv.amount))
                                    .font(type_::LABEL)
                                    .color(p.text)
                                    .grow(1.0),
                            )
                            .child(if inv.paid {
                                theme::status_pill(
                                    "Paid",
                                    p.success,
                                    p.success_soft,
                                    p.success_border,
                                )
                            } else {
                                theme::status_pill(
                                    "Unpaid",
                                    p.warning,
                                    p.warning_soft,
                                    p.warning_border,
                                )
                            })
                            .child(
                                theme::secondary_btn(
                                    format!("inv-open-{}", inv.invoice_id),
                                    "View ↗",
                                    p,
                                )
                                .on_press(
                                    move |app: &mut AppState| {
                                        on_intent(app, AppIntent::OpenExternalUrl(url.clone()));
                                    },
                                ),
                            ),
                    );
                }

                if page_count > 1 {
                    detail = detail.child(
                        row()
                            .w_full()
                            .pt(6.0)
                            .gap(8.0)
                            .center_y()
                            .justify_between()
                            .child(
                                text(format!(
                                    "Showing {}–{} of {}",
                                    start + 1,
                                    end,
                                    invoices.len()
                                ))
                                .font(type_::LABEL)
                                .color(p.text_muted),
                            )
                            .child(
                                row()
                                    .gap(6.0)
                                    .child(theme::secondary_btn("inv-prev", "Prev", p).on_press(
                                        |app: &mut AppState| {
                                            app.network.billing.page =
                                                app.network.billing.page.saturating_sub(1).max(1);
                                        },
                                    ))
                                    .child(
                                        text(format!("{current_page} / {page_count}"))
                                            .font(type_::LABEL)
                                            .color(p.text_muted),
                                    )
                                    .child(theme::secondary_btn("inv-next", "Next", p).on_press(
                                        move |app: &mut AppState| {
                                            app.network.billing.page =
                                                (current_page + 1).min(page_count);
                                        },
                                    )),
                            ),
                    );
                }
            }
        }
        BillingTab::Payment => {
            let methods = account
                .map(|a| a.configured_payment_methods.as_slice())
                .unwrap_or(&[]);
            let is_paypal = methods.contains(&PaymentMethod::Paypal);
            detail = detail.child(
                row()
                    .w_full()
                    .gap(10.0)
                    .center_y()
                    .child(
                        col()
                            .grow(1.0)
                            .gap(4.0)
                            .child(
                                text("Payment method")
                                    .font(type_::LABEL)
                                    .color(p.text_muted),
                            )
                            .child(
                                text(if methods.is_empty() {
                                    "No payment method configured".to_owned()
                                } else {
                                    methods
                                        .iter()
                                        .copied()
                                        .map(payment_label)
                                        .collect::<Vec<_>>()
                                        .join(", ")
                                })
                                .font(type_::BODY)
                                .color(p.text),
                            ),
                    )
                    .child(spacer())
                    .child(
                        theme::primary_btn("billing-change-pay", "Change Billing Details ↗", p)
                            .on_press(move |app: &mut AppState| {
                                on_intent(
                                    app,
                                    AppIntent::OpenExternalUrl(format!(
                                        "{MPANEL_URL}/billing/payment-details"
                                    )),
                                );
                            }),
                    ),
            );
            if is_paypal {
                detail = detail.child(
                    text("PayPal is not charged automatically — each invoice has to be paid manually from the invoice list.")
                        .font(type_::LABEL)
                        .color(p.warning)
                        .wrap(),
                );
            }
        }
    }

    page.child(detail)
}

fn billing_tab_btn(
    key: &'static str,
    label: &str,
    active: bool,
    p: &ThemePalette,
    on_press: fn(&mut AppState),
) -> El {
    let fg = if active { p.link } else { p.text_muted };
    let border = if active {
        p.brand_blue
    } else {
        Color::TRANSPARENT
    };
    el().key(key)
        .role("button")
        .label(label.to_owned())
        .focusable(true)
        .press_on_return()
        .cursor(Cursor::Pointer)
        .px(12.0)
        .py(8.0)
        .border_sides([0.0, 0.0, 2.0, 0.0], border)
        .hover_fill(p.hover)
        .on_press(on_press)
        .child(text(label.to_owned()).font(type_::LABEL).color(fg))
}
