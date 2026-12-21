use rune::{col, el, icon, row, text, Color, El, Tx};
use rune_kit::{
    Button, ButtonVariant, Callout, CalloutVariant, ControlSize, Dialog, Field, Kit, Link, Spinner,
    TextInput,
};
use rune_theme_opencode::icons as ic;

use crate::login::LoginStage;
use crate::mobile::{self, Approvals, FlowAction};
use crate::vault::Account;

use super::state::{Modal, PromptPhase, State, ToastKind};
use super::style::{
    from_bottom, group_seed, inset_ring, pressable, swap, BODY, CODE_BOX, PAGE_TITLE, ROW_NAME,
    SECTION, SMALL,
};
use super::view::account_avatar;

const DIALOG_WIDTH: f32 = 420.0;
const DIALOG_BODY_GAP: f32 = 16.0;

fn action_button(label: &str, variant: ButtonVariant) -> Button {
    Button::new(label)
        .variant(variant)
        .control_size(ControlSize::Large)
        .press_on_return(true)
}

fn note(title: &str, body: &str, ink: Color, k: &Kit, key: &str) -> El {
    row()
        .key(key.to_string())
        .w_full()
        .gap(10.0)
        .items_start()
        .child(icon(&ic::WARNING, 16.0).color(ink).mt(1.0).a11y_hidden())
        .child(
            col()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .gap(1.0)
                .items_start()
                .child(
                    text(title.to_string())
                        .font(SECTION)
                        .color(k.c.text_base)
                        .wrap()
                        .w_full(),
                )
                .child(
                    text(body.to_string())
                        .font(SMALL)
                        .color(k.c.text_muted)
                        .wrap()
                        .w_full(),
                ),
        )
}

fn account_heading(name: &str, k: &Kit, key: &str) -> El {
    row()
        .w_full()
        .gap(12.0)
        .center_y()
        .child(account_avatar(name, 36.0, k))
        .child(
            text(name.to_string())
                .key(key.to_string())
                .font(PAGE_TITLE)
                .color(k.c.text_base)
                .wrap_anywhere()
                .grow(1.0)
                .shrink()
                .min_w(0.0),
        )
}

fn fact(label: &str, value: &str, trailing: Option<El>, k: &Kit, key: &str) -> El {
    let mut line = row()
        .w_full()
        .gap(12.0)
        .items_start()
        .child(
            text(label.to_string())
                .font(BODY)
                .color(k.c.text_muted)
                .w(68.0),
        )
        .child(
            text(value.to_string())
                .key(key.to_string())
                .font(BODY)
                .color(k.c.text_base)
                .wrap()
                .grow(1.0)
                .shrink()
                .min_w(0.0),
        );
    if let Some(trailing) = trailing {
        line = line.child(trailing.mt(2.0));
    }
    line
}

fn map_link(geo: Option<&(String, String)>, k: &Kit, key: &str) -> Option<El> {
    let (lat, lon) = geo?;
    let url = mobile::maps_url(lat, lon)?;
    Some(
        Link::new("View map")
            .href(url)
            .control_size(ControlSize::Small)
            .build(k)
            .key(key.to_string()),
    )
}

fn choice_footer(refuse: El, allow: El) -> El {
    row()
        .w_full()
        .gap(8.0)
        .child(refuse.grow(1.0))
        .child(allow.grow(1.0))
}

fn footer(leading: El, trailing: El) -> El {
    row().gap(8.0).items_center().child(leading).child(trailing)
}

fn spread_footer(leading: El, trailing: El) -> El {
    row()
        .w_full()
        .gap(8.0)
        .items_center()
        .child(leading)
        .child(el().grow(1.0))
        .child(trailing)
}

fn cancel_button(k: &Kit) -> El {
    pressable(
        action_button("Cancel", ButtonVariant::Ghost)
            .on_press(|s: &mut State| s.close_modal())
            .build(k),
    )
}

fn save_error_callout(error: &str, k: &Kit, key: &str) -> El {
    Callout::new()
        .variant(CalloutVariant::Danger)
        .title("Couldn't save")
        .description(error.to_string())
        .role("alert")
        .build(k)
        .key(key.to_string())
}

