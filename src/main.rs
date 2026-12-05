#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod fcm;
mod geocode;
mod login;
mod qr;
mod riot_api;
mod share;
mod single_instance;
mod store;
mod text_input;
mod totp;
mod updater;

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use gpui::{
    actions, div, linear_color_stop, linear_gradient, prelude::*, px, relative, rgb, rgba,
    size, AnyElement, App, Bounds, ClickEvent, ClipboardItem, Context, Div, ElementId, Entity,
    FocusHandle, Focusable, FontWeight, KeyBinding, MouseButton, Pixels, Point, Rgba, SharedString,
    Stateful, TitlebarOptions, Window, WindowBounds, WindowOptions,
};
use gpui_platform::application;
use serde_json::{json, Value};

use fcm::{FcmHandle, Push, TokenHandle};
use riot_api::Cookies;
use store::Account;
use text_input::TextInput;

const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Work results sent from background threads back to the UI (drained in the tick).
enum AppEvent {
    LoginDone(LoginOutcome),
    ImportPush { name: String, note: String },
    UpdateFound(updater::UpdateInfo),
    QrInfoLoaded {
        name: String,
        suuid: String,
        cluster: String,
        token: String,
        location: SharedString,
        time: Option<SharedString>,
    },
    QrScan {
        suuid: String,
        cluster: String,
    },
    QrApproved(String),
    Error {
        title: String,
        message: String,
        details: Option<String>,
    },
    MfaResponded {
        ok: bool,
        detail: String,
    },
    Geocoded(SharedString),
}

enum LoginOutcome {
    Success {
        account: Account,
        name: String,
        warn: Option<String>,
        push_note: String,
    },
    Cancelled,
    Error {
        title: String,
        text: String,
        details: Option<String>,
    },
}

actions!(riot2fa, [Submit, Cancel, FocusNext]);

const CONTEXT: &str = "Riot2FA";
const UI_FONT: &str = if cfg!(windows) {
    "Segoe UI"
} else if cfg!(target_os = "macos") {
    ".SystemUIFont"
} else {
    "DejaVu Sans"
};
const MONO_FONT: &str = if cfg!(windows) {
    "Consolas"
} else if cfg!(target_os = "macos") {
    "Menlo"
} else {
    "DejaVu Sans Mono"
};
const TOAST_DURATION: Duration = Duration::from_millis(1800);
const MENU_WIDTH: f32 = 150.;
const MENU_HEIGHT: f32 = 146.;

enum Modal {
    AddManual,
    Import,
    ViewSeed(usize),
    Share { ix: usize, code: SharedString },
    ConfirmRemove(usize),
    /// Browser login in progress.
    LoginBusy,
    /// A login attempt arrived via push; approve or deny it.
    Mfa {
        push: Push,
        account_ix: usize,
        who: SharedString,
        location: SharedString,
        time: SharedString,
        status: Option<SharedString>,
        busy: bool,
    },
    /// Choose which stored account to sign in with for a scanned QR.
    QrPick { usable: Vec<usize>, suuid: String, cluster: String },
    /// Confirm a QR sign-in (shows account + location).
    QrConfirm {
        name: SharedString,
        suuid: String,
        cluster: String,
        token: String,
        location: SharedString,
        time: Option<SharedString>,
        busy: bool,
    },
    /// An update is available.
    Update(updater::UpdateInfo),
    /// A neutral informational notice (e.g. login success).
    Info { title: SharedString, message: SharedString },
    /// A generic error with an optional expandable details pane.
    Error {
        title: SharedString,
        message: SharedString,
        details: Option<String>,
        show_details: bool,
    },
}

struct Toast {
    text: SharedString,
    error: bool,
    until: Instant,
}

struct Riot2fa {
    accounts: Vec<Account>,
    focus_handle: FocusHandle,
    name_input: Entity<TextInput>,
    seed_input: Entity<TextInput>,
    code_input: Entity<TextInput>,
    hovered: Option<usize>,
    menu: Option<(usize, Point<Pixels>)>,
    modal: Option<Modal>,
    modal_error: Option<SharedString>,
    toast: Option<Toast>,
    fcm: FcmHandle,
    events: Receiver<AppEvent>,
    event_tx: Sender<AppEvent>,
    pending_pushes: VecDeque<Push>,
    login_busy: bool,
    login_cancel: Arc<AtomicBool>,
    qr_busy: bool,
    update_checked: bool,
    /// Activation requests from later launches (single-instance); raise the window.
    activations: Option<Receiver<()>>,
    needs_raise: bool,
}

