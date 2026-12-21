use rune::{col, el, icon, row, text, Align, Cx, El, ScrollSpec, TextStyle, Tx};
use rune_kit::{
    Button, ButtonVariant, Callout, CalloutVariant, ControlSize, IconButton, IconButtonVariant,
    Kit, Menu, MenuItem, SegmentedControl,
};
use rune_theme_opencode::icons as ic;

use crate::totp;
use crate::vault::Account;

use super::dialogs;
use super::state::{open_riot_account, State, Tab};
use super::update::open_release_page;
use super::style::{
    self, APP_SUBTITLE, APP_TITLE, BODY, CODE, PAGE_TITLE, RIOT_ACCOUNT_URL, ROW_NAME, SECRET_MONO,
    SECTION, SMALL, STEP_NUMBER, STEP_TITLE, TIMER,
};

const ROW_HEIGHT: f32 = 88.0;
const MASKED_CODE: &str = "••• •••";
const MASKED_SECRET: &str = "•••• •••• •••• ••••";
const FOOTER_HINT: &str = "Ctrl/⌘ N add · Ctrl/⌘ I import";

pub fn view(state: &State, cx: &mut Cx<State>) -> El {
    let k = rune_theme_opencode::kit(true);
    let (_, window_h) = cx.window_size();
    let mut layers = Vec::new();

    let page = match state.tab {
        Tab::Accounts => accounts_page(state, k, &mut layers, window_h),
        Tab::Mobile => mobile_page(k),
    };

    let mut body = col()
        .key("app")
        .w_full()
        .h_full()
        .fill(k.c.page)
        .px(24.0)
        .pt(18.0)
        .pb(16.0)
        .gap(14.0)
        .child(header(k))
        .child(nav(state, k));
    if let Some(notice) = release_notice(state, k) {
        body = body.child(notice);
    }
    let body = body.child(page);

    dialogs::mount(state, k, &mut layers);
    if let Some(toast) = dialogs::toast_layer(state, k) {
        layers.push(toast);
    }
    rune_kit::root(body, layers)
}

fn header(k: &Kit) -> El {
    let badge = row()
        .key("local-only-badge")
        .role("status")
        .h(24.0)
        .px(9.0)
        .gap(6.0)
        .center_y()
        .radius(12.0)
        .fill(k.c.layer_01)
        .box_shadow(style::inset_ring(k))
        .child(el().size(6.0, 6.0).radius(3.0).fill(k.c.success.icon))
        .child(
            text("Local only")
                .font(TextStyle::new(11.0, 520.0).lh(16.0).tracking(0.03))
                .color(k.c.text_muted),
        );

    row()
        .key("app-header")
        .w_full()
        .h(38.0)
        .gap(12.0)
        .center_y()
        .child(style::brand_mark(k, 36.0))
        .child(
            col()
                .gap(1.0)
                .items_start()
                .child(
                    text("Riot 2FA")
                        .font(APP_TITLE)
                        .color(k.c.text_base)
                        .key("app-title"),
                )
                .child(
                    text("Local desktop authenticator")
                        .font(APP_SUBTITLE)
                        .color(k.c.text_muted),
                ),
        )
        .child(el().grow(1.0))
        .child(badge)
}

fn nav(state: &State, k: &Kit) -> El {
    SegmentedControl::new(&["Codes", "Riot Mobile"], Some(state.tab.index()))
        .icons(&[Some(&ic::SHIELD), Some(&style::PHONE)])
        .as_tabs()
        .width(None)
        .label("Views")
        .segment_key(0, "tab-codes")
        .segment_key(1, "tab-riot-mobile")
        .on_pick(|s: &mut State, index, _| s.pick_tab(index))
        .build(k)
        .key("view-tabs")
}