fn mono_box(value: &str, k: &Kit, key: &str) -> El {
    row()
        .w_full()
        .px(12.0)
        .py(10.0)
        .radius(k.radius.md)
        .fill(k.c.bg_deep)
        .box_shadow(inset_ring(k))
        .child(
            text(value.to_string())
                .key(key.to_string())
                .font(CODE_BOX)
                .color(k.c.text_base)
                .wrap_anywhere()
                .w_full(),
        )
}

fn copy_error_callout(error: &str, k: &Kit, key: &str) -> El {
    Callout::new()
        .variant(CalloutVariant::Danger)
        .title("Couldn't copy")
        .description(error.to_string())
        .role("alert")
        .build(k)
        .key(key.to_string())
}

pub fn mount(state: &State, k: &Kit, layers: &mut Vec<El>) {
    let Some(modal) = state.modal.as_ref() else {
        return;
    };
    match modal {
        Modal::AddManual => add_manual_dialog(state, k, layers),
        Modal::Import => import_dialog(state, k, layers),
        Modal::ViewSecret { index } => view_secret_dialog(state, *index, k, layers),
        Modal::Share { index, code } => share_dialog(state, *index, code, k, layers),
        Modal::ConfirmRemove { index, error } => {
            confirm_remove_dialog(state, *index, error.as_deref(), k, layers)
        }
        Modal::Login { stage } => login_dialog(*stage, k, layers),
        Modal::Linked {
            name,
            approvals,
            short_session,
            warn,
        } => linked_dialog(name, approvals, *short_session, warn.as_deref(), k, layers),
        Modal::Working { title, message } => working_dialog(title, message, k, layers),
        Modal::MfaPrompt {
            who,
            location,
            geo,
            time,
            phase,
            ..
        } => mfa_prompt_dialog(who, location, geo.as_ref(), time, phase, k, layers),
        Modal::QrPick { usable, .. } => qr_pick_dialog(state, usable, k, layers),
        Modal::QrConfirm {
            name,
            location,
            geo,
            time,
            busy,
            ..
        } => qr_confirm_dialog(
            name,
            location,
            geo.as_ref(),
            time.as_deref(),
            *busy,
            k,
            layers,
        ),
        Modal::Info { title, message } => info_dialog(title, message, k, layers),
        Modal::Error {
            title,
            message,
            details,
            show_details,
            action,
        } => error_dialog(
            title,
            message,
            details.as_deref(),
            *show_details,
            *action,
            k,
            layers,
        ),
    }
}

fn add_manual_dialog(state: &State, k: &Kit, layers: &mut Vec<El>) {
    let name = TextInput::new(&state.manual_name)
        .label("Account name")
        .placeholder("e.g. Player#EUW")
        .width(None)
        .invalid(state.manual_name_error.is_some())
        .on_edit(|s: &mut State| &mut s.manual_name)
        .on_change(|s: &mut State, _| s.name_changed())
        .on_submit(|s: &mut State, _| s.submit_manual())
        .build(k)
        .key("manual-name-input");
    let name_field = Field::new()
        .label("Account name")
        .control(name)
        .error_opt(state.manual_name_error.as_deref())
        .build(k)
        .key("manual-name-field");

    let secret = TextInput::new(&state.manual_secret)
        .label("Secret key")
        .placeholder("Base32 secret or otpauth:// link")
        .width(None)
        .height(32.0)
        .secure()
        .leading_icon(&ic::LOCK)
        .invalid(state.manual_secret_error.is_some())
        .on_edit(|s: &mut State| &mut s.manual_secret)
        .on_change(|s: &mut State, _| s.secret_changed())
        .on_submit(|s: &mut State, _| s.submit_manual())
        .build(k)
        .key("manual-secret-input");
    let secret_field = Field::new()
        .label("Secret key")
        .suffix("Base32 secret or compatible otpauth://totp link (SHA-256, 6 digits, 30 s).")
        .control(secret)
        .error_opt(state.manual_secret_error.as_deref())
        .build(k)
        .key("manual-secret-field");

    let mut body = col()
        .w_full()
        .gap(DIALOG_BODY_GAP)
        .child(name_field)
        .child(secret_field);
    if let Some(error) = state.manual_save_error.as_deref() {
        body = body.child(save_error_callout(error, k, "manual-save-error"));
    }

    let cancel = cancel_button(k).key("manual-cancel");
    let submit = pressable(
        action_button("Add account", ButtonVariant::Submit)
            .icon(&ic::PLUS)
            .on_press(|s: &mut State| s.submit_manual())
            .build(k),
    )
    .key("manual-submit");

    Dialog::new("add-account", "Add account")
        .description("Add a Riot account using the secret you already have.")
        .open(true)
        .width(DIALOG_WIDTH)
        .fit()
        .body_padded(true)
        .body_scrollable(true)
        .on_close(|s: &mut State| s.close_modal())
        .child(body)
        .footer(footer(cancel, submit))
        .build(k, layers);
}