impl Riot2fa {
    fn new(cx: &mut Context<Self>, activations: Option<Receiver<()>>) -> Self {
        // Redraw ten times a second so codes, timers, and bars stay live, and
        // drain background work (pushes + worker results) on the GUI thread.
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_millis(100)).await;
            let alive = this.update(cx, |this, cx| {
                if this.toast.as_ref().is_some_and(|t| Instant::now() >= t.until) {
                    this.toast = None;
                }
                this.drain_background(cx);
                cx.notify();
            });
            if alive.is_err() {
                break;
            }
        })
        .detach();

        let (event_tx, events) = std::sync::mpsc::channel();

        // Check for updates on launch (best-effort, off-thread).
        {
            let tx = event_tx.clone();
            std::thread::spawn(move || {
                if let Some(info) = updater::check_for_update(APP_VERSION) {
                    let _ = tx.send(AppEvent::UpdateFound(info));
                }
            });
        }

        Self {
            accounts: store::load_accounts(),
            focus_handle: cx.focus_handle(),
            name_input: cx.new(|cx| TextInput::new("e.g. Player#EUW", cx)),
            seed_input: cx.new(|cx| TextInput::new("Base32 secret or otpauth:// link", cx)),
            code_input: cx.new(|cx| TextInput::new("RIOT2FA1-…", cx)),
            hovered: None,
            menu: None,
            modal: None,
            modal_error: None,
            toast: None,
            fcm: fcm::start(),
            events,
            event_tx,
            pending_pushes: VecDeque::new(),
            login_busy: false,
            login_cancel: Arc::new(AtomicBool::new(false)),
            qr_busy: false,
            update_checked: false,
            activations,
            needs_raise: false,
        }
    }

    /// Drain received pushes and worker results; called each tick.
    fn drain_background(&mut self, cx: &mut Context<Self>) {
        if let Some(rx) = &self.activations {
            while rx.try_recv().is_ok() {
                self.needs_raise = true;
            }
        }
        while let Ok(push) = self.fcm.pushes.try_recv() {
            self.on_push(push);
        }
        while let Ok(event) = self.events.try_recv() {
            self.handle_event(event, cx);
        }
        // Show the next queued push prompt when nothing else is open.
        if self.modal.is_none() && !self.pending_pushes.is_empty() {
            self.show_next_push(cx);
        }
    }

    fn show_toast(&mut self, text: impl Into<SharedString>, error: bool) {
        self.toast = Some(Toast { text: text.into(), error, until: Instant::now() + TOAST_DURATION });
    }

    fn copy(&mut self, text: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.show_toast("Copied to clipboard", false);
        cx.notify();
    }

    fn persist(&mut self) {
        if let Err(err) = store::save_accounts(&self.accounts) {
            self.show_toast(format!("Could not save accounts: {err}"), true);
        }
    }

    fn open_modal(&mut self, modal: Modal, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        self.modal_error = None;
        let focus = match modal {
            Modal::AddManual => Some(self.name_input.clone()),
            Modal::Import => Some(self.code_input.clone()),
            _ => None,
        };
        for input in [&self.name_input, &self.seed_input, &self.code_input] {
            input.update(cx, |input, cx| input.reset(cx));
        }
        self.modal = Some(modal);
        match focus {
            Some(input) => window.focus(&input.focus_handle(cx), cx),
            None => window.focus(&self.focus_handle, cx),
        }
        cx.notify();
    }

    fn close_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.modal = None;
        self.modal_error = None;
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    fn cancel(&mut self, _: &Cancel, window: &mut Window, cx: &mut Context<Self>) {
        if self.menu.take().is_some() {
            cx.notify();
        } else if self.modal.is_some() {
            self.close_modal(window, cx);
        }
    }

    fn submit(&mut self, _: &Submit, window: &mut Window, cx: &mut Context<Self>) {
        match self.modal {
            Some(Modal::AddManual) => self.add_manual(window, cx),
            Some(Modal::Import) => self.import(window, cx),
            Some(Modal::ConfirmRemove(ix)) => self.remove(ix, window, cx),
            Some(Modal::Mfa { .. }) => self.mfa_respond(true, cx),
            Some(Modal::QrConfirm { .. }) => self.qr_confirm(cx),
            Some(Modal::Update(_)) => self.accept_update(window, cx),
            Some(
                Modal::ViewSeed(_)
                | Modal::Share { .. }
                | Modal::Info { .. }
                | Modal::Error { .. },
            ) => self.close_modal(window, cx),
            Some(Modal::LoginBusy | Modal::QrPick { .. }) | None => {}
        }
    }

    fn focus_next(&mut self, _: &FocusNext, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(Modal::AddManual) = self.modal {
            let next = if self.name_input.focus_handle(cx).is_focused(window) {
                &self.seed_input
            } else {
                &self.name_input
            };
            window.focus(&next.focus_handle(cx), cx);
        }
    }

    fn add_manual(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.name_input.read(cx).text().trim().to_string();
        let seed = totp::extract_seed(self.seed_input.read(cx).text()).map(|s| {
            s.chars().filter(|c| !c.is_whitespace()).collect::<String>().to_ascii_uppercase()
        });
        let error = match &seed {
            _ if name.is_empty() => Some("Enter an account name."),
            None => Some("Enter the secret key."),
            Some(seed) if totp::get_code(seed).is_err() => {
                Some("That secret key isn't valid base32.")
            }
            Some(seed) if self.accounts.iter().any(|a| &a.seed == seed) => {
                Some("This secret is already in your list.")
            }
            Some(_) => None,
        };
        if let Some(error) = error {
            self.modal_error = Some(error.into());
            cx.notify();
            return;
        }
        self.accounts.push(Account::new(name.clone(), seed.unwrap()));
        self.close_modal(window, cx);
        self.show_toast(format!("Added {name}"), false);
        self.persist();
    }

    fn import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let account = match share::import_account(self.code_input.read(cx).text()) {
            Ok(account) => account,
            Err(err) => {
                self.modal_error = Some(err.into());
                cx.notify();
                return;
            }
        };
        if self.accounts.iter().any(|a| a.seed == account.seed) {
            self.modal_error = Some(format!("{} is already in your list.", account.name).into());
            cx.notify();
            return;
        }
        let name = account.name.clone();
        // Re-register push with THIS device's FCM token so prompts arrive here.
        let mut sso = account
            .extra
            .get("sso")
            .and_then(|v| v.as_object().cloned())
            .unwrap_or_default();
        let puuid = account.puuid.clone();
        self.accounts.push(account);
        self.close_modal(window, cx);
        self.show_toast(format!("Imported {name}"), false);
        self.persist();
        let tx = self.event_tx.clone();
        let token = self.fcm.token();
        std::thread::spawn(move || {
            let access = if sso.is_empty() {
                None
            } else {
                riot_api::mint_access_token(&mut sso).ok().flatten()
            };
            let note = register_push(access.as_deref(), puuid.as_deref(), &token);
            let _ = tx.send(AppEvent::ImportPush { name, note });
        });
    }

    fn remove(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if ix < self.accounts.len() {
            self.accounts.remove(ix);
            self.hovered = None;
            self.persist();
        }
        self.close_modal(window, cx);
    }

    fn dismiss_modal(&mut self) {
        self.modal = None;
        self.modal_error = None;
    }

    // ---- Add via Riot login ----

    fn add_via_login(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.login_busy {
            return;
        }
        self.login_busy = true;
        self.login_cancel.store(false, Ordering::Relaxed);
        self.menu = None;
        self.modal = Some(Modal::LoginBusy);
        window.focus(&self.focus_handle, cx);
        self.show_toast("A browser window opened — sign in there to continue", false);
        let tx = self.event_tx.clone();
        let cancel = self.login_cancel.clone();
        let token = self.fcm.token();
        std::thread::spawn(move || {
            let _ = tx.send(AppEvent::LoginDone(run_login(cancel, token)));
        });
        cx.notify();
    }

    fn cancel_login_flow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.login_cancel.store(true, Ordering::Relaxed);
        self.login_busy = false;
        self.close_modal(window, cx);
    }

    fn on_login_outcome(&mut self, outcome: LoginOutcome) {
        match outcome {
            LoginOutcome::Cancelled => self.dismiss_modal(),
            LoginOutcome::Error { title, text, details } => {
                self.modal = Some(Modal::Error {
                    title: title.into(),
                    message: text.into(),
                    details,
                    show_details: false,
                });
            }
            LoginOutcome::Success { account, name, warn, push_note } => {
                let session_scoped = account.extra.get("sso").is_some()
                    && account.extra.get("sso_expires").is_none_or(Value::is_null);
                self.accounts.push(account);
                self.persist();
                self.show_toast(format!("2FA added for {name}"), false);
                let mut message = String::new();
                if let Some(w) = warn {
                    message.push_str(&w);
                    message.push_str("\n\n");
                }
                message.push_str(&format!("2FA added for {name}{push_note}"));
                if session_scoped {
                    message.push_str(
                        "\n\nNote: Riot gave a short sign-in (\"Stay signed in\" was off). Codes \
                         keep working, but QR sign-in will stop in a few days. Remove and re-add \
                         with \"Stay signed in\" ticked to fix it.",
                    );
                }
                self.modal = Some(Modal::Info { title: "Success".into(), message: message.into() });
            }
        }
    }

    // ---- push login prompts ----

    fn on_push(&mut self, push: Push) {
        let Some(puuid) = push.get("puuid").and_then(Value::as_str) else {
            return;
        };
        if !self.accounts.iter().any(|a| a.puuid.as_deref() == Some(puuid)) {
            return; // no matching account (added manually / for another account)
        }
        if push_is_stale(&push) {
            return;
        }
        if let Some(suuid) = push.get("suuid").and_then(Value::as_str) {
            let open_same = matches!(&self.modal, Some(Modal::Mfa { push: p, .. })
                if p.get("suuid").and_then(Value::as_str) == Some(suuid));
            let queued = self
                .pending_pushes
                .iter()
                .any(|p| p.get("suuid").and_then(Value::as_str) == Some(suuid));
            if open_same || queued {
                return;
            }
        }
        self.pending_pushes.push_back(push);
    }

    fn show_next_push(&mut self, cx: &mut Context<Self>) {
        let Some(push) = self.pending_pushes.pop_front() else {
            return;
        };
        let Some(puuid) = push.get("puuid").and_then(Value::as_str) else {
            return;
        };
        let Some(ix) = self.accounts.iter().position(|a| a.puuid.as_deref() == Some(puuid)) else {
            return;
        };
        let who = push_who(&push, &self.accounts[ix]);
        let time = format!("Time: {}", push_time(&push));
        let lat = push.get("geolocation_latitude").and_then(Value::as_str).map(str::to_string);
        let lon = push.get("geolocation_longitude").and_then(Value::as_str).map(str::to_string);
        let location: SharedString = if lat.is_some() && lon.is_some() {
            "Location: locating…".into()
        } else {
            "Location: unknown".into()
        };
        self.modal = Some(Modal::Mfa {
            push,
            account_ix: ix,
            who: who.into(),
            location,
            time: time.into(),
            status: None,
            busy: false,
        });
        cx.activate(true);
        if let (Some(lat), Some(lon)) = (lat, lon) {
            self.start_geocode(lat, lon);
        }
    }

    fn mfa_respond(&mut self, approve: bool, cx: &mut Context<Self>) {
        let (suuid, cluster, puuid, seed) = match &self.modal {
            Some(Modal::Mfa { push, account_ix, busy, .. }) if !*busy => {
                let Some(account) = self.accounts.get(*account_ix) else {
                    return;
                };
                (
                    push.get("suuid").and_then(Value::as_str).unwrap_or("").to_string(),
                    push.get("cluster").and_then(Value::as_str).unwrap_or("").to_string(),
                    push.get("puuid").and_then(Value::as_str).unwrap_or("").to_string(),
                    account.seed.clone(),
                )
            }
            _ => return,
        };
        if let Some(Modal::Mfa { busy, status, .. }) = &mut self.modal {
            *busy = true;
            *status = Some(if approve { "Allowing…" } else { "Refusing…" }.into());
        }
        let tx = self.event_tx.clone();
        std::thread::spawn(move || {
            let event = match riot_api::respond_to_mfa(&suuid, &cluster, &puuid, &seed, approve) {
                Ok(()) => AppEvent::MfaResponded {
                    ok: true,
                    detail: if approve { "approved" } else { "denied" }.into(),
                },
                Err(e) => {
                    let detail = if e.status.is_some_and(riot_api::is_expired_status) {
                        "expired".into()
                    } else {
                        format!("error ({})", e.status.unwrap_or(0))
                    };
                    AppEvent::MfaResponded { ok: false, detail }
                }
            };
            let _ = tx.send(event);
        });
        cx.notify();
    }

    // ---- QR sign-in ----

    fn scan_qr(&mut self, cx: &mut Context<Self>) {
        if self.qr_busy {
            return;
        }
        self.menu = None;
        if !self.accounts.iter().any(|a| a.extra.contains_key("sso")) {
            self.modal = Some(Modal::Error {
                title: "No usable account".into(),
                message: "QR sign-in needs an account added with Riot login.".into(),
                details: None,
                show_details: false,
            });
            cx.notify();
            return;
        }
        self.qr_busy = true;
        self.show_toast("Scanning the screen for a QR code…", false);
        let tx = self.event_tx.clone();
        std::thread::spawn(move || {
            let decoded = qr::decode_any_screen();
            let (suuid, cluster) =
                decoded.as_deref().map(riot_api::parse_qr_login).unwrap_or((None, None));
            let event = match (suuid, cluster) {
                (Some(suuid), Some(cluster)) => AppEvent::QrScan { suuid, cluster },
                _ => AppEvent::Error {
                    title: "No Riot QR".into(),
                    message: if decoded.is_some() {
                        "That QR code isn't a Riot sign-in code.".into()
                    } else {
                        "No QR code was found on screen.".into()
                    },
                    details: None,
                },
            };
            let _ = tx.send(event);
        });
        cx.notify();
    }

    fn on_qr_scanned(&mut self, suuid: String, cluster: String, cx: &mut Context<Self>) {
        let usable: Vec<usize> = self
            .accounts
            .iter()
            .enumerate()
            .filter(|(_, a)| a.extra.contains_key("sso"))
            .map(|(i, _)| i)
            .collect();
        match usable.len() {
            0 => {
                self.qr_busy = false;
                self.modal = Some(Modal::Error {
                    title: "No usable account".into(),
                    message: "QR sign-in needs an account added with Riot login.".into(),
                    details: None,
                    show_details: false,
                });
            }
            1 => self.start_qr_info(usable[0], suuid, cluster, cx),
            _ => {
                self.qr_busy = false;
                self.modal = Some(Modal::QrPick { usable, suuid, cluster });
            }
        }
    }

    fn start_qr_info(&mut self, ix: usize, suuid: String, cluster: String, cx: &mut Context<Self>) {
        let Some(account) = self.accounts.get(ix) else {
            return;
        };
        self.qr_busy = true;
        self.modal = None;
        let name = account.name.clone();
        let mut sso = account
            .extra
            .get("sso")
            .and_then(|v| v.as_object().cloned())
            .unwrap_or_default();
        let cached = account
            .extra
            .get("access_token")
            .and_then(Value::as_str)
            .map(str::to_string);
        let tx = self.event_tx.clone();
        std::thread::spawn(move || {
            let token = riot_api::mint_access_token(&mut sso)
                .ok()
                .flatten()
                .or_else(|| cached.filter(|t| riot_api::is_valid_jwt(t)));
            let Some(token) = token else {
                let _ = tx.send(AppEvent::Error {
                    title: "Session expired".into(),
                    message: format!(
                        "Couldn't refresh the session for {name}. Add the account again with Riot \
                         login."
                    ),
                    details: None,
                });
                return;
            };
            match riot_api::qr_session_info(&token, &suuid, &cluster) {
                Ok(info) => {
                    let (lat, lon, ts) = geo_from_info(&info);
                    let location: SharedString = match (lat.as_deref(), lon.as_deref()) {
                        (Some(la), Some(lo)) => {
                            let place = geocode::reverse_geocode(la, lo);
                            match place {
                                Some(p) => format!("Location: {p}").into(),
                                None => format!("Location: {la}, {lo}").into(),
                            }
                        }
                        _ => "Location: unknown".into(),
                    };
                    let time = ts.map(|t| SharedString::from(format!("Time: {}", fmt_ms(t))));
                    let _ = tx.send(AppEvent::QrInfoLoaded {
                        name,
                        suuid,
                        cluster,
                        token,
                        location,
                        time,
                    });
                }
                Err(e) => {
                    let _ = tx.send(AppEvent::Error {
                        title: "Could not load the sign-in request".into(),
                        message: e.to_string(),
                        details: Some(e.describe()),
                    });
                }
            }
        });
        cx.notify();
    }

    fn qr_confirm(&mut self, cx: &mut Context<Self>) {
        let (name, suuid, cluster, token) = match &mut self.modal {
            Some(Modal::QrConfirm { name, suuid, cluster, token, busy, .. }) if !*busy => {
                *busy = true;
                (name.to_string(), suuid.clone(), cluster.clone(), token.clone())
            }
            _ => return,
        };
        let tx = self.event_tx.clone();
        std::thread::spawn(move || {
            let event = match riot_api::qr_approve(&token, &suuid, &cluster, true) {
                Ok(result) => {
                    let ok = result.get("success") == Some(&json!(true))
                        || result.as_object().is_some_and(|o| o.is_empty());
                    if ok {
                        AppEvent::QrApproved(name)
                    } else {
                        AppEvent::Error {
                            title: "Sign-in not confirmed".into(),
                            message: "Riot did not confirm the sign-in.".into(),
                            details: Some(format!("Riot returned:\n{result}")),
                        }
                    }
                }
                Err(e) => AppEvent::Error {
                    title: "Sign-in failed".into(),
                    message: e.to_string(),
                    details: Some(e.describe()),
                },
            };
            let _ = tx.send(event);
        });
        cx.notify();
    }

    // ---- auto-update ----

    fn accept_update(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(Modal::Update(info)) = &self.modal {
            open_url(&info.url);
        }
        self.close_modal(window, cx);
    }

    // ---- shared ----

    fn start_geocode(&self, lat: String, lon: String) {
        let tx = self.event_tx.clone();
        std::thread::spawn(move || {
            let text = match geocode::reverse_geocode(&lat, &lon) {
                Some(p) => format!("Location: {p}"),
                None => format!("Location: {lat}, {lon}"),
            };
            let _ = tx.send(AppEvent::Geocoded(text.into()));
        });
    }

    fn handle_event(&mut self, event: AppEvent, cx: &mut Context<Self>) {
        match event {
            AppEvent::LoginDone(outcome) => {
                self.login_busy = false;
                self.on_login_outcome(outcome);
            }
            AppEvent::ImportPush { name, note } => {
                self.modal = Some(Modal::Info {
                    title: "Imported".into(),
                    message: format!("Added {name}{note}").into(),
                });
            }
            AppEvent::UpdateFound(info) => {
                if !self.update_checked {
                    self.update_checked = true;
                    if self.modal.is_none() {
                        self.modal = Some(Modal::Update(info));
                    }
                }
            }
            AppEvent::QrScan { suuid, cluster } => self.on_qr_scanned(suuid, cluster, cx),
            AppEvent::QrInfoLoaded {
                name,
                suuid,
                cluster,
                token,
                location,
                time,
            } => {
                self.qr_busy = false;
                self.modal = Some(Modal::QrConfirm {
                    name: name.into(),
                    suuid,
                    cluster,
                    token,
                    location,
                    time,
                    busy: false,
                });
            }
            AppEvent::QrApproved(name) => {
                self.qr_busy = false;
                self.show_toast("Signed in ✓", false);
                self.modal = Some(Modal::Info {
                    title: "Signed in".into(),
                    message: format!("Approved the QR sign-in for {name}.").into(),
                });
            }
            AppEvent::Error { title, message, details } => {
                self.qr_busy = false;
                self.login_busy = false;
                self.modal = Some(Modal::Error {
                    title: title.into(),
                    message: message.into(),
                    details,
                    show_details: false,
                });
            }
            AppEvent::MfaResponded { ok, detail } => {
                if ok {
                    self.dismiss_modal();
                    self.show_toast(format!("Login {detail}"), false);
                } else if let Some(Modal::Mfa { status, busy, .. }) = &mut self.modal {
                    *busy = false;
                    *status = Some(if detail == "expired" {
                        "This attempt expired or was already handled.".into()
                    } else {
                        format!("Could not respond — {detail}. Try again.").into()
                    });
                }
            }
            AppEvent::Geocoded(text) => match &mut self.modal {
                Some(Modal::Mfa { location, .. }) | Some(Modal::QrConfirm { location, .. }) => {
                    *location = text;
                }
                _ => {}
            },
        }
        cx.notify();
    }

    fn menu_action(&mut self, item: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some((ix, _)) = self.menu.take() else { return };
        let Some(account) = self.accounts.get(ix) else { return };
        match item {
            0 => self.open_modal(Modal::ViewSeed(ix), window, cx),
            1 => self.copy(account.seed.clone(), cx),
            2 => {
                let code = share::export_account(account).into();
                self.open_modal(Modal::Share { ix, code }, window, cx)
            }
            _ => self.open_modal(Modal::ConfirmRemove(ix), window, cx),
        }
        cx.notify();
    }

    fn render_card(&self, ix: usize, account: &Account, frac: f32, secs: u64, cx: &mut Context<Self>) -> impl IntoElement {
        let code = totp::get_code(&account.seed).ok();
        let shown: SharedString = match (&code, self.hovered == Some(ix)) {
            (Some(c), true) => format!("{} {}", &c[..3], &c[3..]).into(),
            (Some(_), false) => "••• •••".into(),
            (None, _) => "ERROR".into(),
        };

        div()
            .id(("card", ix))
            .flex_none()
            .h(px(62.))
            .flex()
            .flex_col()
            .justify_between()
            .pl(px(16.))
            .pr(px(10.))
            .pt(px(8.))
            .pb(px(8.))
            .bg(rgb(0x111116))
            .border_1()
            .border_color(rgb(0x1a1a22))
            .rounded(px(10.))
            .hover(|s| s.border_color(rgb(0x28283a)))
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                if *hovered {
                    this.hovered = Some(ix);
                } else if this.hovered == Some(ix) {
                    this.hovered = None;
                }
                cx.notify();
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .h(px(34.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(14.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(0xe0e0e8))
                            .child(account.name.clone()),
                    )
                    .child(
                        div()
                            .id(("code", ix))
                            .font_family(MONO_FONT)
                            .text_size(px(26.))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(if code.is_some() { 0x7ec8e3 } else { 0xcc5555 }))
                            .cursor_pointer()
                            .child(shown)
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                if let Some(code) = this.accounts.get(ix).and_then(|a| totp::get_code(&a.seed).ok()) {
                                    this.copy(code, cx);
                                }
                            })),
                    )
                    .child(
                        div()
                            .w(px(30.))
                            .ml(px(10.))
                            .flex()
                            .justify_end()
                            .font_family(MONO_FONT)
                            .text_size(px(11.))
                            .text_color(rgb(0x555566))
                            .child(format!("{secs}s")),
                    )
                    .child(
                        div()
                            .id(("menu", ix))
                            .ml(px(6.))
                            .w(px(28.))
                            .h(px(28.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(6.))
                            .text_size(px(20.))
                            .text_color(rgb(0x444455))
                            .cursor_pointer()
                            .hover(|s| s.text_color(rgb(0x8888aa)).bg(rgb(0x1a1a24)))
                            .child("⋮")
                            .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                                this.menu = Some((ix, ev.position()));
                                cx.notify();
                            })),
                    ),
            )
            .child(
                div().h(px(3.)).w_full().rounded(px(2.)).bg(rgb(0x131318)).child(
                    div().h_full().w(relative(frac)).rounded(px(2.)).bg(linear_gradient(
                        90.,
                        linear_color_stop(rgb(0x3a6a8a), 0.),
                        linear_color_stop(rgb(0x5aa0c0), 1.),
                    )),
                ),
            )
    }

    fn render_menu(&self, pos: Point<Pixels>, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let viewport = window.viewport_size();
        let left = (pos.x - px(MENU_WIDTH)).max(px(4.));
        let top = (pos.y + px(6.)).min(viewport.height - px(MENU_HEIGHT) - px(4.)).max(px(4.));
        let item = |n: usize, label: &'static str, danger: bool| {
            div()
                .id(("menu-item", n))
                .px(px(16.))
                .py(px(7.))
                .text_size(px(12.))
                .text_color(rgb(if danger { 0xcc5555 } else { 0xc8c8d0 }))
                .cursor_pointer()
                .hover(|s| s.bg(rgb(0x1e1e2a)))
                .child(label)
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.menu_action(n, window, cx)
                }))
        };
        div()
            .id("menu-popup")
            .absolute()
            .left(left)
            .top(top)
            .w(px(MENU_WIDTH))
            .py(px(4.))
            .bg(rgb(0x141418))
            .border_1()
            .border_color(rgb(0x222230))
            .rounded(px(6.))
            .shadow_lg()
            .occlude()
            .child(item(0, "View Seed", false))
            .child(item(1, "Copy Seed", false))
            .child(item(2, "Share Account", false))
            .child(div().h(px(1.)).mx(px(8.)).my(px(4.)).bg(rgb(0x222230)))
            .child(item(3, "Remove", true))
    }

    fn render_modal(&self, modal: &Modal, cx: &mut Context<Self>) -> impl IntoElement {
        let title = |t: SharedString| {
            div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).text_color(rgb(0xe0e0e8)).child(t)
        };
        let label = |t: &'static str| {
            div().text_size(px(11.)).font_weight(FontWeight::MEDIUM).text_color(rgb(0x666677)).child(t)
        };
        let mono_box = |t: SharedString| {
            div()
                .p(px(8.))
                .bg(rgb(0x0a0a0e))
                .border_1()
                .border_color(rgb(0x222230))
                .rounded(px(6.))
                .font_family(MONO_FONT)
                .text_size(px(12.))
                .text_color(rgb(0xb8b8c8))
                .child(t)
        };
        let close = |label: &'static str| {
            button("close", label, Kind::Ghost)
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.close_modal(window, cx)))
        };
        let submit = |id: &'static str, label: &'static str, kind: Kind| {
            button(id, label, kind)
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.submit(&Submit, window, cx)))
        };
        let name_of = |ix: usize| -> SharedString {
            self.accounts.get(ix).map(|a| a.name.clone()).unwrap_or_default().into()
        };

        // One row of action buttons, built per modal (justify end/between).
        let row_end = |child: AnyElement| div().flex().justify_end().child(child).into_any_element();
        let row_between =
            |l: AnyElement, r: AnyElement| div().flex().justify_between().child(l).child(r).into_any_element();

        let mut body = div().flex().flex_col().gap(px(10.));
        let actions: AnyElement;
        let mut wide = false;
        match modal {
            Modal::AddManual => {
                body = body
                    .child(title("Add manually".into()))
                    .child(label("ACCOUNT NAME"))
                    .child(self.name_input.clone())
                    .child(label("SECRET KEY"))
                    .child(self.seed_input.clone());
                actions = row_between(
                    close("Cancel").into_any_element(),
                    submit("submit", "Add", Kind::Primary).into_any_element(),
                );
            }
            Modal::Import => {
                body = body
                    .child(title("Import account".into()))
                    .child(label("SHARE CODE"))
                    .child(self.code_input.clone());
                actions = row_between(
                    close("Cancel").into_any_element(),
                    submit("submit", "Import", Kind::Primary).into_any_element(),
                );
            }
            Modal::ViewSeed(ix) => {
                let seed: SharedString =
                    self.accounts.get(*ix).map(|a| a.seed.clone()).unwrap_or_default().into();
                body = body.child(title("Seed".into())).child(name_of(*ix)).child(mono_box(seed.clone()));
                let copy = button("copy", "Copy", Kind::Primary).on_click(cx.listener(
                    move |this, _: &ClickEvent, _, cx| this.copy(seed.to_string(), cx),
                ));
                actions = row_between(close("Close").into_any_element(), copy.into_any_element());
            }
            Modal::Share { ix, code } => {
                body = body
                    .child(title(format!("Share {}", name_of(*ix)).into()))
                    .child(mono_box(code.clone()))
                    .child(
                        div().text_size(px(11.)).text_color(rgb(0xc8a24a)).child(
                            "Anyone with this code can generate this account's 2FA codes \
                             and use its saved Riot session. Only share it with yourself.",
                        ),
                    );
                let code = code.clone();
                let copy = button("copy", "Copy code", Kind::Primary).on_click(cx.listener(
                    move |this, _: &ClickEvent, _, cx| this.copy(code.to_string(), cx),
                ));
                actions = row_between(close("Close").into_any_element(), copy.into_any_element());
            }
            Modal::ConfirmRemove(ix) => {
                body = body
                    .child(title(format!("Remove 2FA for \"{}\"?", name_of(*ix)).into()))
                    .child(div().text_color(rgb(0x8888aa)).child("This cannot be undone."));
                actions = row_between(
                    close("Cancel").into_any_element(),
                    submit("submit", "Remove", Kind::Danger).into_any_element(),
                );
            }
            Modal::LoginBusy => {
                body = body.child(title("Add an account".into())).child(
                    div().text_color(rgb(0x8888aa)).child(
                        "A browser window is open. Sign in to Riot there — this window finishes \
                         automatically once you're signed in.",
                    ),
                );
                actions = row_end(
                    button("cancel-login", "Cancel", Kind::Ghost)
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.cancel_login_flow(window, cx)
                        }))
                        .into_any_element(),
                );
            }
            Modal::Mfa { who, location, time, status, busy, .. } => {
                body = body
                    .child(title("Login attempt".into()))
                    .child(
                        div()
                            .text_size(px(14.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(0xe0e0e8))
                            .child(who.clone()),
                    )
                    .child(div().text_color(rgb(0x8888aa)).child(location.clone()))
                    .child(div().text_size(px(11.)).text_color(rgb(0x666677)).child(time.clone()));
                if let Some(s) = status {
                    body = body.child(div().text_size(px(11.)).text_color(rgb(0xaaaa55)).child(s.clone()));
                }
                let busy = *busy;
                let refuse = button("refuse", "Refuse", Kind::Ghost)
                    .when(busy, |b| b.opacity(0.4).cursor_default())
                    .on_click(cx.listener(
                    move |this, _: &ClickEvent, _, cx| {
                        if !busy {
                            this.mfa_respond(false, cx)
                        }
                    },
                ));
                let allow = button("allow", "Allow", Kind::Primary)
                    .when(busy, |b| b.opacity(0.4).cursor_default())
                    .on_click(cx.listener(
                    move |this, _: &ClickEvent, _, cx| {
                        if !busy {
                            this.mfa_respond(true, cx)
                        }
                    },
                ));
                actions = row_between(refuse.into_any_element(), allow.into_any_element());
            }
            Modal::QrPick { usable, suuid, cluster } => {
                body = body
                    .child(title("Sign in with QR".into()))
                    .child(div().text_color(rgb(0x8888aa)).child("Choose the account to sign in:"));
                let mut list = div().flex().flex_col().gap(px(6.));
                for &ix in usable {
                    let name = name_of(ix);
                    let suuid = suuid.clone();
                    let cluster = cluster.clone();
                    list = list.child(
                        button(("qr-pick", ix), name, Kind::Secondary).w_full().on_click(
                            cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.start_qr_info(ix, suuid.clone(), cluster.clone(), cx)
                            }),
                        ),
                    );
                }
                body = body.child(list);
                actions = row_end(close("Cancel").into_any_element());
            }
            Modal::QrConfirm { name, location, time, busy, .. } => {
                body = body
                    .child(title("Approve this sign-in?".into()))
                    .child(
                        div()
                            .text_size(px(14.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(0xe0e0e8))
                            .child(name.clone()),
                    )
                    .child(div().text_color(rgb(0x8888aa)).child(location.clone()));
                if let Some(t) = time {
                    body = body.child(div().text_size(px(11.)).text_color(rgb(0x666677)).child(t.clone()));
                }
                let busy = *busy;
                let allow = button("qr-allow", "Allow", Kind::Primary)
                    .when(busy, |b| b.opacity(0.4).cursor_default())
                    .on_click(cx.listener(
                    move |this, _: &ClickEvent, _, cx| {
                        if !busy {
                            this.qr_confirm(cx)
                        }
                    },
                ));
                actions = row_between(close("Cancel").into_any_element(), allow.into_any_element());
            }
            Modal::Update(info) => {
                wide = true;
                body = body
                    .child(title(format!("Version {} is available", info.version).into()))
                    .child(
                        div()
                            .text_color(rgb(0x8888aa))
                            .child(format!("You have {APP_VERSION}. What's new:")),
                    );
                let notes = if info.notes.is_empty() {
                    "No release notes provided.".to_string()
                } else {
                    info.notes.clone()
                };
                body = body.child(
                    div()
                        .id("update-notes")
                        .max_h(px(240.))
                        .overflow_y_scroll()
                        .p(px(8.))
                        .bg(rgb(0x0a0a0e))
                        .border_1()
                        .border_color(rgb(0x222230))
                        .rounded(px(6.))
                        .text_size(px(12.))
                        .text_color(rgb(0xb8b8c8))
                        .child(notes),
                );
                let update = button("update-now", "Update now", Kind::Primary).on_click(
                    cx.listener(|this, _: &ClickEvent, window, cx| this.accept_update(window, cx)),
                );
                actions = row_between(close("Later").into_any_element(), update.into_any_element());
            }
            Modal::Info { title: t, message } => {
                body = body
                    .child(title(t.clone()))
                    .child(div().text_color(rgb(0xc8c8d4)).child(message.clone()));
                actions = row_end(close("Close").into_any_element());
            }
            Modal::Error { title: t, message, details, show_details } => {
                body = body
                    .child(title(t.clone()))
                    .child(div().text_size(px(12.)).text_color(rgb(0xc8c8d4)).child(message.clone()));
                if let Some(d) = details {
                    let shown = *show_details;
                    body = body.child(
                        button(
                            "details-toggle",
                            if shown { "Hide details ▴" } else { "Show details ▾" },
                            Kind::Ghost,
                        )
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.toggle_error_details(cx)
                        })),
                    );
                    if shown {
                        body = body.child(
                            div()
                                .id("error-details")
                                .max_h(px(220.))
                                .overflow_y_scroll()
                                .p(px(6.))
                                .bg(rgb(0x0a0a0e))
                                .border_1()
                                .border_color(rgb(0x222230))
                                .rounded(px(6.))
                                .font_family(MONO_FONT)
                                .text_size(px(11.))
                                .text_color(rgb(0xb8b8c8))
                                .child(d.clone()),
                        );
                    }
                    let d2 = d.clone();
                    let copy = button("copy-details", "Copy details", Kind::Ghost).on_click(
                        cx.listener(move |this, _: &ClickEvent, _, cx| this.copy(d2.clone(), cx)),
                    );
                    actions = row_between(
                        copy.into_any_element(),
                        submit("err-close", "Close", Kind::Primary).into_any_element(),
                    );
                } else {
                    actions = row_end(submit("err-close", "Close", Kind::Primary).into_any_element());
                }
            }
        }
        if let Some(error) = &self.modal_error {
            body = body.child(div().text_size(px(12.)).text_color(rgb(0xcc5555)).child(error.clone()));
        }

        div()
            .id("modal-backdrop")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgba(0x000000b0))
            .occlude()
            .child(
                div()
                    .id("dialog")
                    .w(px(if wide { 500. } else { 400. }))
                    .max_w(relative(0.92))
                    .flex()
                    .flex_col()
                    .gap(px(16.))
                    .px(px(22.))
                    .pt(px(20.))
                    .pb(px(18.))
                    .bg(rgb(0x0f0f14))
                    .border_1()
                    .border_color(rgb(0x222230))
                    .rounded(px(10.))
                    .shadow_lg()
                    .child(body)
                    .child(actions),
            )
    }

    fn toggle_error_details(&mut self, cx: &mut Context<Self>) {
        if let Some(Modal::Error { show_details, .. }) = &mut self.modal {
            *show_details = !*show_details;
            cx.notify();
        }
    }
}

