use rune::{
    col, el, icon, row, text, Align, Cx, El, LiveRegion, ScrollSpec, TextStyle, Transition, Tx,
};
use rune_kit::{
    Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant, Kit, Menu, MenuItem,
    SegmentedControl,
};
use rune_theme_opencode::icons as ic;

use crate::fcm::FcmStatus;
use crate::totp;
use crate::vault::Account;

use super::dialogs;
use super::state::{open_riot_account, State, Tab};
use super::style::{
    self, pressable, APP_TITLE, BODY, CODE, PAGE_TITLE, ROW_NAME, SECTION, SMALL, STEP_NUMBER,
    TIMER,
};
use super::update::open_release_page;

const ROW_HEIGHT: f32 = 56.0;
const LIST_PADDING: f32 = 4.0;
const EDGE_FADE: f32 = 24.0;
const MASKED_CODE: &str = "••• •••";
const URGENT_SECS: u64 = 5;

pub fn view(state: &State, cx: &mut Cx<State>) -> El {
    let k = style::kit();
    cx.focus_ring(2.0, 2.0, k.c.border_focus);
    let mut layers = Vec::new();

    let page = match state.tab {
        Tab::Accounts => accounts_page(state, k, &mut layers),
        Tab::Android => android_page(state, k),
    };

    let mut body = col()
        .key("app")
        .w_full()
        .h_full()
        .fill(k.c.page)
        .px(20.0)
        .pt(16.0)
        .pb(14.0)
        .gap(16.0)
        .child(header(state, k));
    if let Some(notice) = release_notice(state, k) {
        body = body.child(notice);
    }
    let body = body.child(page.transition(Transition::none()));

    dialogs::mount(state, k, &mut layers);
    if let Some(toast) = dialogs::toast_layer(state, k) {
        layers.push(toast);
    }
    rune_kit::root(body, layers)
}

fn header(state: &State, k: &Kit) -> El {
    row()
        .key("app-header")
        .w_full()
        .h(32.0)
        .gap(10.0)
        .center_y()
        .child(style::brand_mark(26.0))
        .child(
            text("Riot 2FA")
                .font(APP_TITLE)
                .color(k.c.text_base)
                .key("app-title"),
        )
        .child(el().grow(1.0))
        .child(nav(state, k))
}

fn nav(state: &State, k: &Kit) -> El {
    SegmentedControl::new(&["Codes", "Sign-in"], Some(state.tab.index()))
        .as_tabs()
        .width(Some(172.0))
        .label("Views")
        .segment_key(0, "tab-codes")
        .segment_key(1, "tab-android")
        .on_pick(|s: &mut State, index, _| s.pick_tab(index))
        .build(k)
        .key("view-tabs")
}

fn release_notice(state: &State, k: &Kit) -> Option<El> {
    let version = state.update.available()?;
    let button = pressable(
        Button::new("View release")
            .variant(ButtonVariant::Neutral)
            .control_size(ControlSize::Regular)
            .press_on_return(true)
            .on_press(open_release_page)
            .build(k),
    )
    .key("open-release-page");
    Some(
        style::card(k)
            .key("release-notice")
            .role("status")
            .child(
                row()
                    .w_full()
                    .px(14.0)
                    .py(11.0)
                    .gap(12.0)
                    .center_y()
                    .child(
                        col()
                            .grow(1.0)
                            .shrink()
                            .min_w(0.0)
                            .gap(1.0)
                            .items_start()
                            .child(
                                text(format!("Riot 2FA {version} is available"))
                                    .font(SECTION)
                                    .color(k.c.text_base),
                            )
                            .child(
                                text(format!(
                                    "You have {}. Riot 2FA never downloads or installs updates on its own.",
                                    env!("CARGO_PKG_VERSION")
                                ))
                                .font(SMALL)
                                .color(k.c.text_muted)
                                .wrap()
                                .w_full(),
                            ),
                    )
                    .child(button),
            ),
    )
}