fn import_dialog(state: &State, k: &Kit, layers: &mut Vec<El>) {
    let input = TextInput::new(&state.import_code)
        .label("Share code")
        .placeholder("RIOT2FA1-…")
        .width(None)
        .height(36.0)
        .text_style(CODE_BOX)
        .secure()
        .clear_button()
        .clear_button_label("Clear share code")
        .invalid(state.import_error.is_some())
        .on_edit(|s: &mut State| &mut s.import_code)
        .on_change(|s: &mut State, _| s.import_changed())
        .on_submit(|s: &mut State, _| s.submit_import())
        .build(k)
        .key("import-code-input");
    let field = Field::new()
        .label("Share code")
        .suffix("Paste a RIOT2FA1-… code exported from Riot 2FA.")
        .control(input)
        .error_opt(state.import_error.as_deref())
        .build(k)
        .key("import-code-field");

    let warning = note(
        "Only import codes you trust",
        "A share code contains an account's secret. Never paste one from someone you don't trust.",
        k.c.warning.icon,
        k,
        "import-warning",
    );

    let mut body = col()
        .w_full()
        .gap(DIALOG_BODY_GAP)
        .child(field)
        .child(warning);
    if let Some(error) = state.import_save_error.as_deref() {
        body = body.child(save_error_callout(error, k, "import-save-error"));
    }

    let cancel = cancel_button(k).key("import-cancel");
    let submit = pressable(
        action_button("Import account", ButtonVariant::Submit)
            .icon(&ic::DOWNLOAD)
            .on_press(|s: &mut State| s.submit_import())
            .build(k),
    )
    .key("import-submit");

    Dialog::new("import-share", "Import share code")
        .description("Add an account shared from another copy of Riot 2FA.")
        .open(true)
        .width(DIALOG_WIDTH)
        .fit()
        .body_padded(true)
        .body_scrollable(true)
        .on_close(|s: &mut State| s.close_modal())
        .child(body)
        .footer(footer(cancel, submit))
        .build(k, layers);
}

fn view_secret_dialog(state: &State, index: usize, k: &Kit, layers: &mut Vec<El>) {
    let Some(account) = state.accounts.get(index) else {
        return;
    };
    let label = text("Secret key")
        .font(SMALL)
        .color(k.c.text_muted)
        .key("secret-label");
    let secret = mono_box(&group_seed(&account.seed), k, "secret-value");
    let warning = note(
        "Treat this like a password",
        "Anyone with this secret can generate this account's 2FA codes. Never share it or enter it on an untrusted site.",
        k.c.warning.icon,
        k,
        "secret-warning",
    );
    let mut body = col()
        .w_full()
        .gap(DIALOG_BODY_GAP)
        .child(col().w_full().gap(6.0).child(label).child(secret))
        .child(warning);
    if let Some(error) = state.secret_copy_error.as_deref() {
        body = body.child(copy_error_callout(error, k, "secret-copy-error"));
    }

    let close = pressable(
        action_button("Close", ButtonVariant::Ghost)
            .on_press(|s: &mut State| s.close_modal())
            .build(k),
    )
    .key("secret-close");
    let copy = pressable(
        action_button("Copy secret", ButtonVariant::Submit)
            .icon(&ic::COPY)
            .on_press(|s: &mut State, tx: &mut Tx| s.copy_modal_secret(tx))
            .build(k),
    )
    .key("secret-copy");

    Dialog::new("view-secret", "Account secret")
        .description(account.name.clone())
        .open(true)
        .width(DIALOG_WIDTH)
        .fit()
        .body_padded(true)
        .body_scrollable(true)
        .on_close(|s: &mut State| s.close_modal())
        .child(body)
        .footer(footer(close, copy))
        .build(k, layers);
}