#[derive(Clone, Copy)]
enum Kind {
    Primary,
    Secondary,
    Ghost,
    Danger,
}

fn button(id: impl Into<ElementId>, label: impl Into<SharedString>, kind: Kind) -> Stateful<Div> {
    let (bg, border, hover_bg, hover_border, fg): (Rgba, u32, u32, u32, u32) = match kind {
        Kind::Primary => (rgb(0x142840), 0x1c3a5a, 0x1a3450, 0x245070, 0xc8c8d0),
        Kind::Secondary => (rgb(0x16161e), 0x222230, 0x1e1e2a, 0x33334a, 0xc8c8d0),
        Kind::Ghost => (rgba(0), 0x222230, 0x16161e, 0x33334a, 0xc8c8d0),
        Kind::Danger => (rgb(0x2a1414), 0x5a2a2a, 0xa02424, 0xc04040, 0xe08585),
    };
    div()
        .id(id)
        .flex_none()
        .px(px(18.))
        .py(px(8.))
        .rounded(px(7.))
        .border_1()
        .border_color(rgb(border))
        .bg(bg)
        .text_color(rgb(fg))
        .font_weight(FontWeight::MEDIUM)
        .cursor_pointer()
        .hover(move |s| s.bg(rgb(hover_bg)).border_color(rgb(hover_border)))
        .child(label.into())
}