fn accounts_page(state: &State, k: &Kit, layers: &mut Vec<El>) -> El {
    let page = col()
        .key("accounts-page")
        .w_full()
        .grow(1.0)
        .shrink()
        .min_h(0.0)
        .gap(12.0);

    if state.is_loading() {
        return page.child(loading_state(k));
    }
    if let Some(error) = &state.load_error {
        return page.child(load_error_state(error, k));
    }
    if state.accounts.is_empty() {
        return page.child(empty_state(k));
    }

    let mut list = col().key("accounts-list").w_full().padding(LIST_PADDING);
    for (index, account) in state.accounts.iter().enumerate() {
        list = list.child(account_row(state, index, account, k, layers));
    }
    let content_h = state.accounts.len() as f32 * ROW_HEIGHT + 2.0 * LIST_PADDING;
    let card = style::card(k)
        .key("accounts-card")
        .h(content_h)
        .shrink()
        .min_h(0.0)
        .clip_rounded(k.radius.lg)
        .child(
            col()
                .key("accounts-scroll")
                .w_full()
                .grow(1.0)
                .shrink()
                .min_h(0.0)
                .scroll(ScrollSpec::default())
                .scroll_edge_fade(EDGE_FADE)
                .child(list),
        );

    page.child(accounts_toolbar(state, k))
        .child(card)
        .child(accounts_footer(k))
}

fn accounts_toolbar(state: &State, k: &Kit) -> El {
    let urgent = state.clock.secs_left <= URGENT_SECS;
    let (ring, ink) = if urgent {
        (k.c.warning.icon, k.c.warning.fg)
    } else {
        (k.c.text_base, k.c.text_muted)
    };
    let countdown = row()
        .key("codes-countdown")
        .gap(9.0)
        .center_y()
        .child(style::countdown_ring(k, 18.0, state.clock.progress, ring))
        .child(
            row()
                .gap(5.0)
                .center_y()
                .child(text("New codes in").font(SMALL).color(k.c.text_muted))
                .child(
                    text(format!("{}s", state.clock.secs_left))
                        .key("codes-timer")
                        .font(TIMER)
                        .color(ink)
                        .live_region(LiveRegion::Off),
                ),
        );

    row()
        .key("accounts-toolbar")
        .w_full()
        .gap(8.0)
        .center_y()
        .child(countdown)
        .child(el().grow(1.0))
        .child(import_button("Import", ButtonVariant::Ghost, k))
        .child(add_button(k))
}

fn import_button(label: &str, variant: ButtonVariant, k: &Kit) -> El {
    pressable(
        Button::new(label)
            .variant(variant)
            .control_size(ControlSize::Large)
            .shortcut("mod+i")
            .press_on_return(true)
            .on_press(|s: &mut State| s.open_import())
            .build(k),
    )
    .key("open-import")
}

fn add_button(k: &Kit) -> El {
    pressable(
        Button::new("Add account")
            .variant(ButtonVariant::Submit)
            .icon(&ic::PLUS)
            .control_size(ControlSize::Large)
            .shortcut("mod+n")
            .press_on_return(true)
            .on_press(|s: &mut State| s.open_manual())
            .build(k),
    )
    .key("open-manual")
}

fn accounts_footer(k: &Kit) -> El {
    row()
        .key("accounts-footer")
        .w_full()
        .px(2.0)
        .gap(6.0)
        .center_y()
        .child(icon(&ic::LOCK, 13.0).color(k.c.icon_faint))
        .child(
            text("Stored only on this device")
                .font(SMALL)
                .color(k.c.text_faint),
        )
        .child(el().grow(1.0))
        .child(
            text("Click an account to copy its code")
                .font(SMALL)
                .color(k.c.text_faint),
        )
}

fn centered_state(key: &'static str) -> El {
    col()
        .key(key)
        .w_full()
        .grow(1.0)
        .shrink()
        .min_h(0.0)
        .center()
        .gap(6.0)
        .px(24.0)
        .pb(32.0)
}

fn state_title(title: &str, k: &Kit) -> El {
    text(title.to_string())
        .font(PAGE_TITLE)
        .color(k.c.text_base)
        .mt(12.0)
}

fn state_body(body: &str, k: &Kit) -> El {
    text(body.to_string())
        .font(BODY)
        .color(k.c.text_muted)
        .wrap()
        .align(Align::Center)
        .max_w(340.0)
}

fn empty_state(k: &Kit) -> El {
    centered_state("accounts-empty")
        .child(style::brand_mark(44.0))
        .child(state_title("Add your first account", k))
        .child(state_body(
            "Paste its secret key or import a share code. To set one up with your Riot login instead, open Sign-in.",
            k,
        ))
        .child(
            row()
                .gap(8.0)
                .mt(14.0)
                .child(import_button("Import share code", ButtonVariant::Neutral, k))
                .child(add_button(k)),
        )
}