fn share_dialog(state: &State, index: usize, code: &str, k: &Kit, layers: &mut Vec<El>) {
    let Some(account) = state.accounts.get(index) else {
        return;
    };
    let warning = note(
        "Keep this share code secret",
        "Anyone with this code can generate this account's 2FA codes. Only share it with yourself or someone you trust.",
        k.c.warning.icon,
        k,
        "share-warning",
    );
    let code_label = text("Share code").font(SMALL).color(k.c.text_muted);
    let code_box = mono_box(code, k, "share-code-value");
    let mut body = col()
        .w_full()
        .gap(DIALOG_BODY_GAP)
        .child(col().w_full().gap(6.0).child(code_label).child(code_box))
        .child(warning);
    if let Some(error) = state.share_copy_error.as_deref() {
        body = body.child(copy_error_callout(error, k, "share-copy-error"));
    }

    let close = pressable(
        action_button("Close", ButtonVariant::Ghost)
            .on_press(|s: &mut State| s.close_modal())
            .build(k),
    )
    .key("share-close");
    let copy = pressable(
        action_button("Copy code", ButtonVariant::Submit)
            .icon(&ic::COPY)
            .on_press(|s: &mut State, tx: &mut Tx| s.copy_share_code(tx))
            .build(k),
    )
    .key("share-copy");

    Dialog::new("share-account", "Share account")
        .description(account.name.clone())
        .open(true)
        .width(DIALOG_WIDTH)
        .fit()
        .body_padded(true)
        .body_scrollable(true)
        .on_close(|s: &mut State| s.close_modal())
        .child(body)
        .footer(footer(close, copy))
        .build(k, layers);
}

fn confirm_remove_dialog(
    state: &State,
    index: usize,
    save_error: Option<&str>,
    k: &Kit,
    layers: &mut Vec<El>,
) {
    let Some(account) = state.accounts.get(index) else {
        return;
    };
    let warning = note(
        "This cannot be undone",
        "Its local codes will stop working here. Make sure you have another way to sign in before removing it.",
        k.c.danger.icon,
        k,
        "remove-warning",
    );
    let mut body = col().w_full().gap(DIALOG_BODY_GAP).child(warning);
    if let Some(error) = save_error {
        body = body.child(save_error_callout(error, k, "remove-save-error"));
    }

    let cancel = cancel_button(k).autofocus().key("remove-cancel");
    let remove = pressable(
        action_button("Remove account", ButtonVariant::Danger)
            .icon(&ic::TRASH)
            .on_press(|s: &mut State| s.confirm_remove())
            .build(k),
    )
    .key("remove-submit");

    Dialog::alert("confirm-remove", "Remove account?")
        .description(format!(
            "“{}” will be removed from this device.",
            account.name
        ))
        .open(true)
        .width(DIALOG_WIDTH)
        .fit()
        .body_padded(true)
        .body_scrollable(true)
        .on_close(|s: &mut State| s.close_modal())
        .child(body)
        .footer(footer(cancel, remove))
        .build(k, layers);
}

const LOGIN_STEPS: [&str; 3] = [
    "Open the sign-in window",
    "Sign in to Riot in that window",
    "Turn on 2FA and save the account",
];

fn login_step(index: usize, current: usize, label: &str, k: &Kit) -> El {
    let (state, mark, ink) = if index < current {
        (
            "done",
            icon(&ic::CHECK, 16.0).color(k.c.success.icon),
            k.c.text_muted,
        )
    } else if index == current {
        (
            "current",
            Spinner::new()
                .size(16.0)
                .color(k.c.icon_muted)
                .essential(true)
                .build(k),
            k.c.text_base,
        )
    } else {
        (
            "next",
            el().size(6.0, 6.0).radius(3.0).fill(k.c.layer_03),
            k.c.text_faint,
        )
    };
    row()
        .key(format!("login-step-{}", index + 1))
        .w_full()
        .h(24.0)
        .gap(10.0)
        .center_y()
        .child(
            el().size(16.0, 16.0).center().child(
                mark.key(format!("login-mark-{state}"))
                    .transition(swap())
                    .a11y_hidden(),
            ),
        )
        .child(text(label.to_string()).font(BODY).color(ink))
}

