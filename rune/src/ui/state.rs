use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rune::{CopyError, Key, KeyEvent, Latest, SecretCopy, SecretState, TextEdit, Tx, Waker};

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
    Mobile,
}

impl Tab {
    pub fn index(self) -> usize {
        match self {
            Tab::Accounts => 0,
            Tab::Mobile => 1,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Modal {
    AddManual,
    Import,
    ViewSecret { index: usize },
    Share { index: usize, code: String },
    ConfirmRemove { index: usize, error: Option<String> },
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
    Import(String),
    Remove(String),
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
        state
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

    fn complete_save(&mut self, pending: PendingSave) {
        self.close_modal();
        let message = match pending {
            PendingSave::AddManual(name) => format!("Added {name}"),
            PendingSave::Import(name) => format!("Imported {name}"),
            PendingSave::Remove(name) => format!("Removed {name}"),
        };
        self.show_toast(ToastKind::Success, message);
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
            PendingSave::Import(_) => {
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
        self.tab = if index == 0 {
            Tab::Accounts
        } else {
            Tab::Mobile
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
        self.close_modal();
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
        self.close_modal();
        self.clear_import_errors();
        self.manual_name = TextEdit::default();
        self.manual_secret = TextEdit::default();
        self.import_code = TextEdit::new("");
        self.import_code.focused = true;
        self.modal = Some(Modal::Import);
    }

    pub fn close_modal(&mut self) {
        if self.pending_save.is_some() {
            return;
        }
        self.modal = None;
        self.manual_name = TextEdit::default();
        self.manual_secret = TextEdit::default();
        self.import_code = TextEdit::default();
        self.clear_manual_errors();
        self.clear_import_errors();
        self.secret_copy_error = None;
        self.share_copy_error = None;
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
        let mut next = self.accounts.clone();
        next.push(account);
        if let Err(err) = self.queue_save(next, PendingSave::Import(imported)) {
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
                tx.copy_then(code, move |state: &mut State, result, _tx| {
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
    state.storage.set_waker(waker);
}

pub fn poll(state: &mut State, _clock: f64, tx: &mut Tx) -> bool {
    let storage_changed = state.resolve_storage();
    let transient_expired = state.refresh_clock_and_expire();
    let copy_changed = state.resolve_pending_secret_copy();
    let update_changed = state.update.poll();
    #[cfg(test)]
    if state.clock_frozen {
        return storage_changed || copy_changed || update_changed;
    }
    let countdown = state.shows_countdown();
    if countdown {
        tx.wake_after(Duration::from_millis(100));
        true
    } else {
        if let Some(wait) = state.next_transient_wait() {
            tx.wake_after(wait);
        }
        storage_changed || transient_expired || copy_changed || update_changed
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