fn loading_state(k: &Kit) -> El {
    centered_state("accounts-loading")
        .role("status")
        .transition(Transition::opacity())
        .child(icon(&ic::LOCK, 24.0).color(k.c.icon_muted))
        .child(state_title("Unlocking your accounts", k))
        .child(state_body(
            "Reading the encryption key from your system credential store.",
            k,
        ))
}

fn load_error_state(error: &str, k: &Kit) -> El {
    let detail = row()
        .key("load-error-detail")
        .w_full()
        .max_w(404.0)
        .px(12.0)
        .py(10.0)
        .radius(k.radius.md)
        .fill(k.c.bg_deep)
        .child(
            text(error.to_string())
                .font(TextStyle::new(11.5, 450.0).mono().lh(18.0))
                .color(k.c.text_muted)
                .wrap_anywhere()
                .w_full(),
        );

    centered_state("accounts-load-error")
        .child(icon(&ic::WARNING, 26.0).color(k.c.danger.icon))
        .child(state_title("Accounts couldn't be loaded", k))
        .child(state_body(
            "Riot 2FA stopped before changing your saved accounts. Check the vault file, then try again.",
            k,
        ))
        .child(detail.mt(10.0))
        .child(
            pressable(
                Button::new("Try again")
                    .variant(ButtonVariant::Neutral)
                    .icon(&ic::REFRESH)
                    .control_size(ControlSize::Large)
                    .press_on_return(true)
                    .on_press(|s: &mut State| s.retry_load())
                    .build(k),
            )
            .key("retry-load")
            .mt(12.0),
        )
}

pub(super) fn account_avatar(name: &str, size: f32, k: &Kit) -> El {
    let initial = name
        .chars()
        .find(|c| c.is_alphanumeric())
        .map_or_else(|| "#".to_string(), |c| c.to_uppercase().collect());
    el().size(size, size)
        .radius(size * 0.28)
        .fill(k.c.layer_03)
        .center()
        .child(
            text(initial)
                .font(TextStyle::new(size * 0.4, 560.0).lh(size * 0.5))
                .color(k.c.text_muted),
        )
        .a11y_hidden()
}

