use std::collections::BTreeMap;
#[cfg(target_os = "linux")]
use std::ffi::OsString;
#[cfg(target_os = "linux")]
use std::fs;
#[cfg(target_os = "linux")]
use std::path::PathBuf;
#[cfg(target_os = "linux")]
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;
#[cfg(target_os = "linux")]
use std::time::Instant;

use rune::clipboard::MemoryClipboard;
use rune::{CopyError, ElementInfo, Env, Key, KeyEvent, Mods, Runtime, Tx};
#[cfg(target_os = "linux")]
use tempfile::TempDir;

use crate::fcm::FcmStatus;
use crate::login::LoginProgress;
use crate::mobile::{self, FlowAction};
use crate::totp;
use crate::vault::{self, Account};

use super::state::{poll, Clock, Modal, PromptPhase, State, Tab, ToastKind};
use super::style::{group_seed, RIOT_ACCOUNT_URL};
use super::update::RELEASES_URL;

const WINDOW: (f32, f32) = crate::WINDOW_SIZE;
const DT: f64 = 1.0 / 60.0;
#[cfg(target_os = "linux")]
const DEMO_SEED: &str = "OJUW65BSMZQS2ZDFNVXS2MBQGE";
#[cfg(target_os = "linux")]
const DEMO_SEED_2: &str = "OJUW65BSMZQS2ZDFNVXS2MBQGI";
#[cfg(target_os = "linux")]
const DEMO_SEED_3: &str = "OJUW65BSMZQS2ZDFNVXS2MBQGM";
const VECTOR_SEED: &str = "JBSWY3DPEHPK3PXP";
const VECTOR_TIME: u64 = 1_700_000_000;
const VECTOR_CODE: &str = "049486";

#[cfg(target_os = "linux")]
static ENV_LOCK: Mutex<()> = Mutex::new(());

#[cfg(target_os = "linux")]
struct Sandbox {
    _dir: TempDir,
    _guard: MutexGuard<'static, ()>,
    previous: Option<OsString>,
}

#[cfg(target_os = "linux")]
impl Sandbox {
    fn new() -> Self {
        let guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = tempfile::tempdir().expect("temp config dir");
        let previous = std::env::var_os("XDG_CONFIG_HOME");
        std::env::set_var("XDG_CONFIG_HOME", dir.path());
        crate::vault::clear_test_credentials();
        Self {
            _dir: dir,
            _guard: guard,
            previous,
        }
    }

    fn app_dir(&self) -> PathBuf {
        self._dir.path().join("Riot2FA-Rune")
    }

    fn vault_path(&self) -> PathBuf {
        self.app_dir().join("accounts.json")
    }
}

#[cfg(target_os = "linux")]
impl Drop for Sandbox {
    fn drop(&mut self) {
        match &self.previous {
            Some(value) => std::env::set_var("XDG_CONFIG_HOME", value),
            None => std::env::remove_var("XDG_CONFIG_HOME"),
        }
    }
}

fn account(name: &str, seed: &str) -> Account {
    Account::new(name, seed)
}

fn demo_state() -> State {
    let mut state = State::with_accounts(vec![
        account("Demo Account", VECTOR_SEED),
        account("Smurf Account", "OJUW65BSMZQS2ZDFNVXS2MBQGE"),
        account("Alt Account", "OJUW65BSMZQS2ZDFNVXS2MBQGI"),
    ]);
    state.freeze_clock(VECTOR_TIME);
    state
}

fn runtime(state: State) -> Runtime<State> {
    runtime_sized(state, WINDOW)
}

fn runtime_sized(state: State, size: (f32, f32)) -> Runtime<State> {
    let mut rt = crate::app_with_state(state).headless_runtime(size, Env::new(true, 1.0));
    rt.frame(0.0);
    rt
}

fn runtime_with_board(state: State) -> (Runtime<State>, MemoryClipboard) {
    let board = rune::clipboard::memory();
    let mut rt = crate::app_with_state(state).headless_runtime(WINDOW, Env::new(true, 1.0));
    rt.use_clipboard(&board);
    rt.frame(0.0);
    (rt, board)
}

fn clipboard_text(board: &MemoryClipboard) -> Option<String> {
    board.text().map(|text| text.to_string())
}

#[cfg(target_os = "linux")]
fn input_is_secure(rt: &Runtime<State>, key: &str) -> bool {
    let elements = rt.elements();
    let Some(container) = elements.iter().find(|e| e.key.as_deref() == Some(key)) else {
        return false;
    };
    let prefix = format!("{}/", container.path);
    elements.iter().any(|e| {
        e.path.starts_with(&prefix) && e.role == "textbox" && rt.element_is_secure(&e.path)
    })
}

fn frames(rt: &mut Runtime<State>, count: usize) {
    for _ in 0..count {
        rt.frame(DT);
    }
}

#[cfg(target_os = "linux")]
fn wait_for(rt: &mut Runtime<State>, mut done: impl FnMut(&State) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        rt.frame(DT);
        if done(&rt.state) {
            frames(rt, 2);
            return;
        }
        assert!(Instant::now() < deadline, "timed out waiting for state");
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[cfg(target_os = "linux")]
fn wait_for_load(rt: &mut Runtime<State>) {
    wait_for(rt, |state| !state.is_loading());
}

fn click(rt: &mut Runtime<State>, key: &str) {
    rt.click(key);
    frames(rt, 3);
}

#[cfg(target_os = "linux")]
fn paste(rt: &mut Runtime<State>, text: &str) {
    rt.paste(text);
    frames(rt, 3);
}

fn press(rt: &mut Runtime<State>, key: Key, mods: Mods) {
    rt.key(KeyEvent { key, mods });
    frames(rt, 3);
}

fn find_el<S: 'static>(rt: &Runtime<S>, key: &str) -> ElementInfo {
    rt.elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("missing element keyed {key:?}"))
}

fn text_of<S: 'static>(rt: &Runtime<S>, key: &str) -> String {
    find_el(rt, key).text.unwrap_or_default()
}

fn all_text<S: 'static>(rt: &Runtime<S>) -> String {
    rt.elements()
        .into_iter()
        .filter_map(|e| e.text.or(e.label).or(e.accessible_name))
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn masked_codes_reveal_copy_and_feedback() {
    let state = demo_state();
    let (mut rt, board) = runtime_with_board(state);

    assert_eq!(text_of(&rt, "row-code-0"), "••• •••");
    assert_eq!(text_of(&rt, "codes-timer"), "5s");
    assert_eq!(find_el(&rt, "row-code-0").text.as_deref(), Some("••• •••"));
    let texts = all_text(&rt);
    assert!(
        !texts.contains(VECTOR_SEED),
        "raw seed never appears in the list"
    );

    click(&mut rt, "row-reveal-0");
    assert_eq!(text_of(&rt, "row-code-0"), "049 486");
    assert!(rt.state.revealed[0]);

    click(&mut rt, "row-copy-0");
    assert_eq!(clipboard_text(&board).as_deref(), Some(VECTOR_CODE));
    assert!(
        rt.take_copy_request().is_none(),
        "the runtime's clipboard backend consumed the async copy"
    );
    assert_eq!(
        rt.state.toast.as_ref().map(|t| t.text.as_str()),
        Some("Copied code for Demo Account")
    );
    assert!(rt.state.copied_feedback(VECTOR_SEED));
    assert!(
        find_el(&rt, "row-copy-0")
            .accessible_name
            .as_deref()
            .is_some_and(|name| name.contains("Code copied")),
        "copy button exposes its feedback state"
    );

    click(&mut rt, "row-reveal-0");
    assert_eq!(text_of(&rt, "row-code-0"), "••• •••");
    assert!(!rt.state.revealed[0]);
}