fn login_dialog(stage: LoginStage, k: &Kit, layers: &mut Vec<El>) {
    let current = match stage {
        LoginStage::Opening | LoginStage::Cancelled => 0,
        LoginStage::SigningIn => 1,
        LoginStage::Linking => 2,
    };
    let linking = stage == LoginStage::Linking;
    let mut steps = col()
        .key("login-steps")
        .role("status")
        .w_full()
        .gap(6.0)
        .items_start();
    for (index, label) in LOGIN_STEPS.into_iter().enumerate() {
        steps = steps.child(login_step(index, current, label, k));
    }
    let body = col()
        .w_full()
        .gap(DIALOG_BODY_GAP)
        .items_start()
        .child(steps)
        .child(
            text(if linking {
                "This can take up to a minute. Keep Riot 2FA open."
            } else {
                "Your Riot account needs email codes turned on first."
            })
            .key("login-note")
            .font(SMALL)
            .color(k.c.text_muted)
            .wrap()
            .w_full(),
        );
    let cancel = pressable(
        action_button("Cancel", ButtonVariant::Ghost)
            .disabled(linking)
            .on_press(|s: &mut State| s.close_modal())
            .build(k),
    )
    .key("login-cancel");
    Dialog::new("login", "Add with Riot login")
        .description("This app never sees your Riot password.")
        .open(true)
        .width(DIALOG_WIDTH)
        .fit()
        .body_padded(true)
        .body_scrollable(true)
        .close_button(!linking)
        .click_outside(false)
        .on_close(|s: &mut State| s.close_modal())
        .child(body)
        .footer(row().gap(8.0).child(cancel))
        .build(k, layers);
}

fn capability(label: &str, status: &str, working: bool, k: &Kit, key: &str) -> El {
    let mark = if working {
        icon(&ic::CHECK, 16.0).color(k.c.success.icon)
    } else {
        icon(&ic::WARNING, 16.0).color(k.c.warning.icon)
    };
    row()
        .key(key.to_string())
        .w_full()
        .h(24.0)
        .gap(10.0)
        .center_y()
        .child(mark.a11y_hidden())
        .child(
            text(label.to_string())
                .font(BODY)
                .color(k.c.text_base)
                .grow(1.0),
        )
        .child(text(status.to_string()).font(SMALL).color(k.c.text_muted))
}

fn linked_dialog(
    name: &str,
    approvals: &Approvals,
    short_session: bool,
    warn: Option<&str>,
    k: &Kit,
    layers: &mut Vec<El>,
) {
    let approval_status = if approvals.is_ok() { "Ready" } else { "Off" };
    let qr_status = if short_session {
        "For a few days"
    } else {
        "Ready"
    };
    let mut body = col()
        .w_full()
        .gap(DIALOG_BODY_GAP)
        .items_start()
        .child(account_heading(name, k, "linked-name"))
        .child(
            col()
                .w_full()
                .gap(6.0)
                .child(capability(
                    "Codes",
                    if warn.is_none() {
                        "Ready"
                    } else {
                        "Not confirmed"
                    },
                    warn.is_none(),
                    k,
                    "linked-codes",
                ))
                .child(capability(
                    "Sign-in approvals",
                    approval_status,
                    approvals.is_ok(),
                    k,
                    "linked-approvals",
                ))
                .child(capability(
                    "QR sign-in",
                    qr_status,
                    !short_session,
                    k,
                    "linked-qr",
                )),
        );
    let mut notes = Vec::new();
    if let Some(warn) = warn {
        notes.push(warn.to_string());
    }
    if let Err(reason) = approvals {
        notes.push(reason.clone());
    }
    if short_session {
        notes.push(
            "“Stay signed in” was off, so Riot ends QR sign-in after a few days. Codes keep working."
                .to_string(),
        );
    }
    for (index, line) in notes.into_iter().enumerate() {
        body = body.child(
            text(line)
                .key(format!("linked-note-{index}"))
                .font(SMALL)
                .color(k.c.text_muted)
                .wrap()
                .w_full(),
        );
    }
    let done = pressable(
        action_button("Done", ButtonVariant::Submit)
            .on_press(|s: &mut State| s.close_modal())
            .build(k),
    )
    .autofocus()
    .key("linked-done");
    Dialog::new("linked", "Account added")
        .open(true)
        .width(DIALOG_WIDTH)
        .fit()
        .body_padded(true)
        .body_scrollable(true)
        .on_close(|s: &mut State| s.close_modal())
        .child(body)
        .footer(row().gap(8.0).child(done))
        .build(k, layers);
}