/// Fraction of the current 30s TOTP window left, and whole seconds remaining.
fn timer_state() -> (f32, u64) {
    let ms = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
    let period_ms = u128::from(totp::PERIOD) * 1000;
    let elapsed = (ms % period_ms) as f32 / period_ms as f32;
    let remaining = 1.0 - elapsed;
    (remaining, (remaining * totp::PERIOD as f32) as u64)
}

const PUSH_TTL_SECONDS: f64 = 180.0;

/// Drive the browser login and build the account (port of `_run_login`).
fn run_login(cancel: Arc<AtomicBool>, token: TokenHandle) -> LoginOutcome {
    let session = match login::login(move || cancel.load(Ordering::Relaxed)) {
        Ok(Some(s)) => s,
        Ok(None) => return LoginOutcome::Cancelled,
        Err(e) => {
            return LoginOutcome::Error { title: "Login failed".into(), text: e, details: None }
        }
    };
    let cookies: Cookies = session.cookies;
    if cookies.is_empty() {
        return login_err("Error", "Login OK but the session could not be captured.");
    }
    let csrf = riot_api::fetch_new_csrf_token(&cookies).unwrap_or_else(|_| session.csrf.clone());
    if csrf.is_empty() {
        return login_err("Error", "Login OK but the CSRF token could not be read.");
    }

    let (name, puuid) = match riot_api::fetch_account_user(&cookies, &csrf) {
        Ok(user) => (riot_api::riot_id_from_user(&user), riot_api::puuid_from_user(&user)),
        Err(_) => ("Unknown".to_string(), None),
    };

    if let Ok(factors) = riot_api::fetch_mfa_factors(&cookies, &csrf) {
        if !riot_api::is_email_mfa_enabled(&factors) {
            return LoginOutcome::Error {
                title: "Email 2FA required".into(),
                text: "You must enable email-based Multi-Factor Authentication on your Riot \
                       account before you can add it here.\n\nTurn it on at account.riotgames.com \
                       (Security → Multi-factor authentication), then try again."
                    .into(),
                details: None,
            };
        }
    }

    let seed = match riot_api::enable_mfa(&cookies, &csrf) {
        Ok(s) => s,
        Err(e) => {
            return LoginOutcome::Error {
                title: "Enable MFA failed".into(),
                text: e.to_string(),
                details: Some(e.describe()),
            }
        }
    };

    let mut account = Account::new(name.clone(), seed.clone());
    account.puuid = puuid.clone();
    let mut sso = session.sso;
    let mut access = None;
    if sso.get("ssid").and_then(Value::as_str).is_some_and(|s| !s.is_empty()) {
        account.extra.insert(
            "sso_expires".into(),
            session.sso_expires.map_or(Value::Null, |e| json!(e)),
        );
        access = riot_api::mint_access_token(&mut sso).ok().flatten();
        account.extra.insert("sso".into(), Value::Object(sso.clone()));
        if let Some(at) = &access {
            account.extra.insert("access_token".into(), json!(at));
        }
    }

    let warn = access.as_deref().and_then(|at| {
        riot_api::verify_mfa(at, &seed)
            .err()
            .map(|e| format!("MFA enabled but verification failed:\n{e}\n\nSeed saved anyway."))
    });

    let push_note = register_push(access.as_deref(), puuid.as_deref(), &token);
    LoginOutcome::Success { account, name, warn, push_note }
}