#[cfg(target_os = "linux")]
#[test]
fn synthetic_scenes_never_read_or_write_the_vault() {
    let sandbox = Sandbox::new();
    fs::create_dir_all(sandbox.app_dir()).unwrap();
    let sentinel = br#"[{"name":"Real Vault Sentinel","seed":"JBSWY3DPEHPK3PXP"}]"#;
    fs::write(sandbox.vault_path(), sentinel).unwrap();
    let before = fs::read(sandbox.vault_path()).unwrap();

    let headless_spec = crate::app_spec(true);
    let desktop_spec = crate::app_spec(false);
    assert!(!headless_spec.scenes.is_empty());
    assert!(headless_spec
        .scenes
        .iter()
        .any(|(name, _)| *name == "default"));
    assert!(
        desktop_spec.scenes.is_empty(),
        "desktop launches expose no demo scenes"
    );
    let headless_init = (headless_spec.init)();
    assert!(headless_init.accounts.is_empty() && headless_init.load_error.is_none());
    let desktop_init = (desktop_spec.init)();
    assert!(desktop_init.accounts.is_empty() && desktop_init.load_error.is_none());
    assert_eq!(fs::read(sandbox.vault_path()).unwrap(), before);

    let mut rt =
        rune::App::new(crate::app_spec(true)).headless_runtime(WINDOW, Env::new(true, 1.0));
    rt.frame(0.0);
    assert!(rt.state.accounts.is_empty());
    assert!(rt.state.load_error.is_none());
    assert!(
        !all_text(&rt).contains("Real Vault Sentinel"),
        "headless startup must not show the saved vault"
    );
    click(&mut rt, "open-manual");
    click(&mut rt, "manual-name-input");
    paste(&mut rt, "Headless Only");
    click(&mut rt, "manual-secret-input");
    paste(&mut rt, DEMO_SEED_3);
    click(&mut rt, "manual-submit");
    assert_eq!(rt.state.accounts.len(), 1);
    assert_eq!(rt.state.accounts[0].name, "Headless Only");
    click(&mut rt, "account-menu-0");
    click(&mut rt, "row-action-remove");
    click(&mut rt, "remove-submit");
    assert!(rt.state.accounts.is_empty());
    assert_eq!(fs::read(sandbox.vault_path()).unwrap(), before);

    let mut rt = runtime(demo_state());
    click(&mut rt, "account-menu-0");
    click(&mut rt, "row-action-remove");
    assert!(matches!(rt.state.modal, Some(Modal::ConfirmRemove { .. })));
    click(&mut rt, "remove-submit");
    assert_eq!(rt.state.accounts.len(), 2);
    assert_eq!(rt.state.accounts[0].name, "Smurf Account");
    assert_eq!(
        rt.state.toast.as_ref().map(|t| t.text.as_str()),
        Some("Removed Demo Account")
    );
    assert_eq!(fs::read(sandbox.vault_path()).unwrap(), before);

    click(&mut rt, "open-manual");
    click(&mut rt, "manual-name-input");
    paste(&mut rt, "Scene Only");
    click(&mut rt, "manual-secret-input");
    paste(&mut rt, DEMO_SEED_3);
    click(&mut rt, "manual-submit");
    assert_eq!(rt.state.accounts.len(), 3);
    assert_eq!(rt.state.accounts[2].name, "Scene Only");
    assert_eq!(fs::read(sandbox.vault_path()).unwrap(), before);

    let mut broken = State::with_accounts(Vec::new());
    broken.load_error = Some("synthetic load failure".to_string());
    let mut rt = runtime(broken);
    click(&mut rt, "retry-load");
    assert!(rt.state.load_error.is_some());
    assert!(rt.state.accounts.is_empty());
    assert_eq!(
        rt.state.toast.as_ref().map(|t| t.text.as_str()),
        Some("Synthetic scene: your vault was not accessed. Nothing was changed.")
    );
    assert_eq!(fs::read(sandbox.vault_path()).unwrap(), before);
    assert_eq!(
        vault::load().unwrap(),
        vec![account("Real Vault Sentinel", VECTOR_SEED)]
    );
}

#[test]
fn empty_and_android_views_do_not_redraw_without_feedback() {
    let mut tx = Tx::default();
    let mut empty = State::with_accounts(Vec::new());
    assert!(!poll(&mut empty, 0.0, &mut tx));
    assert!(tx.wakes.is_empty(), "empty view must not schedule a wake");

    let mut tx = Tx::default();
    let mut android = demo_state();
    android.clock_frozen = false;
    android.tab = Tab::Android;
    android.fcm_status = FcmStatus::Ready;
    assert!(!poll(&mut android, 0.0, &mut tx));
    assert!(tx.wakes.is_empty(), "Android view must not schedule a wake");

    let mut tx = Tx::default();
    let mut live = demo_state();
    live.clock_frozen = false;
    assert!(poll(&mut live, 0.0, &mut tx));
    assert_eq!(tx.wakes, vec![Duration::from_millis(100)]);

    live.modal = Some(Modal::AddManual);
    let mut tx = Tx::default();
    assert!(!poll(&mut live, 0.0, &mut tx));
    assert!(tx.wakes.is_empty());

    let mut tx = Tx::default();
    let mut toast = State::with_accounts(Vec::new());
    toast.show_toast(ToastKind::Success, "Copied code");
    assert!(
        !poll(&mut toast, 0.0, &mut tx),
        "showing a toast is not an expiry"
    );
    assert_eq!(tx.wakes.len(), 1);
    assert!(tx.wakes[0] > Duration::ZERO && tx.wakes[0] <= Duration::from_millis(2_600));
    toast.toast.as_mut().unwrap().until_ms = toast.clock.wall_ms.saturating_sub(1);
    let mut tx = Tx::default();
    assert!(poll(&mut toast, 0.0, &mut tx), "expiry repaints once");
    assert!(toast.toast.is_none());
    assert!(tx.wakes.is_empty(), "nothing left to wake for after expiry");

    let mut rt = runtime(State::with_accounts(Vec::new()));
    assert!(!rt.frame(0.0), "empty view has nothing to animate");
    assert!(!rt.frame(1.0), "empty view stays parked");

    let mut android = demo_state();
    android.tab = Tab::Android;
    android.fcm_status = FcmStatus::Ready;
    let mut rt = runtime(android);
    assert!(!rt.frame(0.0), "Android view is static without a toast");
    assert!(!rt.frame(1.0), "Android view stays parked");

    let mut rt = runtime(State::with_accounts(Vec::new()));
    rt.update(|s, _| {
        s.show_toast(ToastKind::Success, "Expiring");
        if let Some(toast) = s.toast.as_mut() {
            toast.until_ms = s.clock.wall_ms.saturating_sub(1);
        }
    });
    rt.frame(0.0);
    assert!(rt.state.toast.is_none());
    assert!(!rt.frame(0.0), "nothing remains after the toast expires");
}