fn release_notice(state: &State, k: &Kit) -> Option<El> {
    let version = state.update.available()?;
    let button = Button::new("View release")
        .variant(ButtonVariant::Neutral)
        .icon(&ic::ARROW_UP_RIGHT)
        .control_size(ControlSize::Small)
        .press_on_return(true)
        .on_press(open_release_page)
        .build(k)
        .key("open-release-page");
    Some(
        Callout::new()
            .variant(CalloutVariant::Info)
            .title(format!("Riot 2FA {version} is available"))
            .description(format!(
                "You're on {}. Opens the official GitHub release page in your browser; Riot 2FA never downloads or installs updates.",
                env!("CARGO_PKG_VERSION")
            ))
            .trailing(button)
            .build(k)
            .key("release-notice"),
    )
}

fn accounts_page(state: &State, k: &Kit, layers: &mut Vec<El>, window_h: f32) -> El {
    let ready = state.storage_ready();
    let loading = state.is_loading();
    let populated = ready && !state.accounts.is_empty();
    let notice_space = if state.update.available().is_some() {
        96.0
    } else {
        0.0
    };
    let max_card_h = (window_h - 204.0 - notice_space).max(140.0);

    let (count_label, subtitle, subtitle_color) = if loading {
        (
            "Loading…".to_string(),
            "Unlocking your saved accounts.".to_string(),
            k.c.text_muted,
        )
    } else if state.load_error.is_some() {
        (
            "Load failed".to_string(),
            "Writing is disabled to protect your saved file.".to_string(),
            k.c.danger.fg,
        )
    } else {
        let noun = match state.accounts.len() {
            1 => "1 account".to_string(),
            n => format!("{n} accounts"),
        };
        (
            noun,
            "HMAC-SHA256 · 6 digits · 30-second period".to_string(),
            k.c.text_muted,
        )
    };

    let mut toolbar = row()
        .key("accounts-toolbar")
        .w_full()
        .gap(8.0)
        .center_y()
        .child(
            col()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .gap(2.0)
                .items_start()
                .child(
                    row()
                        .gap(8.0)
                        .center_y()
                        .child(
                            text("Authenticator codes")
                                .font(SECTION)
                                .color(k.c.text_base),
                        )
                        .child(text(count_label).font(k.ty.small_medium.lh(16.0)).color(
                            if !loading && state.load_error.is_some() {
                                k.c.danger.fg
                            } else {
                                k.c.text_muted
                            },
                        )),
                )
                .child(text(subtitle).font(SMALL).color(subtitle_color).truncate()),
        );

    if populated {
        toolbar = toolbar
            .child(
                Button::new("Import")
                    .variant(ButtonVariant::Neutral)
                    .icon(&ic::DOWNLOAD)
                    .control_size(ControlSize::Large)
                    .shortcut("mod+i")
                    .press_on_return(true)
                    .on_press(|s: &mut State| s.open_import())
                    .build(k)
                    .key("open-import"),
            )
            .child(
                Button::new("Add account")
                    .variant(ButtonVariant::Submit)
                    .icon(&ic::PLUS)
                    .control_size(ControlSize::Large)
                    .shortcut("mod+n")
                    .press_on_return(true)
                    .on_press(|s: &mut State| s.open_manual())
                    .build(k)
                    .key("open-manual"),
            );
    }

    let mut card = style::card(k)
        .key("accounts-card")
        .clip_rounded(k.radius.lg);

    if loading {
        card = card.h(max_card_h).child(loading_state(k));
    } else if let Some(error) = &state.load_error {
        card = card.h(max_card_h).child(load_error_state(error, k));
    } else if state.accounts.is_empty() {
        card = card.h(max_card_h).child(empty_state(k));
    } else {
        let separators = state.accounts.len().saturating_sub(1) as f32 * 0.5;
        let content_h = state.accounts.len() as f32 * ROW_HEIGHT + separators + 2.0;
        let card_h = content_h.min(max_card_h);

        let mut list = col().key("accounts-list").w_full().px(16.0);
        for (index, account) in state.accounts.iter().enumerate() {
            if index > 0 {
                list = list.child(style::divider(k).key(format!("account-divider-{index}")));
            }
            list = list.child(account_row(state, index, account, k, layers));
        }
        card = card.h(card_h).child(
            col()
                .key("accounts-scroll")
                .w_full()
                .grow(1.0)
                .shrink()
                .min_h(0.0)
                .scroll(ScrollSpec::default())
                .child(list),
        );
    }

    let footer = row()
        .key("accounts-footer")
        .w_full()
        .h(18.0)
        .gap(6.0)
        .center_y()
        .child(icon(&ic::LOCK, 12.0).color(k.c.icon_faint))
        .child(
            text("Secrets stay on this device and are never synced.")
                .font(SMALL)
                .color(k.c.text_muted)
                .truncate(),
        )
        .child(el().grow(1.0))
        .child(text(FOOTER_HINT).font(SMALL).color(k.c.text_faint));

    col()
        .key("accounts-page")
        .w_full()
        .grow(1.0)
        .shrink()
        .min_h(0.0)
        .gap(10.0)
        .child(toolbar)
        .child(card)
        .child(footer)
}