fn login_err(title: &str, text: &str) -> LoginOutcome {
    LoginOutcome::Error { title: title.into(), text: text.into(), details: None }
}

/// Register this account's FCM device so logins push here (port of `_register_push`).
fn register_push(access: Option<&str>, puuid: Option<&str>, token: &TokenHandle) -> String {
    if puuid.is_none() {
        return "\n\n(Push approval unavailable: could not read account id.)".into();
    }
    let Some(access) = access else {
        return "\n\n(Push approval unavailable: missing access token.)".into();
    };
    let fcm_token = match token.wait_for_token(Duration::from_secs(30)) {
        Some(t) if !t.is_empty() => t,
        _ => return "\n\n(Push approval unavailable: listener not ready.)".into(),
    };
    match riot_api::register_mfa_push_device(access, &fcm_token) {
        Ok(()) => "\n\nPush approval is enabled for this account.".into(),
        Err(e) => format!("\n\n(Push approval registration failed: {e})"),
    }
}

fn push_is_stale(push: &Push) -> bool {
    let Some(attempted_at) = push.get("attempted_at") else {
        return false;
    };
    let ms = attempted_at
        .as_str()
        .and_then(|s| s.parse::<f64>().ok())
        .or_else(|| attempted_at.as_f64());
    let Some(ms) = ms else {
        return false;
    };
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0);
    now - ms / 1000.0 > PUSH_TTL_SECONDS
}