#[cfg(target_os = "linux")]
#[test]
fn manual_add_validates_with_keyboard_and_persists_to_isolated_vault() {
    let sandbox = Sandbox::new();
    let mut rt = runtime(State::load());
    wait_for_load(&mut rt);
    assert!(rt.state.storage_ready());

    press(&mut rt, Key::Command('n'), Mods::CMD);
    assert_eq!(rt.state.modal, Some(Modal::AddManual));
    assert!(
        rt.state.manual_name.focused,
        "name field receives initial focus"
    );
    assert!(!rt.state.manual_secret.focused);

    click(&mut rt, "manual-submit");
    assert_eq!(
        rt.state.manual_name_error.as_deref(),
        Some("Enter an account name.")
    );
    assert_eq!(
        rt.state.manual_secret_error.as_deref(),
        Some("Enter a Base32 secret or otpauth:// link.")
    );
    assert!(rt.state.accounts.is_empty());
    assert!(!sandbox.vault_path().exists());

    click(&mut rt, "manual-name-input");
    paste(&mut rt, "Keyboard Alt");
    assert_eq!(rt.state.manual_name.text, "Keyboard Alt");
    assert!(rt.state.manual_name_error.is_none());
    press(&mut rt, Key::Tab, Mods::NONE);
    assert!(
        rt.state.manual_secret.focused,
        "Tab moves to the secret field"
    );
    assert!(!rt.state.manual_name.focused);
    let otpauth = "otpauth://totp/Keyboard?secret=OJUW65BSMZQS2ZDFNVXS2MBQGE&algorithm=SHA256&digits=6&period=30";
    paste(&mut rt, otpauth);
    assert!(rt.state.manual_secret.text.starts_with("otpauth://totp/"));
    assert!(
        !all_text(&rt).contains("OJUW65BSMZQS2ZDFNVXS2MBQGE"),
        "secure field must not expose the typed secret"
    );
    press(&mut rt, Key::Enter, Mods::NONE);
    wait_for(&mut rt, |state| state.modal.is_none());

    assert_eq!(rt.state.modal, None);
    assert_eq!(rt.state.accounts.len(), 1);
    assert_eq!(rt.state.accounts[0].name, "Keyboard Alt");
    assert_eq!(rt.state.accounts[0].seed, DEMO_SEED);
    assert_eq!(vault::load().unwrap(), rt.state.accounts);
    assert!(sandbox.vault_path().exists());
    assert_eq!(
        rt.state.toast.as_ref().map(|t| t.text.as_str()),
        Some("Added Keyboard Alt")
    );
    assert_eq!(text_of(&rt, "row-code-0"), "••• •••");

    press(&mut rt, Key::Command('n'), Mods::CMD);
    paste(&mut rt, "Duplicate Attempt");
    press(&mut rt, Key::Tab, Mods::NONE);
    paste(&mut rt, "ojuw65bsmzqs2zdfnvxs2mbqge");
    press(&mut rt, Key::Enter, Mods::NONE);
    assert_eq!(rt.state.modal, Some(Modal::AddManual));
    assert_eq!(
        rt.state.manual_secret_error.as_deref(),
        Some("This secret is already in your list.")
    );
    assert_eq!(rt.state.accounts.len(), 1);
    press(&mut rt, Key::Escape, Mods::NONE);
    assert_eq!(rt.state.modal, None);
    assert_eq!(rt.state.accounts.len(), 1);
    assert_eq!(vault::load().unwrap().len(), 1);
}

#[cfg(target_os = "linux")]
#[test]
fn share_copy_and_import_round_trip_through_dialogs() {
    let _sandbox = Sandbox::new();
    let original = account("Demo Account", VECTOR_SEED);
    let incoming = account("Imported Alt", DEMO_SEED_2);
    vault::save(std::slice::from_ref(&original)).unwrap();
    let (mut rt, board) = runtime_with_board(State::load());
    wait_for_load(&mut rt);
    assert_eq!(rt.state.accounts, vec![original.clone()]);

    click(&mut rt, "account-menu-0");
    click(&mut rt, "row-action-share");
    let expected_code = vault::export(&original);
    match rt.state.modal.as_ref() {
        Some(Modal::Share { index, code }) => {
            assert_eq!(*index, 0);
            assert_eq!(code, &expected_code);
        }
        other => panic!("expected share dialog, got {other:?}"),
    }
    assert!(rt.find("share-warning").is_some());
    let texts = all_text(&rt);
    assert!(texts.contains("Keep this share code secret"));
    assert!(texts.contains("Anyone with this code can generate this account's 2FA codes."));
    assert!(
        texts.contains(&expected_code),
        "share code is visible in the dialog"
    );

    click(&mut rt, "share-copy");
    assert_eq!(
        clipboard_text(&board).as_deref(),
        Some(expected_code.as_str())
    );
    assert!(
        rt.take_copy_request().is_none(),
        "share copy goes through the clipboard backend"
    );
    assert_eq!(rt.state.modal, None);
    assert_eq!(
        rt.state.toast.as_ref().map(|t| t.text.as_str()),
        Some("Share code copied — clipboard clears in 30 s")
    );

    press(&mut rt, Key::Command('i'), Mods::CMD);
    assert_eq!(rt.state.modal, Some(Modal::Import));
    assert!(
        rt.state.import_code.focused,
        "share code input receives focus"
    );
    paste(&mut rt, "not-a-share-code");
    assert!(input_is_secure(&rt, "import-code-input"));
    assert!(
        !all_text(&rt).contains("not-a-share-code"),
        "secure import field must not reflect its text"
    );
    click(&mut rt, "import-submit");
    assert_eq!(
        rt.state.import_error.as_deref(),
        Some("That doesn't look like a Riot 2FA share code.")
    );
    assert_eq!(rt.state.modal, Some(Modal::Import));
    assert_eq!(rt.state.accounts.len(), 1);
    assert!(rt.state.import_save_error.is_none());

    press(&mut rt, Key::Escape, Mods::NONE);
    assert_eq!(rt.state.modal, None);
    click(&mut rt, "open-import");
    let valid_code = vault::export(&incoming);
    paste(&mut rt, &valid_code);
    assert_eq!(rt.state.import_code.text, valid_code);
    assert!(input_is_secure(&rt, "import-code-input"));
    let reflected = all_text(&rt);
    assert!(
        !reflected.contains(&valid_code),
        "pasted share code must stay hidden in reflected UI"
    );
    assert!(
        !reflected.contains(DEMO_SEED_2),
        "underlying secret must not appear in reflected UI"
    );
    press(&mut rt, Key::Enter, Mods::NONE);
    wait_for(&mut rt, |state| state.modal.is_none());
    assert_eq!(rt.state.modal, None);
    assert_eq!(rt.state.accounts.len(), 2);
    assert_eq!(rt.state.accounts[1], incoming);
    assert_eq!(vault::load().unwrap(), rt.state.accounts);
    assert_eq!(
        rt.state.toast.as_ref().map(|t| t.text.as_str()),
        Some("Imported Imported Alt")
    );
}

#[cfg(target_os = "linux")]
#[test]
fn removal_requires_confirmation_and_rolls_back_failed_saves() {
    let sandbox = Sandbox::new();
    let first = account("Demo Account", VECTOR_SEED);
    let second = account("Smurf Account", DEMO_SEED);
    vault::save(&[first.clone(), second.clone()]).unwrap();
    let mut rt = runtime(State::load());
    wait_for_load(&mut rt);

    click(&mut rt, "account-menu-0");
    click(&mut rt, "row-action-remove");
    assert!(matches!(rt.state.modal, Some(Modal::ConfirmRemove { .. })));
    assert_eq!(rt.state.accounts.len(), 2);
    assert_eq!(vault::load().unwrap().len(), 2);
    let texts = all_text(&rt);
    assert!(texts.contains("Remove account?"));
    assert!(texts.contains("This cannot be undone"));
    assert!(texts.contains("Demo Account"));

    click(&mut rt, "remove-cancel");
    assert_eq!(rt.state.modal, None);
    assert_eq!(rt.state.accounts.len(), 2);

    fs::remove_file(sandbox.vault_path()).unwrap();
    fs::remove_dir(sandbox.app_dir()).unwrap();
    fs::write(sandbox.app_dir(), b"blocked").unwrap();

    click(&mut rt, "account-menu-0");
    click(&mut rt, "row-action-remove");
    click(&mut rt, "remove-submit");
    wait_for(&mut rt, |state| {
        matches!(
            state.modal,
            Some(Modal::ConfirmRemove { error: Some(_), .. })
        )
    });
    assert_eq!(
        rt.state.accounts.len(),
        2,
        "failed save must roll back the removal"
    );
    match rt.state.modal.as_ref() {
        Some(Modal::ConfirmRemove {
            error: Some(error), ..
        }) => {
            assert!(error.contains("Couldn't save your accounts"));
            assert!(error.contains("No changes were made."));
        }
        other => panic!("expected remove dialog with save error, got {other:?}"),
    }
    assert!(rt.find("remove-save-error").is_some());
    assert_eq!(fs::read(sandbox.app_dir()).unwrap(), b"blocked");

    fs::remove_file(sandbox.app_dir()).unwrap();
    vault::save(&[first, second]).unwrap();
    click(&mut rt, "remove-submit");
    wait_for(&mut rt, |state| state.modal.is_none());
    assert_eq!(rt.state.modal, None);
    assert_eq!(rt.state.accounts, vec![account("Smurf Account", DEMO_SEED)]);
    assert_eq!(vault::load().unwrap(), rt.state.accounts);
    assert_eq!(
        rt.state.toast.as_ref().map(|t| t.text.as_str()),
        Some("Removed Demo Account")
    );
}