fn empty_state(k: &Kit) -> El {
    let mark = el()
        .size(52.0, 52.0)
        .radius(15.0)
        .fill(k.alpha(style::brand_red(), 0.14))
        .center()
        .box_shadow(style::inset_ring(k))
        .child(icon(&ic::SHIELD, 26.0).color(style::brand_red()));

    let add = Button::new("Add account")
        .variant(ButtonVariant::Submit)
        .icon(&ic::PLUS)
        .control_size(ControlSize::Large)
        .shortcut("mod+n")
        .press_on_return(true)
        .on_press(|s: &mut State| s.open_manual())
        .build(k)
        .key("open-manual");
    let import = Button::new("Import share code")
        .variant(ButtonVariant::Neutral)
        .icon(&ic::DOWNLOAD)
        .control_size(ControlSize::Large)
        .shortcut("mod+i")
        .press_on_return(true)
        .on_press(|s: &mut State| s.open_import())
        .build(k)
        .key("open-import");

    col()
        .key("accounts-empty")
        .w_full()
        .h_full()
        .center()
        .gap(8.0)
        .px(32.0)
        .child(mark)
        .child(
            text("No accounts yet")
                .font(PAGE_TITLE)
                .color(k.c.text_base)
                .mt(2.0),
        )
        .child(
            text("Add a Riot account with a Base32 secret or otpauth://totp link. Codes are generated on this device and never leave it.")
                .font(BODY)
                .color(k.c.text_muted)
                .wrap()
                .align(Align::Center)
                .max_w(360.0),
        )
        .child(row().gap(8.0).mt(8.0).child(import).child(add))
        .child(
            text("Tab to move · Enter to act · Esc to close dialogs")
                .font(SMALL)
                .color(k.c.text_faint)
                .mt(4.0),
        )
}

fn loading_state(k: &Kit) -> El {
    col()
        .key("accounts-loading")
        .w_full()
        .h_full()
        .center()
        .gap(8.0)
        .px(32.0)
        .child(
            el().size(48.0, 48.0)
                .radius(14.0)
                .fill(k.c.layer_02)
                .center()
                .box_shadow(style::inset_ring(k))
                .child(icon(&ic::LOCK, 24.0).color(k.c.text_muted)),
        )
        .child(
            text("Unlocking your accounts")
                .font(PAGE_TITLE)
                .color(k.c.text_base)
                .mt(2.0),
        )
        .child(
            text("Reading the vault encryption key from your system credential store.")
                .font(BODY)
                .color(k.c.text_muted)
                .wrap()
                .align(Align::Center)
                .max_w(360.0),
        )
}