fn working_dialog(title: &str, message: &str, k: &Kit, layers: &mut Vec<El>) {
    let body = row()
        .w_full()
        .gap(10.0)
        .items_center()
        .child(
            Spinner::new()
                .size(18.0)
                .color(k.c.icon_muted)
                .essential(true)
                .build(k),
        )
        .child(
            text(message.to_string())
                .key("working-message")
                .font(BODY)
                .color(k.c.text_base)
                .wrap()
                .grow(1.0)
                .shrink()
                .min_w(0.0),
        );
    Dialog::new("working", title.to_string())
        .open(true)
        .width(DIALOG_WIDTH)
        .fit()
        .body_padded(true)
        .body_scrollable(true)
        .close_button(false)
        .click_outside(false)
        .on_close(|_: &mut State| {})
        .child(body)
        .build(k, layers);
}

fn info_dialog(title: &str, message: &str, k: &Kit, layers: &mut Vec<El>) {
    let body = col().w_full().gap(DIALOG_BODY_GAP).items_start().child(
        text(message.to_string())
            .key("info-message")
            .font(BODY)
            .color(k.c.text_base)
            .wrap()
            .w_full(),
    );
    let close = pressable(
        action_button("Close", ButtonVariant::Submit)
            .on_press(|s: &mut State| s.close_modal())
            .build(k),
    )
    .key("info-close");
    Dialog::new("info", title.to_string())
        .open(true)
        .width(DIALOG_WIDTH)
        .fit()
        .body_padded(true)
        .body_scrollable(true)
        .on_close(|s: &mut State| s.close_modal())
        .child(body)
        .footer(row().gap(8.0).child(close))
        .build(k, layers);
}

fn error_dialog(
    title: &str,
    message: &str,
    details: Option<&str>,
    show_details: bool,
    action: Option<FlowAction>,
    k: &Kit,
    layers: &mut Vec<El>,
) {
    let mut body = col().w_full().gap(DIALOG_BODY_GAP).items_start().child(
        text(message.to_string())
            .key("error-message")
            .font(BODY)
            .color(k.c.text_base)
            .wrap()
            .w_full(),
    );
    if let Some(details) = details {
        let toggle = pressable(
            action_button(
                if show_details {
                    "Hide details"
                } else {
                    "Show details"
                },
                ButtonVariant::Ghost,
            )
            .on_press(|s: &mut State| s.toggle_error_details())
            .build(k),
        )
        .key("error-toggle-details")
        .ml(-14.0);
        body = body.child(toggle);
        if show_details {
            body = body.child(mono_box(details, k, "error-details"));
        }
    }
    let close = pressable(
        action_button(
            "Close",
            if action.is_some() {
                ButtonVariant::Ghost
            } else {
                ButtonVariant::Submit
            },
        )
        .on_press(|s: &mut State| s.close_modal())
        .build(k),
    )
    .key("error-close");
    let mut buttons = row().gap(8.0).items_center().child(close);
    if let Some(action) = action {
        buttons = buttons.child(
            pressable(
                action_button(action.label(), ButtonVariant::Submit)
                    .on_press(|s: &mut State, tx: &mut Tx| s.run_error_action(tx))
                    .build(k),
            )
            .key("error-action"),
        );
    }
    let footer = if details.is_some() {
        let copy = pressable(
            action_button("Copy details", ButtonVariant::Ghost)
                .icon(&ic::COPY)
                .on_press(|s: &mut State, tx: &mut Tx| s.copy_error_details(tx))
                .build(k),
        )
        .key("error-copy-details");
        spread_footer(copy, buttons)
    } else {
        buttons
    };
    Dialog::alert("error", title.to_string())
        .open(true)
        .width(DIALOG_WIDTH)
        .fit()
        .body_padded(true)
        .body_scrollable(true)
        .on_close(|s: &mut State| s.close_modal())
        .child(body)
        .footer(footer)
        .build(k, layers);
}