#[cfg(target_os = "linux")]
#[test]
fn add_and_import_roll_back_when_save_fails() {
    let sandbox = Sandbox::new();
    let original = account("Original Account", VECTOR_SEED);
    let incoming = account("Incoming Account", DEMO_SEED_3);
    vault::save(std::slice::from_ref(&original)).unwrap();
    let mut rt = runtime(State::load());
    wait_for_load(&mut rt);

    fs::remove_file(sandbox.vault_path()).unwrap();
    fs::remove_dir(sandbox.app_dir()).unwrap();
    fs::write(sandbox.app_dir(), b"blocked").unwrap();

    click(&mut rt, "open-manual");
    click(&mut rt, "manual-name-input");
    paste(&mut rt, "Blocked Add");
    click(&mut rt, "manual-secret-input");
    paste(&mut rt, DEMO_SEED_2);
    click(&mut rt, "manual-submit");
    wait_for(&mut rt, |state| state.manual_save_error.is_some());
    assert_eq!(rt.state.modal, Some(Modal::AddManual));
    assert_eq!(rt.state.accounts, vec![original.clone()]);
    assert!(rt.state.manual_save_error.as_deref().is_some_and(|e| {
        e.contains("Couldn't save your accounts") && e.contains("No changes were made.")
    }));
    assert!(rt.find("manual-save-error").is_some());
    assert!(
        rt.state.toast.is_none(),
        "a failed add must not announce success"
    );
    press(&mut rt, Key::Escape, Mods::NONE);
    assert_eq!(rt.state.modal, None);

    click(&mut rt, "open-import");
    paste(&mut rt, &vault::export(&incoming));
    press(&mut rt, Key::Enter, Mods::NONE);
    wait_for(&mut rt, |state| state.import_save_error.is_some());
    assert_eq!(rt.state.modal, Some(Modal::Import));
    assert_eq!(rt.state.accounts, vec![original]);
    assert!(rt.state.import_save_error.as_deref().is_some_and(|e| {
        e.contains("Couldn't save your accounts") && e.contains("No changes were made.")
    }));
    assert!(rt.find("import-save-error").is_some());
    assert!(
        rt.state.toast.is_none(),
        "a failed import must not announce success"
    );
    assert_eq!(fs::read(sandbox.app_dir()).unwrap(), b"blocked");
}

#[cfg(target_os = "linux")]
#[test]
fn load_failure_guards_the_vault_until_retry_succeeds() {
    let sandbox = Sandbox::new();
    fs::create_dir_all(sandbox.app_dir()).unwrap();
    let broken_bytes = b"{not valid json".to_vec();
    fs::write(sandbox.vault_path(), &broken_bytes).unwrap();

    let mut rt = runtime(State::load());
    wait_for_load(&mut rt);
    assert!(rt.state.load_error.is_some());
    assert!(rt.state.accounts.is_empty());

    assert!(rt.find("open-manual").is_none());
    assert!(rt.find("open-import").is_none());
    let texts = all_text(&rt);
    assert!(texts.contains("Accounts couldn't be loaded"));
    assert!(texts.contains("stopped before changing"));
    press(&mut rt, Key::Command('n'), Mods::CMD);
    assert_eq!(rt.state.modal, None);
    assert_eq!(
        rt.state.toast.as_ref().map(|t| t.text.as_str()),
        Some("Accounts couldn't be loaded, so adding is disabled to protect the saved file.")
    );
    press(&mut rt, Key::Command('i'), Mods::CMD);
    assert_eq!(rt.state.modal, None);
    assert_eq!(
        rt.state.toast.as_ref().map(|t| t.text.as_str()),
        Some("Accounts couldn't be loaded, so importing is disabled to protect the saved file.")
    );
    assert_eq!(fs::read(sandbox.vault_path()).unwrap(), broken_bytes);

    click(&mut rt, "retry-load");
    wait_for(&mut rt, |state| {
        !state.is_loading()
            && state.toast.as_ref().is_some_and(|toast| {
                toast.text == "Still couldn't load your accounts. Nothing was changed."
            })
    });
    assert!(rt.state.load_error.is_some());
    assert_eq!(
        rt.state.toast.as_ref().map(|t| t.text.as_str()),
        Some("Still couldn't load your accounts. Nothing was changed.")
    );
    assert_eq!(fs::read(sandbox.vault_path()).unwrap(), broken_bytes);

    fs::write(sandbox.vault_path(), b"[]").unwrap();
    click(&mut rt, "retry-load");
    wait_for(&mut rt, |state| state.storage_ready());
    assert!(rt.state.storage_ready());
    assert_eq!(
        rt.state.toast.as_ref().map(|t| t.text.as_str()),
        Some("Vault loaded — no accounts saved yet")
    );
    click(&mut rt, "open-manual");
    assert_eq!(rt.state.modal, Some(Modal::AddManual));
}

#[cfg(target_os = "linux")]
#[test]
fn legacy_plaintext_vault_migrates_and_encrypts_from_ui_load() {
    let sandbox = Sandbox::new();
    let accounts = vec![account("Legacy One", VECTOR_SEED)];
    let legacy = serde_json::to_vec_pretty(&accounts).unwrap();
    fs::create_dir_all(sandbox.app_dir()).unwrap();
    fs::write(sandbox.vault_path(), &legacy).unwrap();

    let mut rt = runtime(State::load());
    wait_for_load(&mut rt);
    assert!(rt.state.storage_ready());
    assert_eq!(rt.state.accounts, accounts);
    assert_eq!(text_of(&rt, "account-name-0"), "Legacy One");

    let stored = fs::read(sandbox.vault_path()).unwrap();
    assert_ne!(stored, legacy);
    let text = String::from_utf8(stored).unwrap();
    assert!(!text.contains("Legacy One"));
    assert!(!text.contains(VECTOR_SEED));
    let value: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(value["format"], "riot2fa-rune-vault");
    assert_eq!(vault::load().unwrap(), accounts);
}

#[cfg(target_os = "linux")]
#[test]
fn missing_key_shows_protected_error_and_preserves_vault() {
    let sandbox = Sandbox::new();
    let accounts = vec![account("Protected", VECTOR_SEED)];
    vault::save(&accounts).unwrap();
    let before = fs::read(sandbox.vault_path()).unwrap();
    vault::clear_test_credentials();

    let mut rt = runtime(State::load());
    wait_for_load(&mut rt);
    assert!(!rt.state.storage_ready());
    assert!(rt.state.accounts.is_empty());
    let error = rt.state.load_error.as_deref().expect("load error");
    assert!(error.contains("missing"), "{error}");
    assert!(error.contains("credential store"), "{error}");
    assert!(rt.find("open-manual").is_none());
    assert!(rt.find("open-import").is_none());
    assert_eq!(fs::read(sandbox.vault_path()).unwrap(), before);
    assert!(vault::load().is_err());
    assert_eq!(fs::read(sandbox.vault_path()).unwrap(), before);
}

#[cfg(target_os = "linux")]
#[test]
fn tampered_vault_shows_error_and_preserves_file() {
    let sandbox = Sandbox::new();
    vault::save(&[account("Tamper Target", VECTOR_SEED)]).unwrap();
    let original = fs::read_to_string(sandbox.vault_path()).unwrap();
    let mut value: serde_json::Value = serde_json::from_str(&original).unwrap();
    let ciphertext = value["ciphertext"].as_str().unwrap();
    let mut chars: Vec<char> = ciphertext.chars().collect();
    chars[0] = if chars[0] == 'A' { 'B' } else { 'A' };
    value["ciphertext"] = serde_json::Value::String(chars.into_iter().collect());
    let tampered = serde_json::to_vec(&value).unwrap();
    fs::write(sandbox.vault_path(), &tampered).unwrap();

    let mut rt = runtime(State::load());
    wait_for_load(&mut rt);
    assert!(!rt.state.storage_ready());
    assert!(rt.state.accounts.is_empty());
    let error = rt.state.load_error.as_deref().expect("load error");
    let lower = error.to_ascii_lowercase();
    assert!(
        lower.contains("tampered") || lower.contains("decrypt"),
        "{error}"
    );
    assert!(rt.find("open-manual").is_none());
    assert_eq!(fs::read(sandbox.vault_path()).unwrap(), tampered);
}