fn load_error_state(error: &str, k: &Kit) -> El {
    let detail = row()
        .key("load-error-detail")
        .w_full()
        .max_w(404.0)
        .px(12.0)
        .py(9.0)
        .radius(k.radius.md)
        .fill(k.c.bg_deep)
        .box_shadow(style::inset_ring(k))
        .child(
            text(error.to_string())
                .font(TextStyle::new(11.0, 450.0).mono().lh(17.0))
                .color(k.c.danger.fg)
                .wrap_anywhere()
                .w_full(),
        );

    col()
        .key("accounts-load-error")
        .w_full()
        .h_full()
        .center()
        .gap(8.0)
        .px(32.0)
        .child(
            el()
                .size(48.0, 48.0)
                .radius(14.0)
                .fill(k.c.danger.bg)
                .center()
                .box_shadow(style::inset_ring(k))
                .child(icon(&ic::WARNING, 24.0).color(k.c.danger.fg)),
        )
        .child(
            text("Accounts couldn't be loaded")
                .font(PAGE_TITLE)
                .color(k.c.text_base)
                .mt(2.0),
        )
        .child(
            text("Riot 2FA stopped before changing your saved accounts. Check the vault file, then try again.")
                .font(BODY)
                .color(k.c.text_muted)
                .wrap()
                .align(Align::Center)
                .max_w(376.0),
        )
        .child(detail.mt(4.0))
        .child(
            Button::new("Try again")
                .variant(ButtonVariant::Neutral)
                .icon(&ic::REFRESH)
                .control_size(ControlSize::Large)
                .press_on_return(true)
                .on_press(|s: &mut State| s.retry_load())
                .build(k)
                .key("retry-load")
                .mt(6.0),
        )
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
    let urgent = state.clock.secs_left <= 5;
    let code_display = match (&code, revealed) {
        (Some(code), true) => format!("{} {}", &code[..3], &code[3..]),
        (Some(_), false) => MASKED_CODE.to_string(),
        (None, _) => "------".to_string(),
    };
    let code_color = match (&code, revealed) {
        (None, _) => k.c.danger.fg,
        (Some(_), false) => k.c.text_faint,
        (Some(_), true) if urgent => k.c.warning.fg,
        (Some(_), true) => k.c.text_base,
    };
    let bar_color = if urgent {
        k.c.warning.icon
    } else {
        k.c.bg_accent
    };
    let copied = state.copied_feedback(&account.seed);

    let initial = account
        .name
        .trim()
        .chars()
        .find(|c| !c.is_whitespace())
        .and_then(|c| c.to_uppercase().next())
        .unwrap_or('?');
    let avatar = el()
        .size(32.0, 32.0)
        .radius(8.0)
        .fill(rune_kit::over(
            k.alpha(style::brand_red(), 0.15),
            k.c.layer_01,
        ))
        .box_shadow(style::inset_ring(k))
        .center()
        .child(
            text(initial.to_string())
                .font(TextStyle::new(13.0, 620.0).lh(16.0))
                .color(k.c.text_base),
        )
        .a11y_hidden();

    let identity = col()
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .gap(4.0)
        .items_start()
        .child(
            text(account.name.clone())
                .key(format!("account-name-{index}"))
                .font(ROW_NAME)
                .color(k.c.text_base)
                .truncate(),
        )
        .child(
            row()
                .key(format!("account-secret-mask-{index}"))
                .gap(5.0)
                .center_y()
                .child(icon(&ic::LOCK, 11.0).color(k.c.icon_faint))
                .child(
                    text(MASKED_SECRET)
                        .font(SECRET_MONO)
                        .color(k.c.text_muted)
                        .truncate(),
                ),
        );

    let progress = state.clock.progress.clamp(0.0, 1.0);
    let monitor = col()
        .items_end()
        .gap(3.0)
        .child(
            text(code_display)
                .key(format!("row-code-{index}"))
                .font(CODE)
                .color(code_color)
                .dir(rune::Direction::Ltr),
        )
        .child(
            row()
                .gap(8.0)
                .center_y()
                .child(
                    el().key(format!("row-progress-{index}"))
                        .w(62.0)
                        .h(3.0)
                        .radius(1.5)
                        .fill(k.c.layer_03)
                        .child(el().h(3.0).w_frac(progress).radius(1.5).fill(bar_color)),
                )
                .child(
                    row().w(26.0).justify_end().child(
                        text(format!("{:02}s", state.clock.secs_left))
                            .key(format!("row-timer-{index}"))
                            .font(TIMER)
                            .color(if urgent {
                                k.c.warning.fg
                            } else {
                                k.c.text_muted
                            }),
                    ),
                ),
        );

    let reveal_label = if revealed {
        format!("Hide code for {}", account.name)
    } else {
        format!("Show code for {}", account.name)
    };
    let reveal = IconButton::new(if revealed {
        &ic::OUTLINE_EYE_SLASH
    } else {
        &ic::EYE
    })
    .variant(if revealed {
        IconButtonVariant::Ghost
    } else {
        IconButtonVariant::GhostMuted
    })
    .label(reveal_label.clone())
    .help(reveal_label)
    .pressed(revealed)
    .press_on_return(true)
    .on_press(move |s: &mut State| s.toggle_reveal(index))
    .build(k)
    .key(format!("row-reveal-{index}"));

    let copy_label = if copied {
        format!("Code copied for {}", account.name)
    } else {
        format!("Copy code for {}", account.name)
    };
    let copy = IconButton::new(if copied { &ic::CHECK } else { &ic::COPY })
        .variant(if copied {
            IconButtonVariant::Ghost
        } else {
            IconButtonVariant::GhostMuted
        })
        .label(copy_label.clone())
        .help(copy_label)
        .pressed(copied)
        .press_on_return(true)
        .on_press(move |s: &mut State, tx: &mut Tx| s.copy_code(index, tx))
        .build(k)
        .key(format!("row-copy-{index}"));

    let menu_label = format!("More actions for {}", account.name);
    let menu_trigger = IconButton::new(&ic::OUTLINE_DOTS)
        .variant(IconButtonVariant::GhostMuted)
        .label(menu_label.clone())
        .help(menu_label)
        .expanded(state.menu_open == Some(index))
        .press_on_return(true)
        .on_press(move |s: &mut State| s.toggle_menu(index))
        .build(k)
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
        .child(copy)
        .child(menu);

    row()
        .key(format!("account-row-{index}"))
        .w_full()
        .h(ROW_HEIGHT)
        .gap(12.0)
        .center_y()
        .child(avatar)
        .child(identity)
        .child(monitor)
        .child(actions)
}

