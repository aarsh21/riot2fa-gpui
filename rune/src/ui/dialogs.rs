use rune::{col, el, icon, row, text, Color, El, TextStyle, Tx};
use rune_kit::{
    Button, ButtonVariant, Callout, CalloutVariant, ControlSize, Dialog, Field, Kit, Link, Spinner,
    TextInput,
};
use rune_theme_opencode::icons as ic;

use crate::mobile;
use crate::vault::Account;

use super::state::{Modal, State, ToastKind};
use super::style::{group_seed, inset_ring, BODY, CODE_BOX, OVERLINE, SMALL};

const DIALOG_WIDTH: f32 = 480.0;
const DIALOG_BODY_GAP: f32 = 14.0;

fn action_button(label: &str, variant: ButtonVariant) -> Button {
    Button::new(label)
        .variant(variant)
        .control_size(ControlSize::Large)
        .press_on_return(true)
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
    action_button("Cancel", ButtonVariant::Ghost)
        .on_press(|s: &mut State| s.close_modal())
        .build(k)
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
        Modal::LoginBusy => login_busy_dialog(k, layers),
        Modal::Working { title, message } => working_dialog(title, message, k, layers),
        Modal::MfaPrompt {
            who,
            location,
            geo,
            time,
            status,
            busy,
            ..
        } => mfa_prompt_dialog(
            who,
            location,
            geo.as_ref(),
            time,
            status.as_deref(),
            *busy,
            k,
            layers,
        ),
        Modal::QrPick { usable, .. } => qr_pick_dialog(state, usable, k, layers),
        Modal::QrConfirm {
            name,
            location,
            geo,
            time,
            status,
            busy,
            ..
        } => qr_confirm_dialog(
            name,
            location,
            geo.as_ref(),
            time.as_deref(),
            status.as_deref(),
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
        } => error_dialog(title, message, details.as_deref(), *show_details, k, layers),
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
    let submit = action_button("Add account", ButtonVariant::Submit)
        .icon(&ic::PLUS)
        .on_press(|s: &mut State| s.submit_manual())
        .build(k)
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

    let warning = Callout::new()
        .variant(CalloutVariant::Warning)
        .title("Only import codes you trust")
        .description("A share code contains an account's secret. Never paste one from someone you don't trust.")
        .build(k)
        .key("import-warning");

    let mut body = col()
        .w_full()
        .gap(DIALOG_BODY_GAP)
        .child(field)
        .child(warning);
    if let Some(error) = state.import_save_error.as_deref() {
        body = body.child(save_error_callout(error, k, "import-save-error"));
    }

    let cancel = cancel_button(k).key("import-cancel");
    let submit = action_button("Import account", ButtonVariant::Submit)
        .icon(&ic::DOWNLOAD)
        .on_press(|s: &mut State| s.submit_import())
        .build(k)
        .key("import-submit");

    Dialog::new("import-share", "Import share code")
        .description("Add an account from a local RIOT2FA1- share code.")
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
    let label = text("SECRET KEY")
        .font(OVERLINE)
        .color(k.c.text_muted)
        .key("secret-label");
    let secret = mono_box(&group_seed(&account.seed), k, "secret-value");
    let warning = Callout::new()
        .variant(CalloutVariant::Warning)
        .title("Treat this like a password")
        .description("Anyone with this secret can generate this account's 2FA codes. Never share it or enter it on an untrusted site.")
        .build(k)
        .key("secret-warning");
    let mut body = col()
        .w_full()
        .gap(DIALOG_BODY_GAP)
        .child(col().w_full().gap(6.0).child(label).child(secret))
        .child(warning);
    if let Some(error) = state.secret_copy_error.as_deref() {
        body = body.child(copy_error_callout(error, k, "secret-copy-error"));
    }

    let close = action_button("Close", ButtonVariant::Ghost)
        .on_press(|s: &mut State| s.close_modal())
        .build(k)
        .key("secret-close");
    let copy = action_button("Copy secret", ButtonVariant::Submit)
        .icon(&ic::COPY)
        .on_press(|s: &mut State, tx: &mut Tx| s.copy_modal_secret(tx))
        .build(k)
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
    let warning = Callout::new()
        .variant(CalloutVariant::Warning)
        .title("Keep this share code secret")
        .description("Anyone with this code can generate this account's 2FA codes. Only share it with yourself or someone you trust.")
        .build(k)
        .key("share-warning");
    let code_label = text("SHARE CODE").font(OVERLINE).color(k.c.text_muted);
    let code_box = mono_box(code, k, "share-code-value");
    let mut body = col()
        .w_full()
        .gap(DIALOG_BODY_GAP)
        .child(warning)
        .child(col().w_full().gap(6.0).child(code_label).child(code_box));
    if let Some(error) = state.share_copy_error.as_deref() {
        body = body.child(copy_error_callout(error, k, "share-copy-error"));
    }

    let close = action_button("Close", ButtonVariant::Ghost)
        .on_press(|s: &mut State| s.close_modal())
        .build(k)
        .key("share-close");
    let copy = action_button("Copy code", ButtonVariant::Submit)
        .icon(&ic::COPY)
        .on_press(|s: &mut State, tx: &mut Tx| s.copy_share_code(tx))
        .build(k)
        .key("share-copy");

    Dialog::new("share-account", "Share account")
        .description(format!("{} · RIOT2FA1- share code", account.name))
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
    let warning = Callout::new()
        .variant(CalloutVariant::Danger)
        .title("This cannot be undone")
        .description("Its local codes will stop working here. Make sure you have another way to sign in before removing it.")
        .build(k)
        .key("remove-warning");
    let mut body = col().w_full().gap(DIALOG_BODY_GAP).child(warning);
    if let Some(error) = save_error {
        body = body.child(save_error_callout(error, k, "remove-save-error"));
    }

    let cancel = cancel_button(k).key("remove-cancel");
    let remove = action_button("Remove account", ButtonVariant::Danger)
        .icon(&ic::TRASH)
        .on_press(|s: &mut State| s.confirm_remove())
        .build(k)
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

fn login_busy_dialog(k: &Kit, layers: &mut Vec<El>) {
    let message = row()
        .w_full()
        .gap(10.0)
        .items_start()
        .child(
            Spinner::new()
                .size(18.0)
                .color(k.c.icon_muted)
                .essential(true)
                .build(k)
                .mt(1.0),
        )
        .child(
            text("A browser window is open. Sign in to Riot there — this dialog finishes automatically once you're signed in.")
                .key("login-busy-message")
                .font(BODY)
                .color(k.c.text_base)
                .wrap()
                .grow(1.0)
                .shrink()
                .min_w(0.0),
        );
    let body = col()
        .w_full()
        .gap(10.0)
        .items_start()
        .child(message)
        .child(
            text("Riot requires email-based 2FA to be enabled on the account before Riot Mobile can be activated.")
                .key("login-busy-note")
                .font(SMALL)
                .color(k.c.text_muted)
                .wrap()
                .w_full(),
        );
    let cancel = cancel_button(k).key("login-cancel");
    Dialog::new("login-busy", "Add via Riot login")
        .description("Enable Riot Mobile on this account from your desktop.")
        .open(true)
        .width(DIALOG_WIDTH)
        .fit()
        .body_padded(true)
        .body_scrollable(true)
        .click_outside(false)
        .on_close(|s: &mut State| s.close_modal())
        .child(body)
        .footer(row().gap(8.0).child(cancel))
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
    let close = action_button("Close", ButtonVariant::Submit)
        .on_press(|s: &mut State| s.close_modal())
        .build(k)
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
        let toggle = action_button(
            if show_details {
                "Hide details"
            } else {
                "Show details"
            },
            ButtonVariant::Ghost,
        )
        .on_press(|s: &mut State| s.toggle_error_details())
        .build(k)
        .key("error-toggle-details");
        body = body.child(toggle);
        if show_details {
            body = body.child(mono_box(details, k, "error-details"));
        }
    }
    let close = action_button("Close", ButtonVariant::Submit)
        .on_press(|s: &mut State| s.close_modal())
        .build(k)
        .key("error-close");
    let footer = if details.is_some() {
        let copy = action_button("Copy details", ButtonVariant::Ghost)
            .icon(&ic::COPY)
            .on_press(|s: &mut State, tx: &mut Tx| s.copy_error_details(tx))
            .build(k)
            .key("error-copy-details");
        spread_footer(copy, close)
    } else {
        row().gap(8.0).child(close)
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

fn mfa_prompt_dialog(
    who: &str,
    location: &str,
    geo: Option<&(String, String)>,
    time: &str,
    status: Option<&str>,
    busy: bool,
    k: &Kit,
    layers: &mut Vec<El>,
) {
    let mut location_row = row().w_full().gap(8.0).items_center().child(
        text(location.to_string())
            .key("mfa-location")
            .font(BODY)
            .color(k.c.text_muted)
            .wrap()
            .grow(1.0)
            .shrink()
            .min_w(0.0),
    );
    if let Some((lat, lon)) = geo {
        if let Some(url) = mobile::maps_url(lat, lon) {
            location_row = location_row.child(
                Link::new("View map")
                    .href(url)
                    .control_size(ControlSize::Small)
                    .build(k)
                    .key("mfa-map"),
            );
        }
    }
    let mut body = col()
        .w_full()
        .gap(8.0)
        .items_start()
        .child(
            text(who.to_string())
                .key("mfa-who")
                .font(TextStyle::new(15.0, 600.0).lh(20.0).tracking(-0.1))
                .color(k.c.text_base)
                .wrap()
                .w_full(),
        )
        .child(location_row)
        .child(
            text(time.to_string())
                .key("mfa-time")
                .font(SMALL)
                .color(k.c.text_faint),
        );
    if let Some(status) = status {
        body = body.child(
            text(status.to_string())
                .key("mfa-status")
                .font(SMALL)
                .color(k.c.warning.fg)
                .wrap()
                .w_full(),
        );
    }
    let refuse = action_button("Refuse", ButtonVariant::Ghost)
        .disabled(busy)
        .on_press(|s: &mut State| s.respond_mfa(false))
        .build(k)
        .key("mfa-refuse");
    let allow = action_button("Allow", ButtonVariant::Submit)
        .disabled(busy)
        .on_press(|s: &mut State| s.respond_mfa(true))
        .build(k)
        .key("mfa-allow");
    Dialog::alert("mfa-prompt", "Login attempt")
        .open(true)
        .width(DIALOG_WIDTH)
        .fit()
        .body_padded(true)
        .body_scrollable(true)
        .on_close(|s: &mut State| s.close_modal())
        .child(body)
        .footer(spread_footer(refuse, allow))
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
        let button = Button::new(label)
            .variant(ButtonVariant::Neutral)
            .control_size(ControlSize::Large)
            .press_on_return(true)
            .on_press(move |s: &mut State| s.pick_qr_account(account_index))
            .build(k)
            .w_full()
            .key(format!("qr-pick-{account_index}"));
        list = list.child(button);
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
    status: Option<&str>,
    busy: bool,
    k: &Kit,
    layers: &mut Vec<El>,
) {
    let mut location_row = row().w_full().gap(8.0).items_center().child(
        text(location.to_string())
            .key("qr-location")
            .font(BODY)
            .color(k.c.text_muted)
            .wrap()
            .grow(1.0)
            .shrink()
            .min_w(0.0),
    );
    if let Some((lat, lon)) = geo {
        if let Some(url) = mobile::maps_url(lat, lon) {
            location_row = location_row.child(
                Link::new("View map")
                    .href(url)
                    .control_size(ControlSize::Small)
                    .build(k)
                    .key("qr-map"),
            );
        }
    }
    let mut body = col()
        .w_full()
        .gap(8.0)
        .items_start()
        .child(
            text(name.to_string())
                .key("qr-confirm-name")
                .font(TextStyle::new(15.0, 600.0).lh(20.0).tracking(-0.1))
                .color(k.c.text_base)
                .wrap()
                .w_full(),
        )
        .child(location_row);
    if let Some(time) = time {
        body = body.child(
            text(time.to_string())
                .key("qr-time")
                .font(SMALL)
                .color(k.c.text_faint),
        );
    }
    if let Some(status) = status {
        body = body.child(
            text(status.to_string())
                .key("qr-status")
                .font(SMALL)
                .color(k.c.warning.fg)
                .wrap()
                .w_full(),
        );
    }
    let cancel = action_button("Cancel", ButtonVariant::Ghost)
        .disabled(busy)
        .on_press(|s: &mut State| s.close_modal())
        .build(k)
        .key("qr-cancel");
    let allow = action_button("Allow", ButtonVariant::Submit)
        .disabled(busy)
        .on_press(|s: &mut State| s.approve_qr_signin())
        .build(k)
        .key("qr-allow");
    Dialog::alert("qr-confirm", "Approve this sign-in?")
        .open(true)
        .width(DIALOG_WIDTH)
        .fit()
        .body_padded(true)
        .body_scrollable(true)
        .on_close(|s: &mut State| s.close_modal())
        .child(body)
        .footer(spread_footer(cancel, allow))
        .build(k, layers);
}

pub fn toast_layer(state: &State, k: &Kit) -> Option<El> {
    let toast = state.toast.as_ref()?;
    let (glyph, ink, role) = match toast.kind {
        ToastKind::Success => (&ic::CIRCLE_CHECK, k.c.success.icon, "status"),
        ToastKind::Error => (&ic::CIRCLE_X, k.c.danger.icon, "alert"),
    };
    let text_style = TextStyle::new(12.5, 500.0).lh(18.0).tracking(-0.02);
    let pill = row()
        .key(format!("toast-{}", toast.until_ms))
        .role(role)
        .h(38.0)
        .px(14.0)
        .gap(8.0)
        .center_y()
        .radius(k.radius.lg)
        .fill(k.c.layer_02)
        .box_shadow(inset_ring(k))
        .child(icon(glyph, 16.0).color(ink))
        .child(
            text(toast.text.clone())
                .font(text_style)
                .color(Color::WHITE)
                .max_w(420.0)
                .truncate(),
        );
    let pill = k.elevate(pill, &k.elevation.floating);
    Some(
        row()
            .key("toast-layer")
            .pin(Some(0.0), None, Some(0.0), Some(22.0))
            .justify_center()
            .items_center()
            .child(pill),
    )
}