fn push_who(push: &Push, account: &Account) -> String {
    let gn = push.get("riot_id_game_name").and_then(Value::as_str);
    let tl = push.get("riot_id_tag_line").and_then(Value::as_str);
    match (gn, tl) {
        (Some(gn), Some(tl)) if !gn.is_empty() && !tl.is_empty() => format!("{gn}#{tl}"),
        (Some(gn), _) if !gn.is_empty() => gn.to_string(),
        _ => account.name.clone(),
    }
}

fn push_time(push: &Push) -> String {
    match push.get("attempted_at").and_then(|v| {
        v.as_str().and_then(|s| s.parse::<i64>().ok()).or_else(|| v.as_i64())
    }) {
        Some(ms) => fmt_ms(ms),
        None => "just now".into(),
    }
}

/// Format an epoch-millisecond timestamp as UTC HH:MM:SS.
fn fmt_ms(ms: i64) -> String {
    let secs = (ms / 1000).rem_euclid(86400);
    format!("{:02}:{:02}:{:02} UTC", secs / 3600, (secs % 3600) / 60, secs % 60)
}

/// Pull (lat, lon, timestamp_ms) out of a QR session-info response.
fn geo_from_info(info: &Value) -> (Option<String>, Option<String>, Option<i64>) {
    for key in ["request", "auth_session"] {
        let Some(node) = info.get(key) else { continue };
        let Some(geo) = node.get("geolocation") else { continue };
        let lat = geo.get("lat");
        let lon = geo.get("lon");
        if let (Some(lat), Some(lon)) = (lat, lon) {
            let to_s = |v: &Value| v.as_str().map(String::from).or_else(|| v.as_f64().map(|f| f.to_string()));
            let ts = node.get("timestamp").and_then(|t| {
                t.as_i64().or_else(|| t.as_str().and_then(|s| s.parse().ok()))
            });
            return (to_s(lat), to_s(lon), ts);
        }
    }
    (None, None, None)
}