fn mobile_page(k: &Kit) -> El {
    let header = row()
        .key("mobile-header")
        .w_full()
        .gap(8.0)
        .center_y()
        .child(
            col()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .gap(2.0)
                .items_start()
                .child(text("Riot Mobile setup").font(SECTION).color(k.c.text_base))
                .child(
                    text("Use Riot's official phone app for sign-in approvals.")
                        .font(SMALL)
                        .color(k.c.text_muted)
                        .truncate(),
                ),
        )
        .child(
            row()
                .h(24.0)
                .px(9.0)
                .gap(6.0)
                .center_y()
                .radius(12.0)
                .fill(k.c.layer_01)
                .box_shadow(style::inset_ring(k))
                .child(icon(&style::PHONE, 13.0).color(k.c.icon_muted))
                .child(
                    text("Official app")
                        .font(TextStyle::new(11.0, 520.0).lh(16.0).tracking(0.03))
                        .color(k.c.text_muted),
                ),
        );

    let content = col()
        .key("mobile-content")
        .w_full()
        .gap(12.0)
        .pb(4.0)
        .child(steps_card(k))
        .child(boundary_callout(k))
        .child(local_note(k));

    let scroller = col()
        .key("mobile-scroll")
        .w_full()
        .grow(1.0)
        .shrink()
        .min_h(0.0)
        .scroll(ScrollSpec::default())
        .child(content);

    col()
        .key("mobile-page")
        .w_full()
        .grow(1.0)
        .shrink()
        .min_h(0.0)
        .gap(10.0)
        .child(header)
        .child(scroller)
}

