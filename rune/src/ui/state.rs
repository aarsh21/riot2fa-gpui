use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rune::{CopyError, Key, KeyEvent, Latest, SecretCopy, SecretState, TextEdit, Tx, Waker};
use serde_json::Value;

use crate::fcm::{self, FcmEvent, FcmStatus, Push, TokenHandle};
use crate::login::{LoginProgress, LoginStage};
use crate::mobile::{
    self, Approvals, FlowAction, FlowError, GeocodeOutcome, LoginOutcome, MfaResponseOutcome,
    PushRegisterOutcome, QrApproveOutcome, QrInfoData, QrInfoOutcome, QrScanOutcome,
};
use crate::totp;
use crate::vault::{self, Account};

use super::style::RIOT_ACCOUNT_URL;
use super::update::UpdateState;

const TOAST_MS: u64 = 2_600;
const COPY_FEEDBACK_MS: u64 = 1_800;
const SECRET_CLEAR_SECS: u64 = 30;
const SECRET_CLEAR_AFTER: Duration = Duration::from_secs(SECRET_CLEAR_SECS);
const SECRET_COPY_TIMEOUT_MS: u64 = 5_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    Accounts,
    Android,
}

impl Tab {
    pub fn index(self) -> usize {
        match self {
            Tab::Accounts => 0,
            Tab::Android => 1,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PromptPhase {
    Waiting,
    Answering { approve: bool },
    Failed(String),
    Expired,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Modal {
    AddManual,
    Import,
    ViewSecret {
        index: usize,
    },
    Share {
        index: usize,
        code: String,
    },
    ConfirmRemove {
        index: usize,
        error: Option<String>,
    },
    Login {
        stage: LoginStage,
    },
    Linked {
        name: String,
        approvals: Approvals,
        short_session: bool,
        warn: Option<String>,
    },
    Working {
        title: String,
        message: String,
    },
    MfaPrompt {
        account_index: usize,
        suuid: String,
        cluster: String,
        puuid: String,
        who: String,
        location: String,
        geo: Option<(String, String)>,
        location_id: u64,
        time: String,
        phase: PromptPhase,
    },
    QrPick {
        usable: Vec<usize>,
        suuid: String,
        cluster: String,
    },
    QrConfirm {
        account_index: usize,
        name: String,
        suuid: String,
        cluster: String,
        token: String,
        location: String,
        geo: Option<(String, String)>,
        location_id: u64,
        time: Option<String>,
        busy: bool,
    },
    Info {
        title: String,
        message: String,
    },
    Error {
        title: String,
        message: String,
        details: Option<String>,
        show_details: bool,
        action: Option<FlowAction>,
    },
}

enum QrAfterSave {
    Confirm {
        account_index: usize,
        name: String,
        suuid: String,
        cluster: String,
        token: String,
        geo: Option<(String, String)>,
        time: Option<String>,
    },
    Error(FlowError),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SecretCopyTarget {
    RowSecret,
    SecretDialog { index: usize },
    ShareDialog { index: usize },
}

#[derive(Debug)]
pub struct PendingSecretCopy {
    pub handle: SecretCopy,
    pub target: SecretCopyTarget,
    pub account_seed: String,
    pub deadline_ms: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToastKind {
    Success,
    Error,
}

enum StorageOutcome {
    Load(Result<Vec<Account>, String>),
    Save {
        next: Vec<Account>,
        result: Result<(), String>,
    },
}

enum PendingSave {
    AddManual(String),
    Import {
        name: String,
        push: Option<usize>,
    },
    Remove(String),
    Login {
        name: String,
        seed: String,
        warn: Option<String>,
        approvals: Approvals,
        short_session: bool,
    },
    QrSession(QrAfterSave),
    PushSession {
        name: String,
        approvals: Approvals,
    },
}

struct FcmRuntime {
    events: Option<std::sync::mpsc::Receiver<FcmEvent>>,
    token: TokenHandle,
    waker: Arc<Mutex<Option<Waker>>>,
}

impl FcmRuntime {
    fn idle() -> Self {
        Self {
            events: None,
            token: TokenHandle::unavailable(),
            waker: Arc::new(Mutex::new(None)),
        }
    }

    fn start(&mut self) {
        if self.events.is_some() {
            return;
        }
        let handle = fcm::start(self.waker.clone());
        self.events = Some(handle.events);
        self.token = handle.token;
    }

    fn token(&self) -> TokenHandle {
        self.token.clone()
    }

    fn attach_waker(&self, waker: Waker) {
        *self.waker.lock().unwrap_or_else(|err| err.into_inner()) = Some(waker);
    }

    fn take_events(&self) -> Vec<FcmEvent> {
        let mut events = Vec::new();
        if let Some(receiver) = &self.events {
            while let Ok(event) = receiver.try_recv() {
                events.push(event);
            }
        }
        events
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Toast {
    pub kind: ToastKind,
    pub text: String,
    pub until_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CopyFeedback {
    pub seed: String,
    pub until_ms: u64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Clock {
    pub wall_ms: u64,
    pub unix: u64,
    pub progress: f32,
    pub secs_left: u64,
}

impl Clock {
    pub fn now() -> Self {
        let wall = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        let wall_ms = u64::try_from(wall.as_millis()).unwrap_or(u64::MAX);
        let unix = wall.as_secs();
        let period_ms = totp::PERIOD * 1_000;
        let into_ms =
            ((unix % totp::PERIOD) * 1_000 + u64::from(wall.subsec_millis())).min(period_ms);
        let remaining_ms = period_ms.saturating_sub(into_ms);
        let progress = remaining_ms as f32 / period_ms as f32;
        let secs_left = remaining_ms.div_ceil(1_000).clamp(1, totp::PERIOD);
        Self {
            wall_ms,
            unix,
            progress,
            secs_left,
        }
    }
}

pub struct State {
    pub accounts: Vec<Account>,
    pub load_error: Option<String>,
    in_memory: bool,
    storage: Latest<StorageOutcome>,
    storage_loading: bool,
    load_retry: bool,
    pending_save: Option<PendingSave>,
    pub tab: Tab,
    pub modal: Option<Modal>,
    pub menu_open: Option<usize>,
    pub revealed: Vec<bool>,
    pub copy_feedback: Option<CopyFeedback>,
    pub toast: Option<Toast>,
    pub pending_secret_copy: Option<PendingSecretCopy>,
    pub secret_copy_error: Option<String>,
    pub share_copy_error: Option<String>,
    pub clock: Clock,
    pub update: UpdateState,
    pub fcm_status: FcmStatus,
    pub login_busy: bool,
    pub qr_busy: bool,
    pub phone_guide_open: bool,
    fcm: FcmRuntime,
    login: LoginProgress,
    login_job: Latest<LoginOutcome>,
    qr_scan_job: Latest<QrScanOutcome>,
    qr_info_job: Latest<QrInfoOutcome>,
    qr_approve_job: Latest<QrApproveOutcome>,
    mfa_job: Latest<MfaResponseOutcome>,
    push_job: Latest<PushRegisterOutcome>,
    deferred_pushes: VecDeque<PushRegisterOutcome>,
    geocode_job: Latest<GeocodeOutcome>,
    location_seq: u64,
    pending_pushes: VecDeque<Push>,

    pub manual_name: TextEdit,
    pub manual_secret: TextEdit,
    pub manual_name_error: Option<String>,
    pub manual_secret_error: Option<String>,
    pub manual_save_error: Option<String>,

    pub import_code: TextEdit,
    pub import_error: Option<String>,
    pub import_save_error: Option<String>,

    #[cfg(test)]
    pub clock_frozen: bool,
}

impl State {
    #[cfg(any(not(test), target_os = "linux"))]
    pub fn load() -> Self {
        let mut state = Self::fresh();
        state.start_load(false);
        state.update.start_for_desktop();
        state.start_fcm();
        state
    }

    fn start_fcm(&mut self) {
        if !mobile::background_allowed() {
            return;
        }
        self.fcm.start();
        self.fcm_status = FcmStatus::Starting;
    }

    fn fresh() -> Self {
        Self {
            accounts: Vec::new(),
            load_error: None,
            in_memory: false,
            storage: Latest::default(),
            storage_loading: false,
            load_retry: false,
            pending_save: None,
            tab: Tab::Accounts,
            modal: None,
            menu_open: None,
            revealed: Vec::new(),
            copy_feedback: None,
            toast: None,
            pending_secret_copy: None,
            secret_copy_error: None,
            share_copy_error: None,
            clock: Clock::now(),
            update: UpdateState::default(),
            fcm_status: FcmStatus::Unavailable("Push listener is not running.".to_string()),
            login_busy: false,
            qr_busy: false,
            phone_guide_open: false,
            fcm: FcmRuntime::idle(),
            login: LoginProgress::new(Arc::default()),
            login_job: Latest::default(),
            qr_scan_job: Latest::default(),
            qr_info_job: Latest::default(),
            qr_approve_job: Latest::default(),
            mfa_job: Latest::default(),
            push_job: Latest::default(),
            deferred_pushes: VecDeque::new(),
            geocode_job: Latest::default(),
            location_seq: 0,
            pending_pushes: VecDeque::new(),
            manual_name: TextEdit::default(),
            manual_secret: TextEdit::default(),
            manual_name_error: None,
            manual_secret_error: None,
            manual_save_error: None,
            import_code: TextEdit::default(),
            import_error: None,
            import_save_error: None,
            #[cfg(test)]
            clock_frozen: false,
        }
    }

    fn accept_loaded(&mut self, accounts: Vec<Account>) {
        self.revealed = vec![false; accounts.len()];
        self.accounts = accounts;
        self.load_error = None;
        self.menu_open = None;
        self.copy_feedback = None;
    }

    fn start_load(&mut self, retry: bool) {
        self.storage_loading = true;
        self.load_retry = retry;
        if !retry {
            self.load_error = None;
        }
        self.storage
            .request((), |_| StorageOutcome::Load(vault::load()));
    }

    pub fn storage_ready(&self) -> bool {
        !self.storage_loading && self.load_error.is_none()
    }

    pub fn is_loading(&self) -> bool {
        self.storage_loading
    }

    pub fn retry_load(&mut self) {
        if self.in_memory {
            if self.load_error.is_some() {
                self.show_toast(
                    ToastKind::Error,
                    "Synthetic scene: your vault was not accessed. Nothing was changed.",
                );
            }
            return;
        }
        if self.storage_loading || self.pending_save.is_some() {
            return;
        }
        self.start_load(true);
    }

    pub fn show_toast(&mut self, kind: ToastKind, text: impl Into<String>) {
        self.toast = Some(Toast {
            kind,
            text: text.into(),
            until_ms: self.clock.wall_ms.saturating_add(TOAST_MS),
        });
    }

    pub fn copied_feedback(&self, seed: &str) -> bool {
        self.copy_feedback
            .as_ref()
            .is_some_and(|feedback| feedback.seed == seed && self.clock.wall_ms < feedback.until_ms)
    }

    fn queue_save(&mut self, next: Vec<Account>, pending: PendingSave) -> Result<(), String> {
        if let Some(err) = &self.load_error {
            return Err(format!(
                "the saved accounts couldn't be loaded ({})",
                err.trim().trim_end_matches('.')
            ));
        }
        if self.in_memory {
            self.accounts = next;
            self.revealed = vec![false; self.accounts.len()];
            self.copy_feedback = None;
            self.menu_open = None;
            self.complete_save(pending);
            return Ok(());
        }
        self.pending_save = Some(pending);
        self.storage.request((), move |_| {
            let result = vault::save(&next);
            StorageOutcome::Save { next, result }
        });
        Ok(())
    }

    fn finish_saved_modal(&mut self) {
        self.clear_modal_fields();
        self.show_next_push_if_idle();
    }

    fn show_info_modal(&mut self, title: impl Into<String>, message: impl Into<String>) {
        self.modal = Some(Modal::Info {
            title: title.into(),
            message: message.into(),
        });
    }

    fn show_error_modal(&mut self, error: FlowError) {
        self.modal = Some(Modal::Error {
            title: error.title,
            message: error.message,
            details: error.details,
            show_details: false,
            action: error.action,
        });
    }

    fn finish_push_registration(&mut self, name: &str, approvals: Approvals) {
        match approvals {
            Ok(()) => self.show_toast(
                ToastKind::Success,
                format!("Sign-in approvals are on for {name}"),
            ),
            Err(reason) => self.show_info_modal(
                "Sign-in approvals are off",
                format!("{name} was imported and its codes work. {reason}"),
            ),
        }
    }

    fn unsaved_login_error(name: &str, seed: &str, reason: &str) -> FlowError {
        FlowError::with_details(
            "Copy this secret key now",
            format!(
                "Riot turned on 2FA for {name}, but the account couldn't be saved here. Copy the secret key and keep it safe, or you may lose access. {reason}"
            ),
            format!("Secret key: {seed}"),
        )
    }

    fn show_unsaved_login(&mut self, name: &str, seed: &str, reason: &str) {
        self.show_error_modal(Self::unsaved_login_error(name, seed, reason));
        self.toggle_error_details();
    }

    fn start_push_registration(&mut self, index: usize, name: String) {
        let Some(account) = self.accounts.get(index).cloned() else {
            return;
        };
        if !mobile::background_allowed() || self.in_memory {
            return;
        }
        let token = self.fcm.token();
        self.push_job.request((), move |_| {
            mobile::register_push_for_account(index, name.clone(), &account, token)
        });
    }

    fn complete_save(&mut self, pending: PendingSave) {
        match pending {
            PendingSave::AddManual(name) => {
                self.finish_saved_modal();
                self.show_toast(ToastKind::Success, format!("Added {name}"));
            }
            PendingSave::Import { name, push } => {
                self.finish_saved_modal();
                self.show_toast(ToastKind::Success, format!("Imported {name}"));
                if let Some(index) = push {
                    self.start_push_registration(index, name);
                }
            }
            PendingSave::Remove(name) => {
                self.finish_saved_modal();
                self.show_toast(ToastKind::Success, format!("Removed {name}"));
            }
            PendingSave::Login {
                name,
                warn,
                approvals,
                short_session,
                ..
            } => {
                self.clear_modal_fields();
                self.login_busy = false;
                self.modal = Some(Modal::Linked {
                    name,
                    approvals,
                    short_session,
                    warn,
                });
            }
            PendingSave::QrSession(after) => {
                self.clear_modal_fields();
                self.qr_busy = false;
                match after {
                    QrAfterSave::Confirm {
                        account_index,
                        name,
                        suuid,
                        cluster,
                        token,
                        geo,
                        time,
                    } => {
                        self.open_qr_confirm(QrInfoData {
                            account_index,
                            name,
                            suuid,
                            cluster,
                            token,
                            geo,
                            time,
                        });
                    }
                    QrAfterSave::Error(error) => self.show_error_modal(error),
                }
            }
            PendingSave::PushSession { name, approvals } => {
                self.finish_push_registration(&name, approvals);
            }
        }
    }

    fn fail_save(&mut self, pending: &PendingSave, err: &str) {
        let message = save_failure(err);
        match pending {
            PendingSave::AddManual(_) => {
                if matches!(self.modal, Some(Modal::AddManual)) {
                    self.manual_save_error = Some(message);
                } else {
                    self.show_toast(ToastKind::Error, message);
                }
            }
            PendingSave::Import { .. } => {
                if matches!(self.modal, Some(Modal::Import)) {
                    self.import_save_error = Some(message);
                } else {
                    self.show_toast(ToastKind::Error, message);
                }
            }
            PendingSave::Remove(_) => match &mut self.modal {
                Some(Modal::ConfirmRemove { error, .. }) => *error = Some(message),
                _ => self.show_toast(ToastKind::Error, message),
            },
            PendingSave::Login { name, seed, .. } => {
                self.login_busy = false;
                self.clear_modal_fields();
                self.show_unsaved_login(name, seed, &message);
            }
            PendingSave::QrSession(_) => {
                self.qr_busy = false;
                self.clear_modal_fields();
                self.show_error_modal(FlowError::new("Couldn't save refreshed session", message));
            }
            PendingSave::PushSession { .. } => {
                if self.modal.is_none() {
                    self.show_error_modal(FlowError::new(
                        "Couldn't save refreshed session",
                        message,
                    ));
                } else {
                    self.show_toast(ToastKind::Error, message);
                }
            }
        }
    }

    fn finish_load(&mut self, result: Result<Vec<Account>, String>) {
        let retry = self.load_retry;
        self.load_retry = false;
        self.storage_loading = false;
        match result {
            Ok(accounts) => {
                let count = accounts.len();
                self.accept_loaded(accounts);
                if retry {
                    let message = match count {
                        0 => "Vault loaded — no accounts saved yet".to_string(),
                        1 => "Loaded 1 account".to_string(),
                        n => format!("Loaded {n} accounts"),
                    };
                    self.show_toast(ToastKind::Success, message);
                }
            }
            Err(err) => {
                self.accounts.clear();
                self.revealed.clear();
                self.menu_open = None;
                self.copy_feedback = None;
                self.load_error = Some(err);
                if retry {
                    self.show_toast(
                        ToastKind::Error,
                        "Still couldn't load your accounts. Nothing was changed.",
                    );
                }
            }
        }
    }

    fn finish_save(&mut self, next: Vec<Account>, result: Result<(), String>) {
        let Some(pending) = self.pending_save.take() else {
            return;
        };
        match result {
            Ok(()) => {
                self.accounts = next;
                self.revealed = vec![false; self.accounts.len()];
                self.copy_feedback = None;
                self.menu_open = None;
                self.complete_save(pending);
            }
            Err(err) => self.fail_save(&pending, &err),
        }
    }

    fn resolve_storage(&mut self) -> bool {
        let Some(outcome) = self.storage.take() else {
            return false;
        };
        match outcome {
            StorageOutcome::Load(result) => self.finish_load(result),
            StorageOutcome::Save { next, result } => self.finish_save(next, result),
        }
        true
    }

    pub fn pick_tab(&mut self, index: usize) {
        if self.modal.is_some() {
            return;
        }
        self.menu_open = None;
        self.tab = match index {
            0 => Tab::Accounts,
            _ => Tab::Android,
        };
    }

    pub fn close_menu(&mut self) {
        self.menu_open = None;
    }

    pub fn toggle_menu(&mut self, index: usize) {
        self.menu_open = if self.menu_open == Some(index) {
            None
        } else {
            Some(index)
        };
    }

    fn sample_clock(&self) -> Clock {
        #[cfg(test)]
        if self.clock_frozen {
            return self.clock;
        }
        Clock::now()
    }

    fn cancel_pending_secret_copy(&mut self) {
        if let Some(pending) = self.pending_secret_copy.take() {
            pending.handle.clear_now();
        }
    }

    fn modal_matches_secret(&self, index: usize, seed: &str) -> bool {
        matches!(self.modal, Some(Modal::ViewSecret { index: i }) if i == index)
            && self
                .accounts
                .get(index)
                .is_some_and(|account| account.seed == seed)
    }

    fn modal_matches_share(&self, index: usize, seed: &str) -> bool {
        matches!(self.modal, Some(Modal::Share { index: i, .. }) if i == index)
            && self
                .accounts
                .get(index)
                .is_some_and(|account| account.seed == seed)
    }

    fn clear_manual_errors(&mut self) {
        self.manual_name_error = None;
        self.manual_secret_error = None;
        self.manual_save_error = None;
    }

    fn clear_import_errors(&mut self) {
        self.import_error = None;
        self.import_save_error = None;
    }

    pub fn open_manual(&mut self) {
        if !self.storage_ready() {
            let message = if self.is_loading() {
                "Accounts are still loading. Try again in a moment."
            } else {
                "Accounts couldn't be loaded, so adding is disabled to protect the saved file."
            };
            self.show_toast(ToastKind::Error, message);
            return;
        }
        self.menu_open = None;
        self.clear_modal_fields();
        self.clear_manual_errors();
        self.manual_name = TextEdit::new("");
        self.manual_name.focused = true;
        self.manual_secret = TextEdit::new("");
        self.import_code = TextEdit::default();
        self.modal = Some(Modal::AddManual);
    }

    pub fn open_import(&mut self) {
        if !self.storage_ready() {
            let message = if self.is_loading() {
                "Accounts are still loading. Try again in a moment."
            } else {
                "Accounts couldn't be loaded, so importing is disabled to protect the saved file."
            };
            self.show_toast(ToastKind::Error, message);
            return;
        }
        self.menu_open = None;
        self.clear_modal_fields();
        self.clear_import_errors();
        self.manual_name = TextEdit::default();
        self.manual_secret = TextEdit::default();
        self.import_code = TextEdit::new("");
        self.import_code.focused = true;
        self.modal = Some(Modal::Import);
    }

    fn clear_modal_fields(&mut self) {
        self.modal = None;
        self.manual_name = TextEdit::default();
        self.manual_secret = TextEdit::default();
        self.import_code = TextEdit::default();
        self.clear_manual_errors();
        self.clear_import_errors();
        self.secret_copy_error = None;
        self.share_copy_error = None;
    }

    pub(crate) fn dismiss_modal_for_hide(&mut self) {
        self.clear_modal_fields();
    }

    pub fn close_modal(&mut self) {
        if self.pending_save.is_some() {
            return;
        }
        match &self.modal {
            Some(Modal::Login { .. }) => {
                if !self.login.cancel() {
                    return;
                }
                self.login_busy = false;
            }
            Some(Modal::MfaPrompt {
                phase: PromptPhase::Answering { .. },
                ..
            })
            | Some(Modal::QrConfirm { busy: true, .. })
            | Some(Modal::Working { .. }) => return,
            _ => {}
        }
        let leaving_modal = self.modal.is_some();
        self.clear_modal_fields();
        if leaving_modal {
            self.show_next_push_if_idle();
        }
    }

    pub fn name_changed(&mut self) {
        self.manual_name_error = None;
        self.manual_save_error = None;
    }

    pub fn secret_changed(&mut self) {
        self.manual_secret_error = None;
        self.manual_save_error = None;
    }

    pub fn import_changed(&mut self) {
        self.clear_import_errors();
    }

    pub fn submit_manual(&mut self) {
        if !matches!(self.modal, Some(Modal::AddManual)) || self.pending_save.is_some() {
            return;
        }
        let name = self.manual_name.text.trim().to_string();
        let secret = self.manual_secret.text.clone();
        self.manual_name_error = if name.is_empty() {
            Some("Enter an account name.".to_string())
        } else {
            None
        };
        self.manual_secret_error = if secret.trim().is_empty() {
            Some("Enter a Base32 secret or otpauth:// link.".to_string())
        } else {
            None
        };
        self.manual_save_error = None;
        if self.manual_name_error.is_some() || self.manual_secret_error.is_some() {
            return;
        }

        let account = match vault::manual(&name, &secret, &self.accounts) {
            Ok(account) => account,
            Err(err) => {
                self.manual_secret_error = Some(err);
                return;
            }
        };
        let added = account.name.clone();
        let mut next = self.accounts.clone();
        next.push(account);
        if let Err(err) = self.queue_save(next, PendingSave::AddManual(added)) {
            self.manual_save_error = Some(save_failure(&err));
        }
    }

    pub fn submit_import(&mut self) {
        if !matches!(self.modal, Some(Modal::Import)) || self.pending_save.is_some() {
            return;
        }
        let text = self.import_code.text.clone();
        self.clear_import_errors();
        if text.trim().is_empty() {
            self.import_error = Some("Paste a RIOT2FA1-… share code.".to_string());
            return;
        }
        let account = match vault::import(&text, &self.accounts) {
            Ok(account) => account,
            Err(err) => {
                self.import_error = Some(err);
                return;
            }
        };
        let imported = account.name.clone();
        let next_index = self.accounts.len();
        let push = (account.puuid.is_some()
            && (account.has_sso() || account.access_token.is_some()))
        .then_some(next_index);
        let mut next = self.accounts.clone();
        next.push(account);
        if let Err(err) = self.queue_save(
            next,
            PendingSave::Import {
                name: imported,
                push,
            },
        ) {
            self.import_save_error = Some(save_failure(&err));
        }
    }

    pub fn toggle_reveal(&mut self, index: usize) {
        self.menu_open = None;
        if let Some(revealed) = self.revealed.get_mut(index) {
            *revealed = !*revealed;
        }
    }

    pub fn copy_code(&mut self, index: usize, tx: &mut Tx) {
        self.menu_open = None;
        let Some(account) = self.accounts.get(index) else {
            return;
        };
        let seed = account.seed.clone();
        let name = account.name.clone();
        let now = self.sample_clock();
        self.clock = now;
        self.copy_feedback = None;
        match totp::totp_sha256_at(&seed, now.unix) {
            Ok(code) => {
                self.cancel_pending_secret_copy();
                self.toast = None;
                tx.copy_then(code, move |state: &mut State, result, tx| {
                    tx.animated();
                    state.finish_code_copy(&seed, &name, result);
                });
            }
            Err(_) => self.show_toast(
                ToastKind::Error,
                "That account's stored secret is invalid. Remove and re-add it.",
            ),
        }
    }

    fn finish_code_copy(&mut self, seed: &str, name: &str, result: Result<(), CopyError>) {
        match result {
            Ok(()) => {
                let now = self.sample_clock();
                self.clock = now;
                self.copy_feedback = Some(CopyFeedback {
                    seed: seed.to_string(),
                    until_ms: now.wall_ms.saturating_add(COPY_FEEDBACK_MS),
                });
                self.show_toast(ToastKind::Success, format!("Copied code for {name}"));
            }
            Err(CopyError::Superseded) => {}
            Err(_) => {
                self.copy_feedback = None;
                self.show_toast(ToastKind::Error, "Couldn't copy the code. Try again.");
            }
        }
    }

    pub fn open_secret(&mut self, index: usize) {
        self.menu_open = None;
        if index < self.accounts.len() {
            self.secret_copy_error = None;
            self.modal = Some(Modal::ViewSecret { index });
        }
    }

    pub fn open_share(&mut self, index: usize) {
        self.menu_open = None;
        if let Some(account) = self.accounts.get(index) {
            let code = vault::export(account);
            self.share_copy_error = None;
            self.modal = Some(Modal::Share { index, code });
        }
    }

    pub fn ask_remove(&mut self, index: usize) {
        self.menu_open = None;
        if index < self.accounts.len() {
            self.modal = Some(Modal::ConfirmRemove { index, error: None });
        }
    }

    fn start_secret_copy(
        &mut self,
        text: String,
        target: SecretCopyTarget,
        account_seed: String,
        tx: &mut Tx,
    ) {
        self.cancel_pending_secret_copy();
        match target {
            SecretCopyTarget::SecretDialog { .. } => self.secret_copy_error = None,
            SecretCopyTarget::ShareDialog { .. } => self.share_copy_error = None,
            SecretCopyTarget::RowSecret => {}
        }
        let now = self.sample_clock();
        self.clock = now;
        self.toast = None;
        let handle = tx.copy_secret(text, SECRET_CLEAR_AFTER);
        self.pending_secret_copy = Some(PendingSecretCopy {
            handle,
            target,
            account_seed,
            deadline_ms: now.wall_ms.saturating_add(SECRET_COPY_TIMEOUT_MS),
        });
    }

    pub fn copy_secret(&mut self, index: usize, tx: &mut Tx) {
        self.menu_open = None;
        let Some(account) = self.accounts.get(index) else {
            return;
        };
        let seed = account.seed.clone();
        self.start_secret_copy(account.seed.clone(), SecretCopyTarget::RowSecret, seed, tx);
    }

    pub fn copy_modal_secret(&mut self, tx: &mut Tx) {
        let Some(Modal::ViewSecret { index }) = self.modal.clone() else {
            return;
        };
        let Some(account) = self.accounts.get(index) else {
            self.close_modal();
            return;
        };
        let seed = account.seed.clone();
        self.start_secret_copy(
            account.seed.clone(),
            SecretCopyTarget::SecretDialog { index },
            seed,
            tx,
        );
    }

    pub fn copy_share_code(&mut self, tx: &mut Tx) {
        let Some(Modal::Share { index, code }) = self.modal.clone() else {
            return;
        };
        let Some(account) = self.accounts.get(index) else {
            return;
        };
        let seed = account.seed.clone();
        self.start_secret_copy(code, SecretCopyTarget::ShareDialog { index }, seed, tx);
    }

    fn resolve_pending_secret_copy(&mut self) -> bool {
        let Some(pending) = self.pending_secret_copy.as_ref() else {
            return false;
        };
        let state = pending.handle.state();
        let expired = state == SecretState::Pending && self.clock.wall_ms >= pending.deadline_ms;
        if state == SecretState::Pending && !expired {
            return false;
        }
        let pending = self
            .pending_secret_copy
            .take()
            .expect("pending secret copy checked above");
        match state {
            SecretState::Holding => {
                self.secret_copy_succeeded(pending.target, &pending.account_seed);
            }
            SecretState::Failed(reason) => {
                self.secret_copy_failed(pending.target, &pending.account_seed, &reason);
            }
            SecretState::Pending => {
                pending.handle.clear_now();
                self.secret_copy_failed(
                    pending.target,
                    &pending.account_seed,
                    "the clipboard didn't respond",
                );
            }
            SecretState::Replaced | SecretState::Cleared => {
                self.secret_copy_failed(
                    pending.target,
                    &pending.account_seed,
                    "another clipboard action replaced the copy",
                );
            }
        }
        true
    }

    fn secret_copy_succeeded(&mut self, target: SecretCopyTarget, account_seed: &str) {
        let is_share = matches!(target, SecretCopyTarget::ShareDialog { .. });
        match target {
            SecretCopyTarget::RowSecret => {}
            SecretCopyTarget::SecretDialog { index } => {
                if self.modal_matches_secret(index, account_seed) {
                    self.close_modal();
                }
            }
            SecretCopyTarget::ShareDialog { index } => {
                if self.modal_matches_share(index, account_seed) {
                    self.close_modal();
                }
            }
        }
        let message = if is_share {
            format!("Share code copied — clipboard clears in {SECRET_CLEAR_SECS} s")
        } else {
            format!("Secret copied — clipboard clears in {SECRET_CLEAR_SECS} s")
        };
        self.show_toast(ToastKind::Success, message);
    }

    fn secret_copy_failed(&mut self, target: SecretCopyTarget, account_seed: &str, reason: &str) {
        let is_share = matches!(target, SecretCopyTarget::ShareDialog { .. });
        let toast = if is_share {
            "Couldn't copy the share code. Try again."
        } else {
            "Couldn't copy the secret. Try again."
        };
        match target {
            SecretCopyTarget::RowSecret => {}
            SecretCopyTarget::SecretDialog { index }
                if self.modal_matches_secret(index, account_seed) =>
            {
                self.secret_copy_error = Some(secret_copy_error("secret", reason));
            }
            SecretCopyTarget::ShareDialog { index }
                if self.modal_matches_share(index, account_seed) =>
            {
                self.share_copy_error = Some(secret_copy_error("share code", reason));
            }
            _ => {}
        }
        self.show_toast(ToastKind::Error, toast);
    }

    pub fn confirm_remove(&mut self) {
        if self.pending_save.is_some() {
            return;
        }
        let Some(Modal::ConfirmRemove { index, .. }) = self.modal.clone() else {
            return;
        };
        let Some(account) = self.accounts.get(index).cloned() else {
            self.close_modal();
            return;
        };
        let removed = account.name;
        let mut next = self.accounts.clone();
        next.remove(index);
        if let Err(err) = self.queue_save(next, PendingSave::Remove(removed)) {
            if let Some(Modal::ConfirmRemove { error, .. }) = &mut self.modal {
                *error = Some(save_failure(&err));
            }
        }
    }

    pub fn toggle_error_details(&mut self) {
        if let Some(Modal::Error { show_details, .. }) = &mut self.modal {
            *show_details = !*show_details;
        }
    }

    pub fn copy_error_details(&mut self, tx: &mut Tx) {
        let Some(Modal::Error {
            details: Some(details),
            ..
        }) = &self.modal
        else {
            return;
        };
        let details = details.clone();
        self.toast = None;
        tx.copy_then(details, |state: &mut State, result, tx| {
            tx.animated();
            match result {
                Ok(()) => state.show_toast(ToastKind::Success, "Copied error details"),
                Err(CopyError::Superseded) => {}
                Err(_) => state.show_toast(ToastKind::Error, "Couldn't copy the error details."),
            }
        });
    }

    fn next_location_id(&mut self) -> u64 {
        self.location_seq = self.location_seq.wrapping_add(1);
        self.location_seq
    }

    fn start_geocode(&mut self, id: u64, lat: String, lon: String) {
        self.geocode_job.request((), move |_| GeocodeOutcome {
            id,
            text: mobile::reverse_geocode_location(&lat, &lon),
        });
    }

    fn resolve_geocode_job(&mut self) -> bool {
        let Some(outcome) = self.geocode_job.take() else {
            return false;
        };
        match &mut self.modal {
            Some(Modal::MfaPrompt {
                location_id,
                location,
                ..
            })
            | Some(Modal::QrConfirm {
                location_id,
                location,
                ..
            }) if *location_id == outcome.id => {
                *location = outcome.text;
                true
            }
            _ => false,
        }
    }

    pub fn start_login(&mut self) {
        if self.login_busy || self.modal.is_some() {
            return;
        }
        if !self.storage_ready() {
            let message = if self.is_loading() {
                "Accounts are still loading. Try again in a moment."
            } else {
                "Accounts couldn't be loaded, so Riot login is disabled to protect the saved file."
            };
            self.show_toast(ToastKind::Error, message);
            return;
        }
        if !mobile::background_allowed() {
            self.show_toast(
                ToastKind::Error,
                "Riot login is unavailable in this preview.",
            );
            return;
        }
        self.menu_open = None;
        self.clear_modal_fields();
        let progress = LoginProgress::new(self.fcm.waker.clone());
        self.show_login(progress.clone());
        let token = self.fcm.token();
        self.login_job
            .request((), move |_| mobile::run_login(&progress, token));
    }

    pub fn show_login(&mut self, progress: LoginProgress) {
        self.login_busy = true;
        self.modal = Some(Modal::Login {
            stage: progress.stage(),
        });
        self.login = progress;
    }

    pub fn ready_to_quit(&mut self) -> bool {
        if matches!(self.pending_save, Some(PendingSave::Login { .. })) {
            return false;
        }
        !self.login_busy || self.login.cancel()
    }

    fn resolve_login_stage(&mut self) -> bool {
        let current = self.login.stage();
        match &mut self.modal {
            Some(Modal::Login { stage }) if *stage != current => {
                *stage = current;
                true
            }
            _ => false,
        }
    }

    fn resolve_login_job(&mut self) -> bool {
        let Some(outcome) = self.login_job.take() else {
            return false;
        };
        if !self.login_busy {
            return false;
        }
        self.login_busy = false;
        match outcome {
            LoginOutcome::Cancelled => {
                self.clear_modal_fields();
                self.show_next_push_if_idle();
            }
            LoginOutcome::Error(error) => {
                self.clear_modal_fields();
                self.show_error_modal(error);
            }
            LoginOutcome::Success {
                account,
                name,
                warn,
                approvals,
            } => {
                let short_session = mobile::session_is_scoped(&account);
                let seed = account.seed.clone();
                let mut next = self.accounts.clone();
                next.push(account);
                if let Err(err) = self.queue_save(
                    next,
                    PendingSave::Login {
                        name: name.clone(),
                        seed: seed.clone(),
                        warn,
                        approvals,
                        short_session,
                    },
                ) {
                    self.clear_modal_fields();
                    self.show_unsaved_login(&name, &seed, &save_failure(&err));
                }
            }
        }
        true
    }

    pub fn start_qr_scan(&mut self) {
        if self.qr_busy || self.login_busy || self.modal.is_some() {
            return;
        }
        if !self.storage_ready() {
            let message = if self.is_loading() {
                "Accounts are still loading. Try again in a moment."
            } else {
                "Accounts couldn't be loaded, so QR sign-in is disabled to protect the saved file."
            };
            self.show_toast(ToastKind::Error, message);
            return;
        }
        if !self.accounts.iter().any(|account| account.has_sso()) {
            self.show_error_modal(
                FlowError::new(
                    "No linked account",
                    "QR sign-in needs an account added with Riot login.",
                )
                .with_action(FlowAction::AddWithLogin),
            );
            return;
        }
        if !mobile::background_allowed() {
            self.show_toast(
                ToastKind::Error,
                "QR screen scanning is unavailable in this preview.",
            );
            return;
        }
        self.menu_open = None;
        self.qr_busy = true;
        self.modal = Some(Modal::Working {
            title: "Sign in with QR".to_string(),
            message: "Scanning the screen for a QR code…".to_string(),
        });
        crate::tray::hide_main_window();
        self.qr_scan_job.request((), |_| {
            std::thread::sleep(Duration::from_millis(450));
            let outcome = mobile::scan_screen_qr();
            crate::tray::show_main_window();
            outcome
        });
    }

    fn resolve_qr_scan_job(&mut self) -> bool {
        let Some(outcome) = self.qr_scan_job.take() else {
            return false;
        };
        self.qr_busy = false;
        self.clear_modal_fields();
        match outcome {
            QrScanOutcome::Decoded { suuid, cluster } => {
                let usable: Vec<usize> = self
                    .accounts
                    .iter()
                    .enumerate()
                    .filter(|(_, account)| account.has_sso())
                    .map(|(index, _)| index)
                    .collect();
                if usable.is_empty() {
                    self.show_error_modal(
                        FlowError::new(
                            "No linked account",
                            "QR sign-in needs an account added with Riot login.",
                        )
                        .with_action(FlowAction::AddWithLogin),
                    );
                } else {
                    let only = (usable.len() == 1).then(|| usable[0]);
                    self.modal = Some(Modal::QrPick {
                        usable,
                        suuid,
                        cluster,
                    });
                    if let Some(index) = only {
                        self.pick_qr_account(index);
                    }
                }
            }
            QrScanOutcome::NotRiot { decoded: Some(_) } => self.show_error_modal(
                FlowError::new(
                    "That isn't a Riot code",
                    "The QR code on screen doesn't sign in to Riot. Show the one from the Riot client, then scan again.",
                )
                .with_action(FlowAction::ScanAgain),
            ),
            QrScanOutcome::NotRiot { decoded: None } => self.show_error_modal(
                FlowError::new(
                    "No QR code found",
                    "Show the sign-in QR code from the Riot client on this screen, then scan again.",
                )
                .with_action(FlowAction::ScanAgain),
            ),
            QrScanOutcome::CaptureError(details) => self.show_error_modal(
                FlowError::with_details(
                    "Couldn't scan the screen",
                    "Riot 2FA wasn't able to capture this screen.",
                    details,
                )
                .with_action(FlowAction::ScanAgain),
            ),
        }
        true
    }

    pub fn run_error_action(&mut self, tx: &mut Tx) {
        let Some(Modal::Error {
            action: Some(action),
            ..
        }) = self.modal
        else {
            return;
        };
        self.clear_modal_fields();
        match action {
            FlowAction::RetryLogin | FlowAction::AddWithLogin => self.start_login(),
            FlowAction::ScanAgain => self.start_qr_scan(),
            FlowAction::OpenRiotAccount => open_riot_account(self, tx),
        }
        self.show_next_push_if_idle();
    }

    pub fn pick_qr_account(&mut self, index: usize) {
        let Some(Modal::QrPick {
            usable,
            suuid,
            cluster,
        }) = self.modal.clone()
        else {
            return;
        };
        if !usable.contains(&index) {
            return;
        }
        let Some(account) = self.accounts.get(index).cloned() else {
            return;
        };
        if !account.has_sso() {
            return;
        }
        if !mobile::background_allowed() {
            self.clear_modal_fields();
            self.show_toast(
                ToastKind::Error,
                "QR sign-in is unavailable in this preview.",
            );
            return;
        }
        let name = account.name.clone();
        self.modal = Some(Modal::Working {
            title: "Sign in with QR".to_string(),
            message: format!("Loading sign-in request for {name}…"),
        });
        self.qr_busy = true;
        self.qr_info_job.request((), move |_| {
            mobile::fetch_qr_info(
                index,
                name.clone(),
                &account,
                suuid.clone(),
                cluster.clone(),
            )
        });
    }

    fn resolve_qr_info_job(&mut self) -> bool {
        let Some(outcome) = self.qr_info_job.take() else {
            return false;
        };
        if let Some(update) = outcome.session_update {
            if outcome.account_index >= self.accounts.len() {
                self.qr_busy = false;
                self.clear_modal_fields();
                self.show_error_modal(FlowError::new(
                    "Account unavailable",
                    "That account was removed before the sign-in request could load.",
                ));
                return true;
            }
            let after = match outcome.result {
                Ok(data) => QrAfterSave::Confirm {
                    account_index: data.account_index,
                    name: data.name,
                    suuid: data.suuid,
                    cluster: data.cluster,
                    token: data.token,
                    geo: data.geo,
                    time: data.time,
                },
                Err(error) => QrAfterSave::Error(error),
            };
            let mut next = self.accounts.clone();
            update.apply(&mut next[outcome.account_index]);
            if let Err(err) = self.queue_save(next, PendingSave::QrSession(after)) {
                self.qr_busy = false;
                self.clear_modal_fields();
                self.show_error_modal(FlowError::new(
                    "Couldn't save refreshed session",
                    save_failure(&err),
                ));
            }
        } else {
            self.qr_busy = false;
            self.clear_modal_fields();
            match outcome.result {
                Ok(data) => self.open_qr_confirm(data),
                Err(error) => self.show_error_modal(error),
            }
        }
        true
    }

    fn open_qr_confirm(&mut self, data: QrInfoData) {
        let location_id = self.next_location_id();
        let geo = data.geo;
        let location = if geo.is_some() {
            "Looking up…".to_string()
        } else {
            "Unknown".to_string()
        };
        let time = data.time;
        self.qr_busy = false;
        self.modal = Some(Modal::QrConfirm {
            account_index: data.account_index,
            name: data.name,
            suuid: data.suuid,
            cluster: data.cluster,
            token: data.token,
            location,
            geo: geo.clone(),
            location_id,
            time,
            busy: false,
        });
        if let Some((lat, lon)) = geo {
            if mobile::background_allowed() {
                self.start_geocode(location_id, lat, lon);
            }
        }
    }

    pub fn approve_qr_signin(&mut self) {
        let Some(Modal::QrConfirm {
            name,
            suuid,
            cluster,
            token,
            busy: false,
            ..
        }) = self.modal.clone()
        else {
            return;
        };
        if !mobile::background_allowed() {
            self.show_toast(
                ToastKind::Error,
                "QR sign-in is unavailable in this preview.",
            );
            return;
        }
        if let Some(Modal::QrConfirm { busy, .. }) = &mut self.modal {
            *busy = true;
        }
        self.qr_approve_job.request((), move |_| {
            mobile::approve_qr(name.clone(), token.clone(), suuid.clone(), cluster.clone())
        });
    }

    fn resolve_qr_approve_job(&mut self) -> bool {
        let Some(outcome) = self.qr_approve_job.take() else {
            return false;
        };
        self.qr_busy = false;
        self.clear_modal_fields();
        match outcome.result {
            Ok(()) => {
                self.show_toast(ToastKind::Success, format!("Signed in as {}", outcome.name));
                self.show_next_push_if_idle();
            }
            Err(error) => self.show_error_modal(error),
        }
        true
    }

    pub fn respond_mfa(&mut self, approve: bool) {
        let Some(Modal::MfaPrompt {
            account_index,
            suuid,
            cluster,
            puuid,
            phase: PromptPhase::Waiting | PromptPhase::Failed(_),
            ..
        }) = self.modal.clone()
        else {
            return;
        };
        let Some(account) = self.accounts.get(account_index) else {
            self.close_modal();
            return;
        };
        if !mobile::background_allowed() {
            self.show_toast(
                ToastKind::Error,
                "Push approval is unavailable in this preview.",
            );
            return;
        }
        let seed = account.seed.clone();
        if let Some(Modal::MfaPrompt { phase, .. }) = &mut self.modal {
            *phase = PromptPhase::Answering { approve };
        }
        self.mfa_job.request((), move |_| {
            mobile::respond_to_mfa(
                suuid.clone(),
                cluster.clone(),
                puuid.clone(),
                seed.clone(),
                approve,
            )
        });
    }

    fn resolve_mfa_job(&mut self) -> bool {
        let Some(outcome) = self.mfa_job.take() else {
            return false;
        };
        let Some(Modal::MfaPrompt { phase, .. }) = &mut self.modal else {
            return true;
        };
        match outcome {
            MfaResponseOutcome::Answered { approved } => {
                self.clear_modal_fields();
                self.show_next_push_if_idle();
                self.show_toast(
                    ToastKind::Success,
                    if approved {
                        "Sign-in allowed"
                    } else {
                        "Sign-in refused"
                    },
                );
            }
            MfaResponseOutcome::Expired => *phase = PromptPhase::Expired,
            MfaResponseOutcome::Failed(reason) => *phase = PromptPhase::Failed(reason),
        }
        true
    }

    pub(crate) fn ingest_push(&mut self, push: Push) -> bool {
        let Some(puuid) = push
            .get("puuid")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
        else {
            return false;
        };
        if !self
            .accounts
            .iter()
            .any(|account| account.puuid.as_deref() == Some(puuid))
        {
            return false;
        }
        if mobile::push_is_stale(&push, mobile::now_secs()) {
            return false;
        }
        if let Some(suuid) = push
            .get("suuid")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
        {
            if matches!(&self.modal, Some(Modal::MfaPrompt { suuid: current, .. }) if current == suuid)
            {
                return false;
            }
            if self
                .pending_pushes
                .iter()
                .any(|queued| queued.get("suuid").and_then(Value::as_str) == Some(suuid))
            {
                return false;
            }
        }
        let was_idle = self.modal.is_none();
        self.pending_pushes.push_back(push);
        if was_idle {
            self.show_next_push_if_idle();
        }
        true
    }

    fn show_next_push_if_idle(&mut self) {
        if self.modal.is_some() {
            return;
        }
        while let Some(push) = self.pending_pushes.pop_front() {
            if mobile::push_is_stale(&push, mobile::now_secs()) {
                continue;
            }
            let Some(puuid) = push
                .get("puuid")
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty())
            else {
                continue;
            };
            let Some((account_index, who)) = self.accounts.iter().enumerate().find_map(|(i, a)| {
                (a.puuid.as_deref() == Some(puuid)).then(|| (i, mobile::push_who(&push, a)))
            }) else {
                continue;
            };
            let suuid = push
                .get("suuid")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let cluster = push
                .get("cluster")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let geo = mobile::push_geo(&push);
            let time = mobile::push_time(&push);
            let location_id = self.next_location_id();
            let location = if geo.is_some() {
                "Looking up…".to_string()
            } else {
                "Unknown".to_string()
            };
            self.modal = Some(Modal::MfaPrompt {
                account_index,
                suuid,
                cluster,
                puuid: puuid.to_string(),
                who,
                location,
                geo: geo.clone(),
                location_id,
                time,
                phase: PromptPhase::Waiting,
            });
            crate::tray::show_main_window();
            if let Some((lat, lon)) = geo {
                if mobile::background_allowed() {
                    self.start_geocode(location_id, lat, lon);
                }
            }
            return;
        }
    }

    fn resolve_fcm_events(&mut self) -> bool {
        let events = self.fcm.take_events();
        let mut changed = false;
        for event in events {
            match event {
                FcmEvent::Status(status) => {
                    if self.fcm_status != status {
                        self.fcm_status = status;
                        changed = true;
                    }
                }
                FcmEvent::Push(push) => {
                    if self.ingest_push(push) {
                        changed = true;
                    }
                }
            }
        }
        changed
    }

    fn apply_push_outcome(&mut self, outcome: PushRegisterOutcome) {
        if !self
            .accounts
            .get(outcome.index)
            .is_some_and(|account| account.name == outcome.name)
        {
            return;
        }
        if let Some(update) = outcome.session_update {
            let mut next = self.accounts.clone();
            update.apply(&mut next[outcome.index]);
            if let Err(err) = self.queue_save(
                next,
                PendingSave::PushSession {
                    name: outcome.name,
                    approvals: outcome.approvals,
                },
            ) {
                self.show_error_modal(FlowError::new(
                    "Couldn't save refreshed session",
                    save_failure(&err),
                ));
            }
            return;
        }
        self.finish_push_registration(&outcome.name, outcome.approvals);
    }

    fn resolve_push_job(&mut self) -> bool {
        let Some(outcome) = self.push_job.take() else {
            return false;
        };
        if self.pending_save.is_some() || self.modal.is_some() || self.login_busy {
            self.deferred_pushes.push_back(outcome);
        } else {
            self.apply_push_outcome(outcome);
        }
        true
    }

    fn resolve_deferred_push(&mut self) -> bool {
        if self.deferred_pushes.is_empty() {
            return false;
        }
        if self.pending_save.is_some() || self.modal.is_some() || self.login_busy {
            return false;
        }
        let outcome = self
            .deferred_pushes
            .pop_front()
            .expect("deferred push queue checked above");
        self.apply_push_outcome(outcome);
        true
    }

    pub fn shows_countdown(&self) -> bool {
        self.modal.is_none()
            && self.tab == Tab::Accounts
            && self.storage_ready()
            && !self.accounts.is_empty()
    }

    fn refresh_clock_and_expire(&mut self) -> bool {
        #[cfg(test)]
        if self.clock_frozen {
            return false;
        }
        let mut expired = false;
        let next = Clock::now();
        if next != self.clock {
            self.clock = next;
        }
        if self
            .toast
            .as_ref()
            .is_some_and(|toast| self.clock.wall_ms >= toast.until_ms)
        {
            self.toast = None;
            expired = true;
        }
        if self
            .copy_feedback
            .as_ref()
            .is_some_and(|feedback| self.clock.wall_ms >= feedback.until_ms)
        {
            self.copy_feedback = None;
            expired = true;
        }
        expired
    }

    pub fn next_transient_wait(&self) -> Option<Duration> {
        let mut due = None;
        if let Some(toast) = &self.toast {
            due = Some(due.map_or(toast.until_ms, |current: u64| current.min(toast.until_ms)));
        }
        if let Some(feedback) = &self.copy_feedback {
            due = Some(due.map_or(feedback.until_ms, |current: u64| {
                current.min(feedback.until_ms)
            }));
        }
        if let Some(pending) = &self.pending_secret_copy {
            due = Some(due.map_or(pending.deadline_ms, |current: u64| {
                current.min(pending.deadline_ms)
            }));
        }
        due.map(|until| Duration::from_millis(until.saturating_sub(self.clock.wall_ms).max(1)))
    }

    #[cfg(test)]
    pub fn freeze_clock(&mut self, unix: u64) {
        let into = (unix % totp::PERIOD) * 1_000 + 5_000;
        let remaining = (totp::PERIOD * 1_000).saturating_sub(into);
        self.clock = Clock {
            wall_ms: unix * 1_000,
            unix,
            progress: remaining as f32 / (totp::PERIOD * 1_000) as f32,
            secs_left: remaining.div_ceil(1_000),
        };
        self.clock_frozen = true;
    }

    pub fn with_accounts(accounts: Vec<Account>) -> Self {
        let mut state = Self::fresh();
        state.accept_loaded(accounts);
        state.in_memory = true;
        state
    }
}

pub fn save_failure(err: &str) -> String {
    format!(
        "Couldn't save your accounts: {}. No changes were made.",
        err.trim().trim_end_matches('.')
    )
}

fn secret_copy_error(context: &str, reason: &str) -> String {
    let reason = reason.trim();
    if reason.is_empty() {
        format!("The clipboard didn't accept the {context}. Try again.")
    } else {
        format!("The clipboard didn't accept the {context} ({reason}). Try again.")
    }
}

pub fn setup(state: &mut State, waker: Waker) {
    state.update.set_waker(waker.clone());
    state.storage.set_waker(waker.clone());
    state.fcm.attach_waker(waker.clone());
    state.login_job.set_waker(waker.clone());
    state.qr_scan_job.set_waker(waker.clone());
    state.qr_info_job.set_waker(waker.clone());
    state.qr_approve_job.set_waker(waker.clone());
    state.mfa_job.set_waker(waker.clone());
    state.push_job.set_waker(waker.clone());
    state.geocode_job.set_waker(waker);
}

pub fn poll(state: &mut State, _clock: f64, tx: &mut Tx) -> bool {
    let period = state.clock.unix / totp::PERIOD;
    let storage_changed = state.resolve_storage();
    let fcm_changed = state.resolve_fcm_events();
    let transient_expired = state.refresh_clock_and_expire();
    let copy_changed = state.resolve_pending_secret_copy();
    let update_changed = state.update.poll();
    let stage_changed = state.resolve_login_stage();
    let login_changed = state.resolve_login_job();
    let qr_scan_changed = state.resolve_qr_scan_job();
    let qr_info_changed = state.resolve_qr_info_job();
    let qr_approve_changed = state.resolve_qr_approve_job();
    let mfa_changed = state.resolve_mfa_job();
    let push_changed = state.resolve_push_job();
    let deferred_changed = state.resolve_deferred_push();
    let geocode_changed = state.resolve_geocode_job();
    let changed = storage_changed
        || fcm_changed
        || transient_expired
        || copy_changed
        || update_changed
        || stage_changed
        || login_changed
        || qr_scan_changed
        || qr_info_changed
        || qr_approve_changed
        || mfa_changed
        || push_changed
        || deferred_changed
        || geocode_changed;
    if changed || state.clock.unix / totp::PERIOD != period {
        tx.animated();
    }
    #[cfg(test)]
    if state.clock_frozen {
        return changed;
    }
    let countdown = state.shows_countdown();
    if countdown {
        tx.wake_after(Duration::from_millis(100));
        true
    } else {
        if let Some(wait) = state.next_transient_wait() {
            tx.wake_after(wait);
        }
        changed
    }
}

pub fn on_key(state: &mut State, event: &KeyEvent, _tx: &mut Tx) -> bool {
    if state.modal.is_some() || event.mods.alt || event.mods.shift || !event.mods.cmd {
        return false;
    }
    match event.key {
        Key::Command('n') => {
            state.open_manual();
            true
        }
        Key::Command('i') => {
            state.open_import();
            true
        }
        Key::Command('1') => {
            state.pick_tab(0);
            true
        }
        Key::Command('2') => {
            state.pick_tab(1);
            true
        }
        _ => false,
    }
}

pub fn open_riot_account(state: &mut State, tx: &mut Tx) {
    let fallback = format!("Couldn't open your browser. Visit {RIOT_ACCOUNT_URL} manually.");
    let result = tx.open_url_then(RIOT_ACCOUNT_URL, |state: &mut State, result, _| {
        if result.is_err() {
            state.show_toast(
                ToastKind::Error,
                format!("Couldn't open your browser. Visit {RIOT_ACCOUNT_URL} manually."),
            );
        }
    });
    if result.is_err() {
        state.show_toast(ToastKind::Error, fallback);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use std::time::Instant;

    use crate::mobile::SessionUpdate;

    fn account_with_session(name: &str) -> Account {
        let mut account = Account::new(name, "JBSWY3DPEHPK3PXP");
        account.puuid = Some("puuid-1".to_string());
        account.sso = Some(BTreeMap::from([
            ("ssid".to_string(), "session-1".to_string()),
            ("tdid".to_string(), "device-1".to_string()),
        ]));
        account.access_token = Some("old-token".to_string());
        account
    }

    fn push(suuid: &str, attempted_at: i64) -> Push {
        serde_json::from_value(serde_json::json!({
            "puuid": "puuid-1",
            "suuid": suuid,
            "cluster": "usw2",
            "attempted_at": attempted_at,
            "riot_id_game_name": "Player",
            "riot_id_tag_line": "EUW",
            "geolocation_latitude": "19.076",
            "geolocation_longitude": "72.8777",
        }))
        .unwrap()
    }

    fn spin_until(mut done: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !done() {
            assert!(Instant::now() < deadline, "timed out waiting for job");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    #[test]
    fn push_prompts_are_filtered_matched_deduped_and_queued() {
        let mut state = State::with_accounts(vec![account_with_session("Account")]);
        let now = mobile::now_wall_ms() as i64;

        assert!(!state.ingest_push(push("stale", now - 200_000)));
        assert!(state.modal.is_none());

        let mut unknown = push("unknown", now);
        unknown.insert("puuid".to_string(), Value::String("other".to_string()));
        assert!(!state.ingest_push(unknown));
        assert!(state.modal.is_none());

        assert!(state.ingest_push(push("first", now)));
        match &state.modal {
            Some(Modal::MfaPrompt {
                suuid,
                who,
                location,
                geo,
                phase,
                ..
            }) => {
                assert_eq!(suuid, "first");
                assert_eq!(who, "Player#EUW");
                assert_eq!(location, "Looking up…");
                assert_eq!(geo, &Some(("19.076".to_string(), "72.8777".to_string())));
                assert_eq!(phase, &PromptPhase::Waiting);
            }
            other => panic!("expected mfa prompt, got {other:?}"),
        }

        assert!(!state.ingest_push(push("first", now)));
        assert!(state.ingest_push(push("second", now)));
        assert!(matches!(
            &state.modal,
            Some(Modal::MfaPrompt { suuid, .. }) if suuid == "first"
        ));
        assert_eq!(state.pending_pushes.len(), 1);

        state.close_modal();
        match &state.modal {
            Some(Modal::MfaPrompt { suuid, phase, .. }) => {
                assert_eq!(suuid, "second");
                assert_eq!(phase, &PromptPhase::Waiting);
            }
            other => panic!("expected queued mfa prompt, got {other:?}"),
        }
        assert!(state.ingest_push(push("third", now)));
        state.pending_pushes[0].insert("attempted_at".to_string(), Value::from(now - 200_000));
        state.close_modal();
        assert!(state.modal.is_none());
    }

    fn login_success() -> LoginOutcome {
        LoginOutcome::Success {
            account: account_with_session("Player#EUW"),
            name: "Player#EUW".to_string(),
            warn: None,
            approvals: Ok(()),
        }
    }

    #[test]
    fn login_cannot_be_dismissed_once_riot_is_turning_on_2fa() {
        let mut state = State::with_accounts(Vec::new());
        let progress = LoginProgress::new(Arc::default());
        state.show_login(progress.clone());
        assert!(progress.advance(LoginStage::Linking));

        state.close_modal();
        assert!(matches!(state.modal, Some(Modal::Login { .. })));

        state.login_job.request((), |_| login_success());
        spin_until(|| state.resolve_login_job());
        assert!(!state.login_busy);
        assert_eq!(state.accounts.len(), 1);
        assert_eq!(state.accounts[0].puuid.as_deref(), Some("puuid-1"));
        assert_eq!(
            state.modal,
            Some(Modal::Linked {
                name: "Player#EUW".to_string(),
                approvals: Ok(()),
                short_session: true,
                warn: None,
            })
        );
    }

    #[test]
    fn cancelling_login_stops_it_before_2fa_is_turned_on() {
        let mut state = State::with_accounts(Vec::new());
        let progress = LoginProgress::new(Arc::default());
        state.show_login(progress.clone());
        state.close_modal();
        assert!(!state.login_busy);
        assert!(state.modal.is_none());

        state.show_login(LoginProgress::new(Arc::default()));
        assert!(!progress.advance(LoginStage::Linking));
    }

    #[test]
    fn a_login_that_cannot_be_saved_shows_its_secret() {
        let mut state = State::with_accounts(Vec::new());
        state.show_login(LoginProgress::new(Arc::default()));
        state.fail_save(
            &PendingSave::Login {
                name: "Player#EUW".to_string(),
                seed: "JBSWY3DPEHPK3PXP".to_string(),
                warn: None,
                approvals: Ok(()),
                short_session: false,
            },
            "disk full",
        );
        assert!(!state.login_busy);
        match &state.modal {
            Some(Modal::Error {
                details,
                show_details,
                ..
            }) => {
                assert!(show_details);
                assert!(details.as_deref().unwrap().contains("JBSWY3DPEHPK3PXP"));
            }
            other => panic!("expected the secret to be shown, got {other:?}"),
        }
    }

    #[test]
    fn qr_scan_only_asks_which_account_when_there_is_a_choice() {
        let decoded = || QrScanOutcome::Decoded {
            suuid: "suuid".to_string(),
            cluster: "usw2".to_string(),
        };
        let mut state = State::with_accounts(vec![
            account_with_session("Linked"),
            Account::new("Codes only", "JBSWY3DPEHPK3PXQ"),
        ]);
        state.qr_scan_job.request((), move |_| decoded());
        spin_until(|| state.resolve_qr_scan_job());
        assert!(!matches!(state.modal, Some(Modal::QrPick { .. })));

        let mut state = State::with_accounts(vec![
            account_with_session("First"),
            account_with_session("Second"),
        ]);
        state.qr_scan_job.request((), move |_| decoded());
        spin_until(|| state.resolve_qr_scan_job());
        assert!(matches!(
            &state.modal,
            Some(Modal::QrPick { usable, .. }) if usable == &[0, 1]
        ));
    }

    #[test]
    fn qr_info_session_refresh_is_persisted_before_confirmation() {
        let mut state = State::with_accounts(vec![account_with_session("Player#EUW")]);
        state.tab = Tab::Android;
        state.qr_busy = true;
        state.modal = Some(Modal::Working {
            title: "Sign in with QR".to_string(),
            message: "Loading sign-in request for Player#EUW…".to_string(),
        });
        let rotated = BTreeMap::from([
            ("ssid".to_string(), "session-2".to_string()),
            ("tdid".to_string(), "device-2".to_string()),
        ]);
        let update = SessionUpdate {
            sso: rotated.clone(),
            access_token: "new-token".to_string(),
        };
        let data = QrInfoData {
            account_index: 0,
            name: "Player#EUW".to_string(),
            suuid: "suuid-1".to_string(),
            cluster: "usw2".to_string(),
            token: "new-token".to_string(),
            geo: None,
            time: Some("12:00:00".to_string()),
        };
        state.qr_info_job.request((), move |_| QrInfoOutcome {
            account_index: 0,
            session_update: Some(update),
            result: Ok(data),
        });
        spin_until(|| state.resolve_qr_info_job());

        assert!(!state.qr_busy);
        assert_eq!(state.accounts[0].sso.as_ref(), Some(&rotated));
        assert_eq!(state.accounts[0].access_token.as_deref(), Some("new-token"));
        match &state.modal {
            Some(Modal::QrConfirm {
                name,
                suuid,
                cluster,
                token,
                location,
                time,
                busy,
                ..
            }) => {
                assert_eq!(name, "Player#EUW");
                assert_eq!(suuid, "suuid-1");
                assert_eq!(cluster, "usw2");
                assert_eq!(token, "new-token");
                assert_eq!(location, "Unknown");
                assert_eq!(time.as_deref(), Some("12:00:00"));
                assert!(!busy);
            }
            other => panic!("expected qr confirm dialog, got {other:?}"),
        }
    }

    #[test]
    fn qr_info_error_still_persists_rotated_session() {
        let mut state = State::with_accounts(vec![account_with_session("Player#EUW")]);
        state.qr_busy = true;
        state.modal = Some(Modal::Working {
            title: "Sign in with QR".to_string(),
            message: "Loading…".to_string(),
        });
        let rotated = BTreeMap::from([("ssid".to_string(), "session-3".to_string())]);
        let update = SessionUpdate {
            sso: rotated.clone(),
            access_token: "rotated-token".to_string(),
        };
        state.qr_info_job.request((), move |_| QrInfoOutcome {
            account_index: 0,
            session_update: Some(update),
            result: Err(FlowError::with_details(
                "Could not load the sign-in request",
                "HTTP 500",
                "body",
            )),
        });
        spin_until(|| state.resolve_qr_info_job());

        assert!(!state.qr_busy);
        assert_eq!(state.accounts[0].sso.as_ref(), Some(&rotated));
        match &state.modal {
            Some(Modal::Error { title, message, .. }) => {
                assert_eq!(title, "Could not load the sign-in request");
                assert_eq!(message, "HTTP 500");
            }
            other => panic!("expected error dialog, got {other:?}"),
        }
    }

    #[test]
    fn mfa_response_handles_expiry_approval_and_queue() {
        let mut state = State::with_accounts(vec![account_with_session("Account")]);
        let now = mobile::now_wall_ms() as i64;
        let answer = |state: &mut State, outcome: fn() -> MfaResponseOutcome| {
            if let Some(Modal::MfaPrompt { phase, .. }) = &mut state.modal {
                *phase = PromptPhase::Answering { approve: true };
            }
            state.mfa_job.request((), move |_| outcome());
            spin_until(|| state.resolve_mfa_job());
        };
        assert!(state.ingest_push(push("first", now)));
        assert!(state.ingest_push(push("second", now)));

        answer(&mut state, || {
            MfaResponseOutcome::Failed("Riot couldn't be reached".to_string())
        });
        assert!(matches!(
            &state.modal,
            Some(Modal::MfaPrompt { suuid, phase: PromptPhase::Failed(_), .. }) if suuid == "first"
        ));

        answer(&mut state, || MfaResponseOutcome::Expired);
        assert!(matches!(
            &state.modal,
            Some(Modal::MfaPrompt {
                phase: PromptPhase::Expired,
                ..
            })
        ));

        state.close_modal();
        answer(&mut state, || MfaResponseOutcome::Answered {
            approved: true,
        });
        assert!(state.modal.is_none());
        assert_eq!(
            state.toast.as_ref().map(|toast| toast.text.as_str()),
            Some("Sign-in allowed")
        );
    }

    #[test]
    fn qr_approve_outcome_confirms_or_shows_error() {
        let mut state = State::with_accounts(vec![account_with_session("Account")]);
        state.modal = Some(Modal::QrConfirm {
            account_index: 0,
            name: "Account".to_string(),
            suuid: "suuid".to_string(),
            cluster: "cluster".to_string(),
            token: "token".to_string(),
            location: "Unknown".to_string(),
            geo: None,
            location_id: 1,
            time: None,
            busy: true,
        });
        state.qr_approve_job.request((), |_| QrApproveOutcome {
            name: "Account".to_string(),
            result: Ok(()),
        });
        spin_until(|| state.resolve_qr_approve_job());
        assert!(state.modal.is_none());
        assert_eq!(
            state.toast.as_ref().map(|toast| toast.text.as_str()),
            Some("Signed in as Account")
        );

        state.modal = Some(Modal::QrConfirm {
            account_index: 0,
            name: "Account".to_string(),
            suuid: "suuid".to_string(),
            cluster: "cluster".to_string(),
            token: "token".to_string(),
            location: "Unknown".to_string(),
            geo: None,
            location_id: 2,
            time: None,
            busy: true,
        });
        state.qr_approve_job.request((), |_| QrApproveOutcome {
            name: "Account".to_string(),
            result: Err(FlowError::with_details(
                "Sign-in failed",
                "HTTP 500",
                "body",
            )),
        });
        spin_until(|| state.resolve_qr_approve_job());
        assert!(matches!(
            &state.modal,
            Some(Modal::Error { title, .. }) if title == "Sign-in failed"
        ));
    }

    #[test]
    fn push_registration_session_update_is_saved_and_reported() {
        let mut state = State::with_accounts(vec![account_with_session("Imported")]);
        let rotated = BTreeMap::from([("ssid".to_string(), "session-2".to_string())]);
        let update = SessionUpdate {
            sso: rotated.clone(),
            access_token: "minted-token".to_string(),
        };
        state.push_job.request((), move |_| PushRegisterOutcome {
            index: 0,
            name: "Imported".to_string(),
            session_update: Some(update),
            approvals: Ok(()),
        });
        spin_until(|| state.resolve_push_job());

        assert_eq!(state.accounts[0].sso.as_ref(), Some(&rotated));
        assert_eq!(
            state.accounts[0].access_token.as_deref(),
            Some("minted-token")
        );
        assert!(state.modal.is_none());
        assert_eq!(
            state.toast.as_ref().map(|toast| toast.text.as_str()),
            Some("Sign-in approvals are on for Imported")
        );
    }
}