#[test]
fn android_tab_includes_official_phone_guide_and_scrolls() {
    let mut rt = runtime(State::with_accounts(Vec::new()));

    press(&mut rt, Key::Command('2'), Mods::CMD);
    assert_eq!(rt.state.tab, Tab::Android);
    assert!(rt.find("tab-codes").is_some());
    assert!(rt.find("tab-android").is_some());
    assert!(rt.find("tab-riot-mobile").is_none());
    assert!(rt.find("mobile-page").is_none());

    assert!(rt.find("android-phone-step-1").is_none());
    click(&mut rt, "android-phone-header");

    let texts = all_text(&rt);
    for expected in [
        "Use the official phone app instead",
        "Open your Riot Account page",
        "Turn on email codes first",
        "Sign in to Riot Mobile on your phone",
        "Choose Activate next to Riot Mobile",
        "Scan the QR code Riot shows",
        "account.riotgames.com",
        "Add with Riot login",
        "Sign in with QR",
    ] {
        assert!(
            texts.contains(expected),
            "missing merged Android text: {expected}"
        );
    }
    for key in [
        "android-page",
        "android-scroll",
        "android-phone-guide",
        "android-phone-header",
        "android-phone-step-1",
        "android-phone-step-2",
        "android-phone-step-3",
        "android-phone-step-4",
        "android-phone-step-5",
        "open-riot-account",
    ] {
        assert!(rt.find(key).is_some(), "missing merged Android key: {key}");
    }

    let before = rt.scroll_offset_f64("android-scroll").unwrap().1;
    let (x, y) = rt.find("android-scroll").unwrap();
    for _ in 0..4 {
        rt.wheel(x, y, -400.0);
        frames(&mut rt, 20);
    }
    let after = rt.scroll_offset_f64("android-scroll").unwrap().1;
    assert!(
        after > before,
        "wheel should scroll the Android page to the phone guide ({before} → {after})"
    );

    click(&mut rt, "open-riot-account");
    assert_eq!(
        rt.take_url_requests(),
        vec![RIOT_ACCOUNT_URL.to_string()],
        "the phone guide opens only the official Riot Account URL"
    );
    assert!(rt.take_copy_request().is_none());
    assert_eq!(rt.state.modal, None);

    press(&mut rt, Key::Command('1'), Mods::CMD);
    assert_eq!(rt.state.tab, Tab::Accounts);
    press(&mut rt, Key::Command('3'), Mods::CMD);
    assert_eq!(rt.state.tab, Tab::Accounts, "there is no third tab");
}

#[test]
fn long_account_list_scrolls_and_can_be_edited_when_synthetic() {
    let mut state = State::with_accounts(
        (0..9)
            .map(|i| {
                account(
                    &format!("Synthetic {i}"),
                    &format!(
                        "OJUW65BSMZQS2ZDFNVXS2MBQ{}",
                        ["GA", "GE", "GI", "GM", "GQ", "GU", "GY", "G4", "HA"][i]
                    ),
                )
            })
            .collect(),
    );
    state.freeze_clock(VECTOR_TIME);
    let mut rt = runtime_sized(state, crate::MIN_SIZE);

    let (_, max_y) = rt.scroll_max_f64("accounts-scroll").unwrap();
    assert!(max_y > 100.0, "nine rows exceed the viewport ({max_y})");
    let before = rt.scroll_offset_f64("accounts-scroll").unwrap().1;
    let (x, y) = rt.find("accounts-scroll").unwrap();
    rt.wheel(x, y, -300.0);
    frames(&mut rt, 24);
    let after = rt.scroll_offset_f64("accounts-scroll").unwrap().1;
    assert!(
        after > before,
        "wheel scrolls the accounts list ({before} → {after})"
    );
}

#[test]
fn secret_dialog_shows_grouped_secret_and_copies_it() {
    let (mut rt, board) = runtime_with_board(demo_state());

    click(&mut rt, "account-menu-0");
    click(&mut rt, "row-action-view-secret");
    match rt.state.modal.as_ref() {
        Some(Modal::ViewSecret { index }) => assert_eq!(*index, 0),
        other => panic!("expected secret dialog, got {other:?}"),
    }
    assert_eq!(text_of(&rt, "secret-value"), group_seed(VECTOR_SEED));
    let texts = all_text(&rt);
    assert!(texts.contains("Treat this like a password"));
    assert!(texts.contains("Never share it or enter it on an untrusted site."));

    click(&mut rt, "secret-copy");
    assert_eq!(clipboard_text(&board).as_deref(), Some(VECTOR_SEED));
    assert!(rt.take_copy_request().is_none());
    assert_eq!(rt.state.modal, None);
    assert_eq!(
        rt.state.toast.as_ref().map(|t| t.text.as_str()),
        Some("Secret copied — clipboard clears in 30 s")
    );
    assert!(rt.state.pending_secret_copy.is_none());

    assert_eq!(
        totp::totp_sha256_at(VECTOR_SEED, VECTOR_TIME).unwrap(),
        VECTOR_CODE
    );
}

#[test]
fn code_copy_waits_for_confirmation_and_reports_failures() {
    let mut rt = runtime(demo_state());
    click(&mut rt, "row-copy-0");
    let write = rt.take_copy_request().expect("pending code copy");
    assert_eq!(write.content().text(), VECTOR_CODE);
    assert!(!write.is_secret(), "six-digit codes are not secret copies");
    let id = write.id().expect("copy_then completion id");
    assert!(rt.state.toast.is_none(), "no toast before confirmation");
    assert!(
        !rt.state.copied_feedback(VECTOR_SEED),
        "no check mark before confirmation"
    );
    assert!(
        !find_el(&rt, "row-copy-0")
            .accessible_name
            .as_deref()
            .is_some_and(|name| name.contains("Code copied")),
        "copy button must not announce success before confirmation"
    );

    assert!(rt.complete_copy(id, Err(CopyError::Failed("clipboard busy".into()))));
    frames(&mut rt, 2);
    assert!(rt.state.copy_feedback.is_none());
    assert!(
        !rt.state.revealed[0],
        "failure must not reveal the code automatically"
    );
    assert_eq!(text_of(&rt, "row-code-0"), "••• •••");
    assert!(!all_text(&rt).contains("Copied code for Demo Account"));
    let toast = rt.state.toast.as_ref().expect("copy failure toast");
    assert_eq!(toast.kind, ToastKind::Error);
    assert!(toast.text.contains("Couldn't copy the code"));
    assert!(!toast.text.contains("manually"));

    click(&mut rt, "row-reveal-0");
    assert!(rt.state.revealed[0]);
    assert_eq!(text_of(&rt, "row-code-0"), "049 486");

    click(&mut rt, "row-copy-0");
    let write = rt.take_copy_request().expect("second pending code copy");
    let id = write.id().expect("second copy_then id");
    assert!(rt.complete_copy(id, Ok(())));
    frames(&mut rt, 2);
    assert!(rt.state.copied_feedback(VECTOR_SEED));
    let toast = rt.state.toast.as_ref().expect("copy success toast");
    assert_eq!(toast.kind, ToastKind::Success);
    assert_eq!(toast.text, "Copied code for Demo Account");

    let mut rt = runtime(demo_state());
    click(&mut rt, "row-copy-0");
    let write = rt.take_copy_request().expect("third pending code copy");
    let id = write.id().expect("third copy_then id");
    assert!(rt.complete_copy(id, Err(CopyError::Superseded)));
    frames(&mut rt, 2);
    assert!(rt.state.toast.is_none());
    assert!(rt.state.copy_feedback.is_none());
    assert!(!rt.state.revealed[0]);
}