fn account_row(
    state: &State,
    index: usize,
    account: &Account,
    k: &Kit,
    layers: &mut Vec<El>,
) -> El {
    let revealed = state.revealed.get(index).copied().unwrap_or(false);
    let code = totp::totp_sha256_at(&account.seed, state.clock.unix).ok();
    let (code_display, code_color) = match (&code, revealed) {
        (None, _) => ("Invalid key".to_string(), k.c.danger.fg),
        (Some(_), false) => (MASKED_CODE.to_string(), k.c.text_faint),
        (Some(code), true) => (format!("{} {}", &code[..3], &code[3..]), k.c.text_base),
    };
    let copied = state.copied_feedback(&account.seed);

    let name = text(account.name.clone())
        .key(format!("account-name-{index}"))
        .font(ROW_NAME)
        .color(k.c.text_base)
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .truncate()
        .help_when_truncated(account.name.clone());

    let code = row().center_y().child(
        row()
            .key(format!("row-code-slot-{code_display}"))
            .transition(style::swap())
            .child(
                text(code_display)
                    .key(format!("row-code-{index}"))
                    .font(if code.is_some() { CODE } else { SMALL })
                    .color(code_color)
                    .dir(rune::Direction::Ltr),
            ),
    );

    let (glyph, glyph_ink) = if copied {
        (&ic::CHECK, k.c.success.icon)
    } else {
        (&ic::COPY, k.c.icon_faint)
    };
    let mut copy_glyph = icon(glyph, 16.0).color(glyph_ink);
    if !copied {
        copy_glyph = copy_glyph.group_color(k.c.icon_base);
    }
    let copy_mark = el().size(16.0, 16.0).center().child(
        copy_glyph
            .key(if copied { "copied" } else { "copy" })
            .transition(style::swap())
            .a11y_hidden(),
    );

    let copy = row()
        .key(format!("row-copy-{index}"))
        .role("button")
        .label(if copied {
            format!("Code copied for {}", account.name)
        } else {
            format!("Copy code for {}", account.name)
        })
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .h_full()
        .pl(8.0)
        .pr(6.0)
        .gap(12.0)
        .center_y()
        .radius(k.radius.md)
        .hover_group()
        .press_on_return()
        .on_press(move |s: &mut State, tx: &mut Tx| s.copy_code(index, tx))
        .press_scale(0.99)
        .press_motion(
            rune::Curve::tween(0.1, style::EASE_OUT),
            rune::Curve::tween(0.16, style::EASE_OUT),
        )
        .child(account_avatar(&account.name, 32.0, k))
        .child(name)
        .child(code)
        .child(copy_mark);

    let reveal_label = if revealed {
        format!("Hide code for {}", account.name)
    } else {
        format!("Show code for {}", account.name)
    };
    let reveal = pressable(
        IconButton::new(if revealed {
            &ic::OUTLINE_EYE_SLASH
        } else {
            &ic::EYE
        })
        .variant(IconButtonVariant::GhostMuted)
        .label(reveal_label)
        .help(if revealed { "Hide code" } else { "Show code" })
        .press_on_return(true)
        .on_press(move |s: &mut State| s.toggle_reveal(index))
        .build(k),
    )
    .key(format!("row-reveal-{index}"));

    let menu_label = format!("More actions for {}", account.name);
    let menu_trigger = style::pressable(
        IconButton::new(&ic::OUTLINE_DOTS)
            .variant(IconButtonVariant::GhostMuted)
            .label(menu_label.clone())
            .help(menu_label)
            .expanded(state.menu_open == Some(index))
            .press_on_return(true)
            .on_press(move |s: &mut State| s.toggle_menu(index))
            .build(k),
    )
    .key(format!("account-menu-{index}"));

    let menu = Menu::new(format!("row-actions-menu-{index}"))
        .label(format!("Actions for {}", account.name))
        .min_width(208.0)
        .trigger(menu_trigger)
        .item(
            MenuItem::new("View secret")
                .key("row-action-view-secret")
                .icon(&ic::LOCK)
                .on_select(move |s: &mut State| s.open_secret(index)),
        )
        .item(
            MenuItem::new("Copy secret")
                .key("row-action-copy-secret")
                .icon(&ic::COPY)
                .on_select_tx(move |s: &mut State, tx: &mut Tx| s.copy_secret(index, tx)),
        )
        .separator()
        .item(
            MenuItem::new("Share account")
                .key("row-action-share")
                .icon(&ic::SHARE)
                .on_select(move |s: &mut State| s.open_share(index)),
        )
        .separator()
        .item(
            MenuItem::new("Remove account")
                .key("row-action-remove")
                .icon(&ic::TRASH)
                .danger(true)
                .on_select(move |s: &mut State| s.ask_remove(index)),
        )
        .open(state.menu_open == Some(index))
        .on_close(|s: &mut State| s.close_menu())
        .build(k, layers);

    let actions = row()
        .key(format!("account-actions-{index}"))
        .gap(2.0)
        .center_y()
        .child(reveal)
        .child(menu);

    row()
        .key(format!("account-row-{index}"))
        .w_full()
        .h(ROW_HEIGHT)
        .pr(8.0)
        .gap(4.0)
        .center_y()
        .radius(k.radius.md)
        .hover(k.c.hover)
        .child(copy)
        .child(actions)
}

fn android_page(state: &State, k: &Kit) -> El {
    let content = col()
        .key("android-content")
        .w_full()
        .gap(24.0)
        .pb(8.0)
        .child(android_push_card(state, k))
        .child(android_accounts(state, k))
        .child(android_phone_guide(state, k))
        .child(android_notice(k));

    col()
        .key("android-page")
        .w_full()
        .grow(1.0)
        .shrink()
        .min_h(0.0)
        .child(
            col()
                .key("android-scroll")
                .w_full()
                .grow(1.0)
                .shrink()
                .min_h(0.0)
                .scroll(ScrollSpec::default())
                .scroll_edge_fade(EDGE_FADE)
                .child(content),
        )
}