/// Open a URL in the user's default browser.
fn open_url(url: &str) {
    #[cfg(target_os = "windows")]
    let _ = std::process::Command::new("cmd").args(["/c", "start", "", url]).spawn();
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open").arg(url).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let _ = std::process::Command::new("xdg-open").arg(url).spawn();
}

impl Render for Riot2fa {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (frac, secs) = timer_state();

        if self.needs_raise {
            self.needs_raise = false;
            window.activate_window();
        }

        let header = div()
            .flex()
            .items_center()
            .gap(px(6.))
            .child(
                div()
                    .flex_1()
                    .text_size(px(15.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(0x8888aa))
                    .child("RIOT 2FA"),
            )
            .child(button("add-login", "Add an account", Kind::Primary).on_click(cx.listener(
                |this, _: &ClickEvent, window, cx| this.add_via_login(window, cx),
            )))
            .child(button("add-manual", "Manual", Kind::Secondary).on_click(cx.listener(
                |this, _: &ClickEvent, window, cx| this.open_modal(Modal::AddManual, window, cx),
            )))
            .child(button("import", "Import", Kind::Secondary).on_click(cx.listener(
                |this, _: &ClickEvent, window, cx| this.open_modal(Modal::Import, window, cx),
            )))
            .child(
                button("qr", "▣", Kind::Secondary)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.scan_qr(cx))),
            );

        let mut list = div()
            .id("accounts")
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .gap(px(6.))
            .overflow_y_scroll();
        if self.accounts.is_empty() {
            list = list.child(
                div()
                    .flex()
                    .justify_center()
                    .py(px(40.))
                    .text_color(rgb(0x44445a))
                    .child("No accounts yet — add one with the buttons above"),
            );
        } else {
            for (ix, account) in self.accounts.iter().enumerate() {
                list = list.child(self.render_card(ix, account, frac, secs, cx));
            }
        }

        let mut root = div()
            .id("root")
            .key_context(CONTEXT)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::cancel))
            .on_action(cx.listener(Self::submit))
            .on_action(cx.listener(Self::focus_next))
            .relative()
            .size_full()
            .bg(rgb(0x0c0c10))
            .font_family(UI_FONT)
            .text_size(px(13.))
            .text_color(rgb(0xc8c8d0))
            .child(
                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .px(px(18.))
                    .py(px(14.))
                    .child(header)
                    .child(list),
            );

        if let Some((_, pos)) = self.menu {
            root = root
                .child(
                    div()
                        .id("menu-backdrop")
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full()
                        .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                            this.menu = None;
                            cx.notify();
                        })),
                )
                .child(self.render_menu(pos, window, cx));
        }
        if let Some(modal) = &self.modal {
            root = root.child(self.render_modal(modal, cx));
        }
        if let Some(toast) = &self.toast {
            let (bg, fg, border) =
                if toast.error { (0x1e1414, 0xcc5555, 0x3a1e1e) } else { (0x141e14, 0x66bb66, 0x1e3a1e) };
            root = root.child(
                div().absolute().bottom(px(16.)).left_0().w_full().flex().justify_center().child(
                    div()
                        .px(px(14.))
                        .py(px(7.))
                        .bg(rgb(bg))
                        .text_color(rgb(fg))
                        .border_1()
                        .border_color(rgb(border))
                        .rounded(px(8.))
                        .text_size(px(12.))
                        .font_weight(FontWeight::MEDIUM)
                        .child(toast.text.clone()),
                ),
            );
        }
        root
    }
}