fn steps_card(k: &Kit) -> El {
    let open_button = Button::new("Open Riot Account")
        .variant(ButtonVariant::Submit)
        .icon(&ic::GLOBE)
        .control_size(ControlSize::Large)
        .press_on_return(true)
        .on_press(open_riot_account)
        .build(k)
        .key("open-riot-account");
    let open_action = row().gap(10.0).center_y().child(open_button).child(
        text(RIOT_ACCOUNT_URL)
            .font(SECRET_MONO)
            .color(k.c.text_muted)
            .truncate(),
    );

    let steps: [(u8, &str, &str, Option<El>); 5] = [
        (
            1,
            "Open the Riot Account page",
            "Sign in at account.riotgames.com in your browser. Riot 2FA opens the page in your default browser and never sees your credentials.",
            Some(open_action),
        ),
        (
            2,
            "Enable email MFA first",
            "Turn on email-based multi-factor authentication before Riot Mobile can be activated. Riot requires this step.",
            None,
        ),
        (
            3,
            "Sign in to Riot Mobile on your phone",
            "Install the official Riot Mobile app, then sign in with the same Riot account.",
            None,
        ),
        (
            4,
            "Choose Activate next to Riot Mobile",
            "On the Riot Account page, find Riot Mobile under Multi-factor authentication and choose Activate.",
            None,
        ),
        (
            5,
            "Scan the displayed QR code",
            "Use the official Riot Mobile app to scan the QR code shown by Riot. The phone becomes your authenticator for sign-in approvals.",
            None,
        ),
    ];

    let mut card = style::card(k).key("mobile-steps");
    for (index, (number, title, body, action)) in steps.into_iter().enumerate() {
        if index > 0 {
            card = card.child(style::divider(k).key(format!("mobile-step-divider-{index}")));
        }
        let mut copy = col()
            .grow(1.0)
            .shrink()
            .min_w(0.0)
            .gap(3.0)
            .items_start()
            .child(text(title).font(STEP_TITLE).color(k.c.text_base))
            .child(text(body).font(BODY).color(k.c.text_muted).wrap().w_full());
        if let Some(action) = action {
            copy = copy.child(action.mt(7.0));
        }
        let badge = el()
            .size(24.0, 24.0)
            .radius(12.0)
            .fill(k.c.layer_03)
            .box_shadow(style::inset_ring(k))
            .center()
            .child(
                text(number.to_string())
                    .font(STEP_NUMBER)
                    .color(k.c.text_base),
            )
            .a11y_hidden();
        card = card.child(
            row()
                .key(format!("mobile-step-{number}"))
                .w_full()
                .px(16.0)
                .py(13.0)
                .gap(12.0)
                .items_start()
                .child(badge)
                .child(copy),
        );
    }
    card
}

fn boundary_callout(k: &Kit) -> El {
    Callout::new()
        .variant(CalloutVariant::Info)
        .icon(&ic::SHIELD)
        .title("Desktop codes and Riot Mobile are separate")
        .description("This app only generates local TOTP codes from secrets you enter yourself. It does not enroll with Riot, access your account or sessions, call private APIs, emulate a phone, receive push requests, or approve QR sign-ins.")
        .build(k)
        .key("mobile-boundary")
}

fn local_note(k: &Kit) -> El {
    row()
        .key("mobile-local-note")
        .w_full()
        .gap(8.0)
        .items_start()
        .child(icon(&ic::LOCK, 14.0).color(k.c.icon_muted).mt(1.0))
        .child(
            text("Want desktop codes too? Add a compatible Base32 secret or otpauth://totp link manually under Codes. Riot 2FA never reads Riot Mobile's QR code or enrolls on your behalf.")
                .font(SMALL)
                .color(k.c.text_muted)
                .wrap()
                .grow(1.0)
                .shrink()
                .min_w(0.0),
        )
}