fn android_push_card(state: &State, k: &Kit) -> El {
    let (title, detail, tone) = match &state.fcm_status {
        FcmStatus::Ready => (
            "Ready for sign-in approvals",
            "Keep Riot 2FA running, even in the tray. When someone signs in to a linked account, you can allow or refuse it here.",
            k.c.success.icon,
        ),
        FcmStatus::Starting => (
            "Connecting to Riot's push service…",
            "Sign-in approvals start working once this device is connected.",
            k.c.warning.icon,
        ),
        FcmStatus::Unavailable(reason) => (
            "Sign-in approvals are unavailable",
            reason.as_str(),
            k.c.danger.icon,
        ),
    };
    let disabled = !state.storage_ready() || state.login_busy || state.qr_busy;
    let add = pressable(
        Button::new("Add with Riot login")
            .variant(ButtonVariant::Submit)
            .control_size(ControlSize::Large)
            .press_on_return(true)
            .disabled(disabled)
            .on_press(|state: &mut State| state.start_login())
            .build(k),
    )
    .key("android-add-login");
    let scan = pressable(
        Button::new(if state.qr_busy {
            "Scanning screen…"
        } else {
            "Sign in with QR"
        })
        .variant(ButtonVariant::Neutral)
        .icon(&style::QR_SCAN)
        .control_size(ControlSize::Large)
        .press_on_return(true)
        .disabled(disabled)
        .on_press(|state: &mut State| state.start_qr_scan())
        .build(k),
    )
    .key("android-scan-qr");

    style::card(k).key("android-push-card").child(
        col()
            .w_full()
            .padding(16.0)
            .gap(14.0)
            .items_start()
            .child(
                row()
                    .key("android-listener-status")
                    .role("status")
                    .w_full()
                    .gap(10.0)
                    .items_start()
                    .child(el().size(8.0, 8.0).radius(4.0).fill(tone).mt(5.0))
                    .child(
                        col()
                            .grow(1.0)
                            .shrink()
                            .min_w(0.0)
                            .gap(3.0)
                            .items_start()
                            .child(text(title).font(SECTION).color(k.c.text_base))
                            .child(
                                text(detail.to_string())
                                    .font(BODY)
                                    .color(k.c.text_muted)
                                    .wrap()
                                    .w_full(),
                            ),
                    ),
            )
            .child(row().pl(18.0).gap(8.0).center_y().child(add).child(scan)),
    )
}

fn section_header(title: &str, detail: String, k: &Kit) -> El {
    row()
        .w_full()
        .px(2.0)
        .gap(8.0)
        .center_y()
        .child(text(title.to_string()).font(SECTION).color(k.c.text_base))
        .child(el().grow(1.0))
        .child(text(detail).font(SMALL).color(k.c.text_faint))
}

fn android_accounts(state: &State, k: &Kit) -> El {
    let total = state.accounts.len();
    let linked = state
        .accounts
        .iter()
        .filter(|account| account.has_sso())
        .count();
    let summary = if state.storage_ready() && total > 0 {
        format!("{linked} of {total} linked to Riot")
    } else {
        String::new()
    };

    let message = |key: &'static str, title: &str, body: &str| {
        col()
            .key(key)
            .w_full()
            .padding(16.0)
            .gap(2.0)
            .items_start()
            .child(text(title.to_string()).font(ROW_NAME).color(k.c.text_base))
            .child(
                text(body.to_string())
                    .font(SMALL)
                    .color(k.c.text_muted)
                    .wrap()
                    .w_full(),
            )
    };
    let content = if state.is_loading() {
        message(
            "android-accounts-loading",
            "Unlocking your accounts",
            "This usually takes a moment.",
        )
    } else if state.load_error.is_some() {
        message(
            "android-accounts-error",
            "Accounts couldn't be loaded",
            "Riot login and QR sign-in stay off until they do. Open Codes and choose Try again.",
        )
    } else if total == 0 {
        message(
            "android-accounts-empty",
            "No accounts yet",
            "Add one with your Riot login, or import a share code from Codes.",
        )
    } else {
        let mut list = col()
            .key("android-accounts-list")
            .w_full()
            .px(12.0)
            .py(LIST_PADDING);
        for (index, account) in state.accounts.iter().enumerate() {
            list = list.child(android_account_row(index, account, k));
        }
        list
    };

    col()
        .key("android-accounts")
        .w_full()
        .gap(8.0)
        .child(section_header("Accounts", summary, k))
        .child(style::card(k).key("android-accounts-card").child(content))
}