#[test]
fn code_copy_recomputes_from_fresh_wall_clock_at_click() {
    let mut rt = runtime(State::with_accounts(vec![account(
        "Fresh Clock",
        VECTOR_SEED,
    )]));
    let before = Clock::now();
    let before_code = totp::totp_sha256_at(VECTOR_SEED, before.unix).unwrap();
    let mut stale_unix = before.unix.wrapping_sub(60);
    while totp::totp_sha256_at(VECTOR_SEED, stale_unix).unwrap() == before_code {
        stale_unix = stale_unix.wrapping_sub(totp::PERIOD);
    }
    rt.update(|s, tx| {
        s.clock.unix = stale_unix;
        s.copy_code(0, tx);
    });
    let after = Clock::now();
    let expected: Vec<String> = [before.unix, after.unix]
        .iter()
        .filter_map(|unix| totp::totp_sha256_at(VECTOR_SEED, *unix).ok())
        .collect();
    let write = rt.take_copy_request().expect("copy request at click time");
    let copied = write.content().text();
    assert!(
        expected.iter().any(|code| code == copied),
        "copied {copied} should be the wall-clock code, expected one of {expected:?}"
    );
    assert_ne!(
        copied,
        totp::totp_sha256_at(VECTOR_SEED, stale_unix).unwrap(),
        "copy must not reuse the stale cached clock"
    );
    assert_ne!(rt.state.clock.unix, stale_unix);
}

#[test]
fn secret_copy_uses_secret_clipboard_and_times_out_without_false_success() {
    let mut rt = runtime(demo_state());
    click(&mut rt, "account-menu-0");
    click(&mut rt, "row-action-share");
    let expected_code = vault::export(&rt.state.accounts[0]);
    assert!(matches!(rt.state.modal, Some(Modal::Share { .. })));

    click(&mut rt, "share-copy");
    let write = rt.take_copy_request().expect("pending secret write");
    assert!(
        write.is_secret(),
        "share codes must use Tx::copy_secret with a clear deadline"
    );
    assert_eq!(write.content().text(), expected_code);
    assert!(rt.state.pending_secret_copy.is_some());
    assert!(
        matches!(rt.state.modal, Some(Modal::Share { .. })),
        "share dialog stays open until the clipboard confirms"
    );
    assert!(
        rt.state.toast.is_none(),
        "no success toast before confirmation"
    );

    rt.update(|s, _| {
        s.pending_secret_copy
            .as_mut()
            .expect("pending secret copy")
            .deadline_ms = 0;
    });
    frames(&mut rt, 2);
    assert!(rt.state.pending_secret_copy.is_none());
    let toast = rt.state.toast.as_ref().expect("timeout error toast");
    assert_eq!(toast.kind, ToastKind::Error);
    assert!(toast.text.contains("Couldn't copy the share code"));
    assert!(!toast.text.contains("copied —"));
    let inline = rt
        .state
        .share_copy_error
        .as_deref()
        .expect("inline share copy error");
    assert!(inline.contains("didn't respond"));
    assert!(rt.find("share-copy-error").is_some());
    assert!(
        rt.find("share-copy").is_some(),
        "copy stays available for retry"
    );
    assert_eq!(
        text_of(&rt, "share-code-value"),
        expected_code,
        "share code stays visible"
    );
}

#[test]
fn secret_and_share_copy_failures_keep_dialog_open_and_allow_retry() {
    let (mut rt, board) = runtime_with_board(demo_state());
    board.fail_writes(Some("denied by clipboard"));

    click(&mut rt, "account-menu-0");
    click(&mut rt, "row-action-view-secret");
    click(&mut rt, "secret-copy");
    assert!(matches!(
        rt.state.modal,
        Some(Modal::ViewSecret { index: 0 })
    ));
    assert_eq!(clipboard_text(&board), None);
    let toast = rt.state.toast.as_ref().expect("secret failure toast");
    assert_eq!(toast.kind, ToastKind::Error);
    assert!(toast.text.contains("Couldn't copy the secret"));
    assert!(rt
        .state
        .secret_copy_error
        .as_deref()
        .is_some_and(|error| error.contains("denied by clipboard")));
    assert!(rt.find("secret-copy-error").is_some());
    assert!(rt.find("secret-copy").is_some(), "retry stays available");
    assert_eq!(text_of(&rt, "secret-value"), group_seed(VECTOR_SEED));

    board.fail_writes(None);
    click(&mut rt, "secret-copy");
    assert_eq!(rt.state.modal, None);
    assert_eq!(clipboard_text(&board).as_deref(), Some(VECTOR_SEED));
    assert!(rt.state.toast.as_ref().is_some_and(
        |toast| toast.kind == ToastKind::Success && toast.text.contains("Secret copied")
    ));
    assert!(rt.find("secret-copy-error").is_none());

    board.set_text("unrelated clipboard text");
    board.fail_writes(Some("no clipboard"));
    click(&mut rt, "account-menu-0");
    click(&mut rt, "row-action-share");
    let share_code = vault::export(&rt.state.accounts[0]);
    click(&mut rt, "share-copy");
    assert!(matches!(rt.state.modal, Some(Modal::Share { .. })));
    assert_eq!(
        clipboard_text(&board).as_deref(),
        Some("unrelated clipboard text"),
        "a failed secret write must leave the clipboard unchanged"
    );
    assert!(rt
        .state
        .share_copy_error
        .as_deref()
        .is_some_and(|error| error.contains("no clipboard")));
    assert!(rt.find("share-copy-error").is_some());
    assert!(rt.find("share-copy").is_some(), "retry stays available");
    assert_eq!(text_of(&rt, "share-code-value"), share_code);
    assert!(rt
        .state
        .toast
        .as_ref()
        .is_some_and(|toast| toast.kind == ToastKind::Error
            && toast.text.contains("Couldn't copy the share code")));

    board.fail_writes(None);
    click(&mut rt, "share-copy");
    assert_eq!(rt.state.modal, None);
    assert_eq!(clipboard_text(&board).as_deref(), Some(share_code.as_str()));
    assert!(rt.state.toast.as_ref().is_some_and(
        |toast| toast.kind == ToastKind::Success && toast.text.contains("Share code copied")
    ));
}

#[test]
fn row_menu_secret_copy_uses_secret_clipboard_and_reports_failure() {
    let (mut rt, board) = runtime_with_board(demo_state());
    board.fail_writes(Some("locked"));

    click(&mut rt, "account-menu-0");
    click(&mut rt, "row-action-copy-secret");
    assert_eq!(rt.state.menu_open, None);
    assert_eq!(clipboard_text(&board), None);
    let toast = rt.state.toast.as_ref().expect("row secret failure toast");
    assert_eq!(toast.kind, ToastKind::Error);
    assert!(toast.text.contains("Couldn't copy the secret"));
    assert!(rt.state.secret_copy_error.is_none());
    assert!(rt.state.share_copy_error.is_none());

    board.fail_writes(None);
    click(&mut rt, "account-menu-0");
    click(&mut rt, "row-action-copy-secret");
    assert_eq!(clipboard_text(&board).as_deref(), Some(VECTOR_SEED));
    assert!(rt.state.pending_secret_copy.is_none());
    let toast = rt.state.toast.as_ref().expect("row secret success toast");
    assert_eq!(toast.kind, ToastKind::Success);
    assert!(toast.text.contains("Secret copied"));
    assert!(toast.text.contains("30 s"));
}