impl Focusable for Riot2fa {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

fn main() {
    // One running copy per user: a later launch raises the first copy and exits.
    let mut instance = single_instance::SingleInstance::new();
    if !instance.acquire() {
        instance.activate_existing();
        return;
    }
    // Option<Receiver<()>>; moved into the app and drained for window raises.
    let mut activations = instance.listen();
    // Keep the guard alive for the whole process.
    let _instance = instance;

    application().run(move |cx: &mut App| {
        text_input::bind_keys(cx);
        cx.bind_keys([
            KeyBinding::new("enter", Submit, Some(CONTEXT)),
            KeyBinding::new("escape", Cancel, Some(CONTEXT)),
            KeyBinding::new("tab", FocusNext, Some(CONTEXT)),
        ]);

        let activations = activations.take();
        let bounds = Bounds::centered(None, size(px(560.), px(400.)), cx);
        let window = cx
            .open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    window_min_size: Some(size(px(480.), px(300.))),
                    titlebar: Some(TitlebarOptions {
                        title: Some(format!("Riot 2FA  v{APP_VERSION}").into()),
                        ..Default::default()
                    }),
                    app_id: Some("riot2fa".into()),
                    ..Default::default()
                },
                |_, cx| cx.new(|cx| Riot2fa::new(cx, activations)),
            )
            .expect("failed to open the main window");
        window
            .update(cx, |view, window, cx| window.focus(&view.focus_handle, cx))
            .ok();
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        cx.activate(true);
    });
}