fn prompt_note(value: &str, ink: Color, key: &str) -> El {
    text(value.to_string())
        .key(key.to_string())
        .font(SMALL)
        .color(ink)
        .wrap()
        .w_full()
}

fn mfa_prompt_dialog(
    who: &str,
    location: &str,
    geo: Option<&(String, String)>,
    time: &str,
    phase: &PromptPhase,
    k: &Kit,
    layers: &mut Vec<El>,
) {
    let note = match phase {
        PromptPhase::Waiting | PromptPhase::Answering { .. } => prompt_note(
            "If this isn't you, refuse it and change your Riot password.",
            k.c.text_muted,
            "mfa-note",
        ),
        PromptPhase::Failed(reason) => prompt_note(
            &format!("{reason}. Try again."),
            k.c.danger.fg,
            "mfa-status",
        ),
        PromptPhase::Expired => prompt_note(
            "This sign-in expired or was already answered.",
            k.c.warning.fg,
            "mfa-status",
        ),
    };
    let body = col()
        .w_full()
        .gap(DIALOG_BODY_GAP)
        .items_start()
        .child(account_heading(who, k, "mfa-who"))
        .child(
            col()
                .w_full()
                .gap(6.0)
                .child(fact(
                    "Location",
                    location,
                    map_link(geo, k, "mfa-map"),
                    k,
                    "mfa-location",
                ))
                .child(fact("Time", time, None, k, "mfa-time")),
        )
        .child(note);
    let footer = if *phase == PromptPhase::Expired {
        row().gap(8.0).child(
            pressable(
                action_button("Close", ButtonVariant::Submit)
                    .on_press(|s: &mut State| s.close_modal())
                    .build(k),
            )
            .autofocus()
            .key("mfa-close"),
        )
    } else {
        let busy = matches!(phase, PromptPhase::Answering { .. });
        let refusing = *phase == PromptPhase::Answering { approve: false };
        let allowing = *phase == PromptPhase::Answering { approve: true };
        let refuse = pressable(
            action_button(
                if refusing { "Refusing…" } else { "Refuse" },
                ButtonVariant::Neutral,
            )
            .disabled(busy)
            .on_press(|s: &mut State| s.respond_mfa(false))
            .build(k),
        )
        .autofocus()
        .key("mfa-refuse");
        let allow = pressable(
            action_button(
                if allowing { "Allowing…" } else { "Allow" },
                ButtonVariant::Submit,
            )
            .disabled(busy)
            .on_press(|s: &mut State| s.respond_mfa(true))
            .build(k),
        )
        .key("mfa-allow");
        choice_footer(refuse, allow)
    };
    Dialog::alert("mfa-prompt", "Is this you signing in?")
        .open(true)
        .width(DIALOG_WIDTH)
        .fit()
        .body_padded(true)
        .body_scrollable(true)
        .on_close(|s: &mut State| s.close_modal())
        .child(body)
        .footer(footer)
        .build(k, layers);
}

fn qr_pick_labels(accounts: &[Account], usable: &[usize]) -> Vec<(usize, String)> {
    let entries: Vec<(usize, String)> = usable
        .iter()
        .filter_map(|&index| {
            accounts
                .get(index)
                .map(|account| (index, account.name.clone()))
        })
        .collect();
    entries
        .iter()
        .map(|(index, name)| {
            let duplicate = entries.iter().filter(|(_, other)| other == name).count() > 1;
            if duplicate {
                let tail = accounts
                    .get(*index)
                    .and_then(|account| account.puuid.as_deref())
                    .map(|puuid| puuid.chars().take(6).collect::<String>())
                    .filter(|tail| !tail.is_empty())
                    .unwrap_or_else(|| (index + 1).to_string());
                (*index, format!("{name}  ·  {tail}"))
            } else {
                (*index, name.clone())
            }
        })
        .collect()
}