#[test]
fn release_notice_offers_fixed_release_link_only_when_available() {
    let mut rt = runtime(demo_state());
    assert!(rt.find("release-notice").is_none());
    assert!(rt.state.update.available().is_none());

    rt.update(|s, _| s.update.preview("9.9.0"));
    rt.frame(0.0);
    assert!(rt.find("release-notice").is_some());
    let texts = all_text(&rt);
    assert!(texts.contains("Riot 2FA 9.9.0 is available"));
    assert!(texts.contains(env!("CARGO_PKG_VERSION")));
    assert!(texts.contains("never downloads or installs updates"));

    click(&mut rt, "open-release-page");
    assert_eq!(
        rt.take_url_requests(),
        vec![RELEASES_URL.to_string()],
        "the notice opens only the fixed official release link"
    );
    assert!(rt.take_copy_request().is_none());
    assert!(
        !rt.take_url_requests()
            .iter()
            .any(|url| url.contains("download") || url.contains("setup")),
        "no download or installer URL is offered"
    );
    assert!(rt.state.update.available().is_some());
}

#[test]
fn headless_startup_never_starts_release_check() {
    let spec = crate::app_spec(true);
    let state = (spec.init)();
    assert!(state.update.available().is_none());

    let mut rt =
        rune::App::new(crate::app_spec(true)).headless_runtime(WINDOW, Env::new(true, 1.0));
    rt.frame(0.0);
    assert!(rt.state.update.available().is_none());
    assert!(rt.find("release-notice").is_none());
}

#[cfg(target_os = "linux")]
#[test]
fn test_builds_never_start_release_checks_on_load() {
    let _sandbox = Sandbox::new();
    let mut rt = runtime(State::load());
    wait_for_load(&mut rt);
    assert!(rt.state.update.available().is_none());
    assert!(rt.find("release-notice").is_none());
}

fn android_state() -> State {
    let mut first = account("Demo Account", VECTOR_SEED);
    first.puuid = Some("puuid-demo-1".to_string());
    first.sso = Some(BTreeMap::from([
        ("ssid".to_string(), "demo-session".to_string()),
        ("tdid".to_string(), "demo-device".to_string()),
    ]));
    let mut state = State::with_accounts(vec![
        first,
        account("Smurf Account", "OJUW65BSMZQS2ZDFNVXS2MBQGE"),
        account("Alt Account", "OJUW65BSMZQS2ZDFNVXS2MBQGI"),
    ]);
    state.fcm_status = FcmStatus::Ready;
    state.freeze_clock(VECTOR_TIME);
    state
}

fn demo_push(
    suuid: &str,
    attempted_at: i64,
    game_name: &str,
) -> serde_json::Map<String, serde_json::Value> {
    serde_json::json!({
        "puuid": "puuid-demo-1",
        "suuid": suuid,
        "cluster": "usw2",
        "attempted_at": attempted_at,
        "riot_id_game_name": game_name,
        "riot_id_tag_line": "EUW",
        "geolocation_latitude": "19.076",
        "geolocation_longitude": "72.8777",
    })
    .as_object()
    .unwrap()
    .clone()
}

#[test]
fn android_tab_shows_controls_listener_status_and_account_states() {
    let mut rt = runtime_sized(android_state(), crate::MIN_SIZE);

    press(&mut rt, Key::Command('2'), Mods::CMD);
    assert_eq!(rt.state.tab, Tab::Android);

    let texts = all_text(&rt);
    for expected in [
        "Ready for sign-in approvals",
        "Add with Riot login",
        "Sign in with QR",
        "1 of 3 linked to Riot",
        "Approvals and QR",
        "Codes only",
        "Only link accounts you own",
        "Use the official phone app instead",
    ] {
        assert!(texts.contains(expected), "missing Android text: {expected}");
    }

    for key in [
        "android-page",
        "android-scroll",
        "android-content",
        "android-add-login",
        "android-scan-qr",
        "android-push-card",
        "android-listener-status",
        "android-accounts-card",
        "android-account-row-0",
        "android-account-status-0",
        "android-account-row-1",
        "android-account-status-1",
        "android-notice",
        "android-phone-guide",
        "android-phone-header",
    ] {
        assert!(rt.find(key).is_some(), "missing Android key: {key}");
    }

    click(&mut rt, "android-add-login");
    assert_eq!(
        rt.state.toast.as_ref().map(|toast| toast.text.as_str()),
        Some("Riot login is unavailable in this preview.")
    );
    assert_eq!(rt.state.modal, None);

    click(&mut rt, "android-scan-qr");
    assert_eq!(
        rt.state.toast.as_ref().map(|toast| toast.text.as_str()),
        Some("QR screen scanning is unavailable in this preview.")
    );
    assert_eq!(rt.state.modal, None);

    let before = rt.scroll_offset_f64("android-scroll").unwrap().1;
    let (x, y) = rt.find("android-scroll").unwrap();
    rt.wheel(x, y, -360.0);
    frames(&mut rt, 20);
    let after = rt.scroll_offset_f64("android-scroll").unwrap().1;
    assert!(
        after > before,
        "wheel should scroll the Android view ({before} → {after})"
    );

    press(&mut rt, Key::Command('1'), Mods::CMD);
    assert_eq!(rt.state.tab, Tab::Accounts);
}

#[test]
fn android_qr_requires_a_riot_login_account() {
    let mut state = State::with_accounts(vec![account("Manual Account", VECTOR_SEED)]);
    state.freeze_clock(VECTOR_TIME);
    let mut rt = runtime(state);
    press(&mut rt, Key::Command('2'), Mods::CMD);
    click(&mut rt, "android-scan-qr");
    match &rt.state.modal {
        Some(Modal::Error { title, message, .. }) => {
            assert_eq!(title, "No linked account");
            assert_eq!(
                message,
                "QR sign-in needs an account added with Riot login."
            );
        }
        other => panic!("expected no-usable-account error, got {other:?}"),
    }
    assert!(all_text(&rt).contains("No linked account"));
    assert_eq!(rt.take_url_requests(), Vec::<String>::new());
    click(&mut rt, "error-close");
    assert_eq!(rt.state.modal, None);
}

#[test]
fn android_push_prompt_renders_maps_and_queues_next_attempt() {
    let mut state = android_state();
    state.tab = Tab::Android;
    let mut rt = runtime(state);
    let now = mobile::now_wall_ms() as i64;

    rt.update(|state, _| {
        assert!(state.ingest_push(demo_push("first", now, "Demo")));
    });
    frames(&mut rt, 3);
    match &rt.state.modal {
        Some(Modal::MfaPrompt {
            suuid,
            who,
            location,
            geo,
            phase,
            ..
        }) => {
            assert_eq!(suuid, "first");
            assert_eq!(who, "Demo#EUW");
            assert_eq!(location, "Looking up…");
            assert_eq!(geo, &Some(("19.076".to_string(), "72.8777".to_string())));
            assert_eq!(phase, &PromptPhase::Waiting);
        }
        other => panic!("expected push prompt, got {other:?}"),
    }
    assert_eq!(text_of(&rt, "mfa-who"), "Demo#EUW");
    assert_eq!(text_of(&rt, "mfa-time").len(), "12:34:56".len());
    for key in ["mfa-refuse", "mfa-allow", "mfa-map", "mfa-location"] {
        assert!(rt.find(key).is_some(), "missing push prompt key: {key}");
    }

    click(&mut rt, "mfa-map");
    assert_eq!(
        rt.take_url_requests(),
        vec!["https://www.google.com/maps?q=19.076,72.8777".to_string()]
    );

    click(&mut rt, "mfa-refuse");
    assert!(matches!(
        &rt.state.modal,
        Some(Modal::MfaPrompt { suuid, phase: PromptPhase::Waiting, .. }) if suuid == "first"
    ));
    assert_eq!(
        rt.state.toast.as_ref().map(|toast| toast.text.as_str()),
        Some("Push approval is unavailable in this preview.")
    );

    rt.update(|state, _| {
        assert!(state.ingest_push(demo_push("second", now, "Second")));
    });
    frames(&mut rt, 2);
    assert!(matches!(
        &rt.state.modal,
        Some(Modal::MfaPrompt { suuid, .. }) if suuid == "first"
    ));

    rt.update(|state, _| state.close_modal());
    frames(&mut rt, 2);
    match &rt.state.modal {
        Some(Modal::MfaPrompt {
            suuid, who, phase, ..
        }) => {
            assert_eq!(suuid, "second");
            assert_eq!(who, "Second#EUW");
            assert_eq!(phase, &PromptPhase::Waiting);
        }
        other => panic!("expected queued push prompt, got {other:?}"),
    }
    click(&mut rt, "mfa-refuse");
    assert!(rt.take_copy_request().is_none());
    rt.update(|state, _| state.close_modal());
    frames(&mut rt, 2);
    assert_eq!(rt.state.modal, None);
}