fn android_account_row(index: usize, account: &Account, k: &Kit) -> El {
    let (status, ink) = match (account.has_sso(), account.puuid.is_some()) {
        (true, true) => ("Approvals and QR", k.c.text_base),
        (true, false) => ("QR only", k.c.text_muted),
        (false, _) => ("Codes only", k.c.text_faint),
    };
    row()
        .key(format!("android-account-row-{index}"))
        .w_full()
        .h(48.0)
        .gap(12.0)
        .center_y()
        .child(account_avatar(&account.name, 28.0, k))
        .child(
            text(account.name.clone())
                .key(format!("android-account-name-{index}"))
                .font(ROW_NAME)
                .color(k.c.text_base)
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .truncate()
                .help_when_truncated(account.name.clone()),
        )
        .child(
            text(status)
                .key(format!("android-account-status-{index}"))
                .font(SMALL)
                .color(ink),
        )
}

const PHONE_STEPS: [(&str, &str); 5] = [
    (
        "Open your Riot Account page",
        "Sign in at account.riotgames.com. Riot 2FA opens it in your browser and never sees your password.",
    ),
    (
        "Turn on email codes first",
        "Riot requires email-based multi-factor authentication before Riot Mobile can be activated.",
    ),
    (
        "Sign in to Riot Mobile on your phone",
        "Install the official app and use the same Riot account.",
    ),
    (
        "Choose Activate next to Riot Mobile",
        "It is on the Riot Account page, under Multi-factor authentication.",
    ),
    (
        "Scan the QR code Riot shows",
        "Your phone then approves sign-ins for this account.",
    ),
];

fn android_phone_guide(state: &State, k: &Kit) -> El {
    let open = state.phone_guide_open;
    let toggle = row()
        .key("android-phone-header")
        .role("button")
        .label("Use the official phone app instead")
        .expanded(open)
        .w_full()
        .px(16.0)
        .h(48.0)
        .gap(12.0)
        .center_y()
        .radius(k.radius.lg)
        .hover(k.c.hover)
        .press_on_return()
        .on_press(|s: &mut State| s.phone_guide_open = !s.phone_guide_open)
        .child(
            text("Use the official phone app instead")
                .font(ROW_NAME)
                .color(k.c.text_base)
                .grow(1.0),
        )
        .child(
            icon(&ic::OUTLINE_CHEVRON_RIGHT, 16.0)
                .color(k.c.icon_muted)
                .rotate(if open {
                    std::f32::consts::FRAC_PI_2
                } else {
                    0.0
                })
                .motion(k.motion.control),
        );
    let mut card = style::card(k)
        .key("android-phone-guide")
        .clip_rounded(k.radius.lg)
        .child(toggle);
    if open {
        let mut steps = col()
            .key("android-phone-steps")
            .w_full()
            .px(16.0)
            .pt(4.0)
            .pb(16.0)
            .gap(14.0)
            .items_start()
            .transition(style::swap());
        for (index, (title, body)) in PHONE_STEPS.into_iter().enumerate() {
            let number = index + 1;
            steps = steps.child(
                row()
                    .key(format!("android-phone-step-{number}"))
                    .w_full()
                    .gap(12.0)
                    .items_start()
                    .child(
                        text(number.to_string())
                            .font(STEP_NUMBER)
                            .color(k.c.text_faint)
                            .w(12.0),
                    )
                    .child(
                        col()
                            .grow(1.0)
                            .shrink()
                            .min_w(0.0)
                            .items_start()
                            .child(text(title).font(ROW_NAME).color(k.c.text_base))
                            .child(text(body).font(SMALL).color(k.c.text_muted).wrap().w_full()),
                    ),
            );
        }
        steps = steps.child(
            pressable(
                Button::new("Open Riot Account")
                    .variant(ButtonVariant::Neutral)
                    .trailing_with(|ink| icon(&ic::ARROW_UP_RIGHT, 16.0).color(ink))
                    .control_size(ControlSize::Large)
                    .press_on_return(true)
                    .on_press(open_riot_account)
                    .build(k),
            )
            .key("open-riot-account")
            .ml(24.0),
        );
        card = card.child(steps);
    }
    card
}

fn android_notice(k: &Kit) -> El {
    text("Only link accounts you own. Riot login opens in a separate browser window, so this app never sees your password. Sessions stay in your encrypted local vault. Sign-in coordinates are looked up with OpenStreetMap.")
        .key("android-notice")
        .font(SMALL)
        .color(k.c.text_faint)
        .wrap()
        .w_full()
        .px(2.0)
}