fn qr_pick_dialog(state: &State, usable: &[usize], k: &Kit, layers: &mut Vec<El>) {
    let mut list = col().key("qr-pick-list").w_full().gap(6.0);
    for (account_index, label) in qr_pick_labels(&state.accounts, usable) {
        list = list.child(
            pressable(
                row()
                    .role("button")
                    .label(label.clone())
                    .w_full()
                    .h(48.0)
                    .px(10.0)
                    .gap(12.0)
                    .center_y()
                    .radius(k.radius.md)
                    .fill(k.c.layer_02)
                    .hover(k.c.hover)
                    .press_on_return()
                    .on_press(move |s: &mut State| s.pick_qr_account(account_index))
                    .child(account_avatar(&label, 28.0, k))
                    .child(
                        text(label)
                            .font(ROW_NAME)
                            .color(k.c.text_base)
                            .grow(1.0)
                            .shrink()
                            .min_w(0.0)
                            .truncate(),
                    )
                    .child(
                        icon(&ic::OUTLINE_CHEVRON_RIGHT, 16.0)
                            .color(k.c.icon_faint)
                            .a11y_hidden(),
                    ),
            )
            .key(format!("qr-pick-{account_index}")),
        );
    }
    let cancel = cancel_button(k).key("qr-pick-cancel");
    Dialog::new("qr-pick", "Sign in with QR")
        .description("Choose the account to sign in.")
        .open(true)
        .width(DIALOG_WIDTH)
        .fit()
        .body_padded(true)
        .body_scrollable(true)
        .on_close(|s: &mut State| s.close_modal())
        .child(list)
        .footer(row().gap(8.0).child(cancel))
        .build(k, layers);
}

fn qr_confirm_dialog(
    name: &str,
    location: &str,
    geo: Option<&(String, String)>,
    time: Option<&str>,
    busy: bool,
    k: &Kit,
    layers: &mut Vec<El>,
) {
    let mut facts = col().w_full().gap(6.0).child(fact(
        "Location",
        location,
        map_link(geo, k, "qr-map"),
        k,
        "qr-location",
    ));
    if let Some(time) = time {
        facts = facts.child(fact("Time", time, None, k, "qr-time"));
    }
    let body = col()
        .w_full()
        .gap(DIALOG_BODY_GAP)
        .items_start()
        .child(account_heading(name, k, "qr-confirm-name"))
        .child(facts)
        .child(prompt_note(
            "Only allow this if you opened the QR code yourself.",
            k.c.text_muted,
            "qr-note",
        ));
    let cancel = pressable(
        action_button("Cancel", ButtonVariant::Neutral)
            .disabled(busy)
            .on_press(|s: &mut State| s.close_modal())
            .build(k),
    )
    .autofocus()
    .key("qr-cancel");
    let allow = pressable(
        action_button(
            if busy { "Allowing…" } else { "Allow" },
            ButtonVariant::Submit,
        )
        .disabled(busy)
        .on_press(|s: &mut State| s.approve_qr_signin())
        .build(k),
    )
    .key("qr-allow");
    Dialog::alert("qr-confirm", "Approve this sign-in?")
        .open(true)
        .width(DIALOG_WIDTH)
        .fit()
        .body_padded(true)
        .body_scrollable(true)
        .on_close(|s: &mut State| s.close_modal())
        .child(body)
        .footer(choice_footer(cancel, allow))
        .build(k, layers);
}

pub fn toast_layer(state: &State, k: &Kit) -> Option<El> {
    let toast = state.toast.as_ref()?;
    let (glyph, ink, role) = match toast.kind {
        ToastKind::Success => (&ic::CIRCLE_CHECK, k.c.success.icon, "status"),
        ToastKind::Error => (&ic::CIRCLE_X, k.c.danger.icon, "alert"),
    };
    let pill = row()
        .key(format!("toast-{}", toast.until_ms))
        .role(role)
        .h(40.0)
        .px(14.0)
        .gap(9.0)
        .center_y()
        .radius(k.radius.lg)
        .fill(k.c.layer_03)
        .transition(swap())
        .child(icon(glyph, 16.0).color(ink))
        .child(
            text(toast.text.clone())
                .font(SECTION)
                .color(k.c.text_base)
                .max_w(400.0)
                .truncate(),
        );
    let pill = k.elevate(pill, &k.elevation.floating);
    Some(
        row()
            .key("toast-layer")
            .pin(Some(16.0), None, Some(16.0), Some(18.0))
            .justify_center()
            .items_center()
            .transition(from_bottom())
            .child(pill),
    )
}