#[test]
fn stray_return_never_approves_or_removes() {
    for (scene, safe) in [
        ("android-push", "mfa-refuse"),
        ("android-qr-confirm", "qr-cancel"),
        ("remove-dialog", "remove-cancel"),
    ] {
        let (_, apply) = super::SCENES
            .iter()
            .find(|(name, _)| *name == scene)
            .unwrap();
        let mut rt = runtime(State::with_accounts(Vec::new()));
        rt.update(|state, _| apply(state));
        frames(&mut rt, 3);
        assert_eq!(rt.presented_focus_key().as_deref(), Some(safe), "{scene}");
    }
}

#[test]
fn android_qr_dialogs_show_accounts_location_and_preview_guards() {
    let mut state = android_state();
    state.tab = Tab::Android;
    state.accounts[1].name = "Demo Account".to_string();
    state.accounts[1].puuid = Some("second-puuid".to_string());
    state.accounts[1].sso = Some(BTreeMap::from([(
        "ssid".to_string(),
        "second-session".to_string(),
    )]));
    state.modal = Some(Modal::QrPick {
        usable: vec![0, 1],
        suuid: "suuid".to_string(),
        cluster: "usw2".to_string(),
    });
    let mut rt = runtime(state);
    for key in ["qr-pick-0", "qr-pick-1", "qr-pick-cancel"] {
        assert!(rt.find(key).is_some(), "missing QR pick key: {key}");
    }
    let pick_texts = all_text(&rt);
    assert!(pick_texts.contains("Sign in with QR"));
    assert!(pick_texts.contains("Demo Account  ·  puuid-"));
    click(&mut rt, "qr-pick-0");
    assert_eq!(rt.state.modal, None);
    assert_eq!(
        rt.state.toast.as_ref().map(|toast| toast.text.as_str()),
        Some("QR sign-in is unavailable in this preview.")
    );

    let mut state = android_state();
    state.tab = Tab::Android;
    state.modal = Some(Modal::QrConfirm {
        account_index: 0,
        name: "Demo Account".to_string(),
        suuid: "suuid".to_string(),
        cluster: "usw2".to_string(),
        token: "demo-token".to_string(),
        location: "Mumbai, India".to_string(),
        geo: Some(("19.076".to_string(), "72.8777".to_string())),
        location_id: 1,
        time: Some("12:34:56".to_string()),
        busy: false,
    });
    let mut rt = runtime(state);
    let texts = all_text(&rt);
    for expected in [
        "Approve this sign-in?",
        "Demo Account",
        "Mumbai, India",
        "12:34:56",
    ] {
        assert!(
            texts.contains(expected),
            "missing QR confirm text: {expected}"
        );
    }
    for key in [
        "qr-confirm-name",
        "qr-location",
        "qr-time",
        "qr-map",
        "qr-allow",
        "qr-cancel",
    ] {
        assert!(rt.find(key).is_some(), "missing QR confirm key: {key}");
    }
    click(&mut rt, "qr-map");
    assert_eq!(
        rt.take_url_requests(),
        vec!["https://www.google.com/maps?q=19.076,72.8777".to_string()]
    );
    click(&mut rt, "qr-allow");
    assert!(matches!(
        &rt.state.modal,
        Some(Modal::QrConfirm { busy, .. }) if !busy
    ));
    assert_eq!(
        rt.state.toast.as_ref().map(|toast| toast.text.as_str()),
        Some("QR sign-in is unavailable in this preview.")
    );
    click(&mut rt, "qr-cancel");
    assert_eq!(rt.state.modal, None);
}

#[test]
fn android_info_error_login_and_working_dialogs_render_and_close() {
    let mut state = android_state();
    state.modal = Some(Modal::Info {
        title: "Sign-in approvals are off".to_string(),
        message: "Demo Account was imported and its codes work.".to_string(),
    });
    let mut rt = runtime(state);
    assert_eq!(
        text_of(&rt, "info-message"),
        "Demo Account was imported and its codes work."
    );
    click(&mut rt, "info-close");
    assert_eq!(rt.state.modal, None);

    let details =
        "Request: POST https://authenticate.riotgames.com/api/v1/session/authentication\nStatus: 401 Unauthorized\n\nResponse body:\n{}"
            .to_string();
    let mut state = android_state();
    state.modal = Some(Modal::Error {
        title: "Sign-in failed".to_string(),
        message: "CloudSession expired".to_string(),
        details: Some(details.clone()),
        show_details: false,
        action: Some(FlowAction::ScanAgain),
    });
    let (mut rt, board) = runtime_with_board(state);
    assert!(all_text(&rt).contains("CloudSession expired"));
    assert!(rt.find("error-details").is_none());
    click(&mut rt, "error-toggle-details");
    assert_eq!(text_of(&rt, "error-details"), details);
    click(&mut rt, "error-copy-details");
    assert_eq!(clipboard_text(&board).as_deref(), Some(details.as_str()));
    assert_eq!(
        rt.state.toast.as_ref().map(|toast| toast.text.as_str()),
        Some("Copied error details")
    );
    click(&mut rt, "error-action");
    assert_eq!(rt.state.modal, None);
    assert_eq!(
        rt.state.toast.as_ref().map(|toast| toast.text.as_str()),
        Some("QR screen scanning is unavailable in this preview.")
    );

    let mut state = android_state();
    state.show_login(LoginProgress::new(Default::default()));
    let mut rt = runtime(state);
    click(&mut rt, "login-cancel");
    assert_eq!(rt.state.modal, None);
    assert!(!rt.state.login_busy);

    let mut state = android_state();
    state.modal = Some(Modal::Working {
        title: "Sign in with QR".to_string(),
        message: "Loading sign-in request for Demo Account…".to_string(),
    });
    let mut rt = runtime(state);
    assert_eq!(
        text_of(&rt, "working-message"),
        "Loading sign-in request for Demo Account…"
    );
    press(&mut rt, Key::Escape, Mods::NONE);
    assert!(matches!(rt.state.modal, Some(Modal::Working { .. })));
}

#[test]
fn android_scenes_mount_expected_controls() {
    let expected: [(&str, &[&str]); 10] = [
        (
            "android",
            &[
                "android-page",
                "android-add-login",
                "android-listener-status",
            ],
        ),
        (
            "android-empty",
            &["android-accounts-empty", "android-add-login"],
        ),
        (
            "android-push",
            &["mfa-prompt-dialog", "mfa-allow", "mfa-refuse"],
        ),
        ("android-qr-pick", &["qr-pick-0", "qr-pick-1"]),
        (
            "android-qr-confirm",
            &["qr-confirm-dialog", "qr-allow", "qr-cancel"],
        ),
        ("android-push-expired", &["mfa-status", "mfa-close"]),
        ("android-login-busy", &["login-dialog", "login-cancel"]),
        (
            "android-linked",
            &["linked-dialog", "linked-approvals", "linked-done"],
        ),
        ("android-qr-missing", &["error-dialog", "error-action"]),
        (
            "android-error",
            &["error-dialog", "error-details", "error-close"],
        ),
    ];
    for (name, keys) in expected {
        let (_, apply) = super::SCENES
            .iter()
            .find(|(scene, _)| *scene == name)
            .unwrap_or_else(|| panic!("missing scene {name}"));
        let mut state = State::with_accounts(Vec::new());
        apply(&mut state);
        let rt = runtime(state);
        for key in keys {
            assert!(
                rt.find(key).is_some(),
                "scene {name} missing expected key {key}"
            );
        }
    }
}
