# Riot 2FA for Rune

The Riot 2FA desktop app, built on
[Rune](https://github.com/anomalyco/rune) and pinned to dev revision
`d721db38fc29469ce1c6eaba7b48a0f3915fdb3a`. It does not use GPUI. The repository
root is a Cargo virtual workspace whose sole package is this `rune/` package.

The window uses Rune's OpenCode dark theme (Inter and IBM Plex Mono on a neutral
near-black surface) with softer state colours, fitted 420-point dialogs for every
form and confirmation, and a compact card of account rows. `src/ui/style.rs` owns
the palette, type scale, and motion:

- Buttons shrink to 0.97 while pressed. Codes, the copy mark, and toasts swap
  with a short blur and fade. Everything eases out and finishes within 300 ms,
  and exits run faster than entrances.
- Switching tabs never animates, because people do it often and from the
  keyboard.
- Rune applies the system's reduced-motion setting to all of it.

## What it does

- Lists saved accounts with live 6-digit HMAC-SHA256 TOTP codes. All codes change
  together, so one countdown above the list covers every row.
- Codes are masked (`••• •••`) until you reveal them with the row's eye button.
  Secrets never appear in the list.
- Clicking an account copies its code. Copying recomputes the current 6-digit code from wall-clock time at click,
  uses Rune's `copy_then` confirmation, and only then shows the row's check mark
  and success toast.
- Copy secret (row menu and secret dialog) and Copy code (share dialog) use
  Rune's secret clipboard write (`copy_secret`), cleared automatically after 30
  seconds while unchanged. Success is acknowledged only when Rune reports the
  clipboard holding the value.
- Each row's `…` menu offers View secret, Copy secret, Share account, and Remove
  account.
- Add account accepts a display name and a hidden Base32 secret **or** a
  compatible `otpauth://totp` link (SHA-256, 6 digits, 30 seconds).
- Import share code accepts a local `RIOT2FA1-…` code. Share codes carry `name`,
  `seed`, and when present `puuid`, `sso`, and `access_token` (never
  `sso_expires`), matching the Python app's format. Importing a share with a
  saved session re-registers push approval for this device in the background.
- Remove account always requires confirmation. Failed removals keep both the
  account and the dialog open with the storage error.
- The **Sign-in** tab emulates Riot Mobile on this PC:
  - **Add with Riot login** opens a separate headful browser window using
    `chromiumoxide` with stealth launch flags and no `Runtime.enable`/viewport
    emulation, waits for the Riot account login cookies, checks that email-based
    MFA is enabled, calls Riot's `riotmobile/enable` endpoint for the TOTP
    secret, verifies it when possible, mints an access token from the saved SSO
    cookies, and registers this PC's FCM token with Riot MPS. It requires system
    Chrome, Edge, or Chromium (`/usr/bin/chromium`, `/usr/bin/google-chrome`,
    `/usr/bin/chromium-browser`, `/snap/bin/chromium`, or macOS app paths; set
    `RIOT2FA_CHROME` to override). hCaptcha may still ask for an interactive
    challenge in the browser.
  - **Push login approvals** run an FCM listener in a background thread using
    `fcm-push-listener` (Android GCM check-in, Firebase installation, FCM v1
    registration, MCS listener, Web Push decryption, heartbeat acknowledgements,
    reconnect, and persistent-ID seeding). The Firebase API key is read at build
    time by `rune/build.rs` from `RIOT2FA_FCM_API_KEY` or the repository-root
    `.fcm_api_key` file. Without a key the listener reports push approval
    unavailable while codes and QR sign-in still work.
  - Incoming login-attempt pushes are checked against stored account `puuid`s,
    dropped when older than 180 seconds or duplicated, and queued. Prompts show
    the Riot ID, local time, and location (reverse geocoded via OpenStreetMap
    Nominatim when coordinates are present, with a Google Maps link). Allow and
    Refuse respond with the current TOTP signed by the account seed. Prompts
    open even when the window is hidden to the tray.
  - **QR sign-in** checks for a Riot-login account, hides the window briefly,
    captures all displays, decodes any QR code on screen with `rqrr`, restores
    the window, asks which account to use when several are linked (duplicate names
    include a puuid tail),
    fetches the sign-in details from Riot, confirms the location/time, and
    approves with the account's saved Riot session. Rotated SSO cookies and
    minted access tokens are saved to the encrypted vault before confirmation.
  - The Sign-in page shows the push listener status and what each account can do
    (**Approvals and QR**, **QR only**, or **Codes only**). Login, QR scan, approval, geocoding, and
    reverse-geocoding network work run through `rune::Latest` jobs and wake
    `poll` through the setup waker.
- **Codes** and **Sign-in** are the only tabs. The **Sign-in**
  page includes the official phone app setup guide, collapsed under **Use the
  official phone app instead**: open
  `https://account.riotgames.com/` in the default browser, enable email MFA
  first, install and sign in to the official Riot Mobile app on your phone,
  choose **Activate**, and scan the QR code with the phone app. The controls
  above emulate the same app on this PC.
- Encrypts the vault with AES-256-GCM using a random key stored in the system
  credential store, requires a persistent unlocked keyring, and migrates only an
  existing plaintext Rune vault on load. The previous app's data file is never
  read or migrated; see Storage, keyring, and recovery below.
- Attaches native tray controls (Show, Hide, Quit) on desktop launches. Closing
  the window closes it to the tray while a tray host is shown; if no tray host
  is available, closing quits instead of hiding the app. Visibility changes
  re-mask revealed codes and close secret/share dialogs without discarding
  queued push prompts.
- Checks GitHub once per desktop launch for the latest stable release. The check
  sends no account data, fails silently offline, and only offers a **View
  release** link to the official GitHub release page; it never downloads or
  installs updates. Headless and test runs never start a check.
- Empty, load-error, and long account lists have dedicated layouts; long lists
  and the Sign-in page (including the official phone guide) scroll with the
  mouse wheel, trackpad, or keyboard.

## Build and launch

Requirements:

- Rust toolchain and Cargo on `PATH` (`export PATH="$HOME/.cargo/bin:$PATH"` in
  this environment).
- Network access on the first build so Cargo can fetch the pinned Rune revision
  and crates. `Cargo.lock` is committed at the repository root.
- `protoc` and NASM plus a C toolchain for `fcm-push-listener`/`openssl`
  (see `.github/workflows`). On Windows OpenSSL is vendored and statically
  linked, and `.cargo/config.toml` links the Visual C++ runtime statically so
  the app starts on PCs without it.
- Optional `RIOT2FA_FCM_API_KEY` environment variable or `.fcm_api_key` file at
  the repository root (gitignored) to bake Riot's Firebase API key into the
  binary at build time. Without it, push approval is unavailable.
- Chrome, Edge, or Chromium for **Add with Riot login**, or `RIOT2FA_CHROME` pointing at
  an executable.
- A persistent, unlocked system credential store for the vault key: macOS
  Keychain, Windows Credential Manager, or a Linux Secret Service provider over
  the D-Bus session bus. Ephemeral stores and `RUNE_CREDENTIALS=memory` are
  refused.
- Linux GUI runtime libraries loaded by Rune, plus X11/Wayland screen-capture
  access for QR sign-in (`xcap` captures monitors; Wayland desktops may show a
  screenshot permission prompt or need a portal).
- Linux tray behavior needs a StatusNotifierItem host in the desktop session.

From the repository root:

```sh
export PATH="$HOME/.cargo/bin:$PATH"
cargo build --release
./target/release/riot2fa-rune
```

Or run directly:

```sh
cargo run --release
```

For a faster debug build use `cargo build` and run
`./target/debug/riot2fa-rune` from the repository root. Cargo writes to the
workspace `target/` directory unless `CARGO_TARGET_DIR` is set.

Desktop launches use Rune's single-instance handoff (`com.riot2fa.rune`): a
second launch brings the existing window forward. Desktop launches attach a
native tray with Show, Hide, and Quit actions. Headless tooling runs skip
single-instance claiming and tray attachment, start from synthetic in-memory
state, never start the FCM listener or network jobs, and never load or write the
saved vault, FCM files, or credential store.

## Sign-in tab and network work

Network and screen-capture work is disabled in `cfg(test)` builds and in Rune
headless runs. In a desktop launch:

- `fcm::start` spawns the listener thread in `State::load`; its status and
  incoming pushes are drained in `poll`. Events wake the runtime through a
  shared `Waker`.
- Login, QR scanning, QR info/approval, MFA responses, push registration, and
  reverse geocoding run on `Latest` slots set up in `setup`. All answer
  handlers check the current modal/account before applying results.
- Push prompts are queued while another modal is open and shown when it closes.
  `AppHandle::open()` brings the window forward from hidden/tray state.
- QR scanning sets a non-dismissible `Working` dialog, hides the main window,
  waits 450 ms for compositing, captures the screens, then reopens the window.
  Capture failures or a missing QR code turn into an error dialog.
- `LoginProgress` holds the login stage (`Opening`, `SigningIn`, `Linking`,
  `Cancelled`) behind one lock. The browser session races against cancellation,
  the browser exiting, and a 10-minute timeout. Moving to `Linking` and cancelling
  exclude each other: once Riot may have turned on 2FA the dialog cannot be
  dismissed, and a failed save shows the new secret. Quit and window close are
  refused until the save finishes. Force-closing the process during `Linking`,
  which setup does to a copy that ignores its close request, can still lose it.

## Storage, keyring, and recovery

- Vault file: `<platform config dir>/Riot2FA-Rune/accounts.json`. On Linux that
  is `$XDG_CONFIG_HOME/Riot2FA-Rune/accounts.json`, falling back to
  `~/.config/Riot2FA-Rune/accounts.json`. It is separate from the previous
  app's `Riot2FA/accounts.json`.
- Accounts are encrypted with AES-256-GCM (format `riot2fa-rune-vault`, version
  1, algorithm `aes-256-gcm`). Each account stores `name`, `seed`, and optional
  `puuid`, `sso` cookies, `sso_expires`, and `access_token` inside the
  ciphertext; the file contains format metadata, a random nonce, and ciphertext.
  Writes are atomic through a temporary file in the vault directory; on Unix the
  directory is `0700` and the file is `0600`, and existing permissions are
  tightened.
- The 32-byte vault key is randomly generated on first use and stored in the
  operating system credential store under service `com.riot2fa.rune.vault` and
  account `vault-key-v1`. Desktop use requires a persistent, unlocked system
  credential store; ephemeral stores are refused.
- FCM device credentials live in `Riot2FA-Rune/fcm_credentials.json` and
  acknowledged push IDs in `Riot2FA-Rune/fcm_persistent_ids.json`. They are
  written atomically through the same writer with `0700` directory and `0600`
  file permissions on Unix. They contain the FCM device keys/token and are never
  printed or shown in the UI.
- Automatic migration applies only to the Rune vault file. On load, an existing
  plaintext Rune array is validated, encrypted with the credential-store key
  (created if needed), and atomically replaced. If keyring access, key creation,
  encryption, or writing fails, the original plaintext file is left unchanged.
  The previous GPUI/Python `Riot2FA/accounts.json` is never read, imported,
  migrated, or modified.
- Recovery: if the vault cannot be loaded (missing, locked, or invalid key;
  tampered, corrupted, or unsupported file; invalid accounts), the app shows the
  error, disables add/import/sign-in actions, and never writes until **Try
  again** succeeds. There is no password-based recovery key: if the
  credential-store key is lost, the encrypted file cannot be decrypted by the
  app. Accounts can be restored from previously exported `RIOT2FA1-…` share
  codes into a fresh vault after moving the unreadable file aside.
- Every headless tooling run (including an omitted `--scene` and the `default`
  scene) starts from a synthetic in-memory empty state, makes no network
  request, attaches no tray, and never loads or writes the saved vault or FCM
  files. A desktop launch registers no scenes and uses `State::load()` with real
  vault persistence; synthetic state keeps its `in_memory` guard.
- In test builds, vault access uses an in-memory credential store and both
  app-spec initializers return synthetic empty state, so tests never touch the
  real platform credential store, vault, or network. Background session updates
  from injected jobs use the same pending-save machinery and rollback rules as
  user edits.
- Clipboard operations are verified through Rune's `copy_then` / `SecretCopy`
  results rather than assumed. Secret and share-code writes use `copy_secret`
  with a 30-second clear deadline; an unresolved write times out after 5
  seconds, is cancelled, and surfaces an error.

## Keyboard and pointer

| Action | Control |
| --- | --- |
| Move focus / activate | `Tab` / `Shift+Tab`, then `Enter` or `Space` on focused controls |
| Close dialog or menu | `Esc` (blocked while a push response, QR approval, or scan is busy; cancels browser login) |
| Add account | `Ctrl+N` / `⌘N` |
| Import share code | `Ctrl+I` / `⌘I` |
| Show Codes tab | `Ctrl+1` / `⌘1` |
| Show Sign-in tab | `Ctrl+2` / `⌘2` |
| Submit forms | `Enter` in either text field or on a dialog button |
| Scroll account list or Sign-in page | Mouse wheel / trackpad over the region |

Shortcuts are ignored while a modal dialog is open. The account list uses
Rune's vertical scroll viewport; the Sign-in page (including the official phone
guide at the bottom) is also a scroll viewport.

## Headless usage

Build once, then use the debug binary. Rune's agent tooling (`--snap`,
`--script`, `--tree`, `--list-scenes`, …) is available in debug/dev builds; the
release binary is the windowed app without the headless CLI.

**Always give headless runs an isolated, absolute `XDG_CONFIG_HOME`.** Headless
runs already start from in-memory synthetic state, make no network requests,
attach no tray, never start the FCM listener, and never read or write the saved
vault, FCM files, or credential store.

```sh
export PATH="$HOME/.cargo/bin:$PATH"
cargo build
export XDG_CONFIG_HOME="$(mktemp -d)"
BIN=./target/debug/riot2fa-rune

$BIN --list-scenes
$BIN --scene accounts --snap target/accounts.png
$BIN --scene android --snap target/android.png
$BIN --scene android-push --at 0.5 --snap target/android-push.png
$BIN --scene android-qr-confirm --at 0.5 --snap target/qr-confirm.png
$BIN --scene android-error --at 0.5 --snap target/android-error.png
$BIN --scene update-available --snap target/update-available.png
$BIN --scene accounts --script rune/scripts/remove-demo.json --at 1.6 --snap target/remove-demo.png
$BIN --scene accounts --script rune/scripts/android-scroll.json --at 2.0 --snap target/android-bottom.png
$BIN --scene accounts --tree target/accounts-tree.json
```

`--at 0.5` lets dialog/menu open transitions settle before the snapshot. The
scripts are plain Rune headless input scripts:

- `rune/scripts/remove-demo.json` opens the first account's menu, chooses
  **Remove account**, and confirms removal. On the synthetic `accounts` scene
  this only edits memory.
- `rune/scripts/android-scroll.json` switches to the Sign-in tab, opens the
  official phone app setup guide, and scrolls down to it.

### Scenes

| Scene | Shows |
| --- | --- |
| `default` | Synthetic empty startup state (same as omitting `--scene`) |
| `empty` | Empty vault call-to-action |
| `accounts` | Three synthetic accounts, masked codes |
| `revealed` | Same accounts with the first code revealed |
| `copy-feedback` | Revealed code, checked copy button, and success toast |
| `menu` | First account's action menu open |
| `manual-dialog` | Add account dialog with a name and masked secret |
| `manual-error` | Duplicate-secret validation error in the Add account dialog |
| `import-dialog` | Import share code dialog with warning |
| `import-error` | Invalid share code error |
| `secret-dialog` | Account secret dialog with grouped secret and warning |
| `secret-copy-error` | Account secret dialog with a clipboard rejection error |
| `share-dialog` | Export code with explicit secret warning |
| `share-copy-error` | Export code with a clipboard rejection error; code stays visible |
| `remove-dialog` | Confirmation before removing an account |
| `remove-error` | Confirmation with a failed-save rollback message |
| `android` | Sign-in tab with push status, controls, and linked accounts |
| `android-guide` | Sign-in tab with the official phone guide open |
| `android-unavailable` | Sign-in tab when push approval is unavailable |
| `android-empty` | Sign-in tab with no accounts |
| `android-push` | Push login approval prompt with location/map and Allow/Refuse |
| `android-qr-pick` | QR account picker with two linked accounts |
| `android-qr-confirm` | QR sign-in confirmation with account, location/time, Allow/Cancel |
| `android-login-opening` | Riot login checklist while the browser opens |
| `android-login-busy` | Riot login checklist while the user signs in, with Cancel |
| `android-login-linking` | Riot login checklist while 2FA is turned on; it cannot be dismissed |
| `android-linked` | Result after a Riot login add with everything working |
| `android-linked-partial` | Result with approvals off and a short Riot session |
| `android-push-answering` | Push prompt while the answer is sent |
| `android-push-failed` | Push prompt after an answer failed, ready to retry |
| `android-push-expired` | Push prompt that can only be closed |
| `android-qr-missing` | QR scan that found nothing, with **Scan again** |
| `android-error` | Error dialog with expanded server details and Copy details |
| `load-error` | Protected load-failure state with retry |
| `many-accounts` | Nine synthetic accounts in a scrolling list |
| `awkward-names` | Very long, one-letter, emoji, CJK, and accented account names |
| `update-available` | Synthetic accounts with a newer stable release notice and **View release** button |

### Control keys

Use these with `rt.click("…")`, headless `{"type": "tap", "key": "…"}`, or
`--tree` inspection. Row indices are zero-based.

| Area | Keys |
| --- | --- |
| Shell | `app`, `app-header`, `app-title`, `view-tabs`, `tab-codes`, `tab-android` |
| Accounts page | `accounts-page`, `accounts-toolbar`, `codes-countdown`, `codes-timer`, `accounts-card`, `accounts-scroll`, `accounts-list`, `accounts-empty`, `accounts-load-error`, `load-error-detail`, `retry-load`, `accounts-footer` |
| Toolbar / empty actions | `open-import`, `open-manual` (the same keys whether buttons sit in the toolbar or empty state) |
| Account row `i` | `account-row-{i}`, `account-name-{i}`, `row-code-{i}`, `row-copy-{i}` (the row itself), `row-reveal-{i}`, `account-menu-{i}`, `account-actions-{i}` |
| Row menu items | `row-action-view-secret`, `row-action-copy-secret`, `row-action-share`, `row-action-remove` |
| Add account dialog | `add-account-dialog`, `manual-name-field`, `manual-name-input`, `manual-secret-field`, `manual-secret-input`, `manual-save-error`, `manual-cancel`, `manual-submit` (built-in close key is `close`) |
| Import dialog | `import-share-dialog`, `import-code-field`, `import-code-input`, `import-warning`, `import-save-error`, `import-cancel`, `import-submit` |
| Secret dialog | `view-secret-dialog`, `secret-label`, `secret-value`, `secret-warning`, `secret-copy-error`, `secret-close`, `secret-copy` |
| Share dialog | `share-account-dialog`, `share-warning`, `share-code-value`, `share-copy-error`, `share-close`, `share-copy` |
| Remove dialog | `confirm-remove-dialog`, `remove-warning`, `remove-save-error`, `remove-cancel`, `remove-submit` |
| Sign-in tab | `android-page`, `android-scroll`, `android-content`, `android-push-card`, `android-listener-status`, `android-add-login`, `android-scan-qr`, `android-accounts`, `android-accounts-card`, `android-accounts-loading`, `android-accounts-error`, `android-accounts-empty`, `android-accounts-list`, `android-account-row-{i}`, `android-account-name-{i}`, `android-account-status-{i}`, `android-notice`, `android-phone-guide`, `android-phone-header` (opens the guide), `android-phone-steps`, `android-phone-step-1` … `android-phone-step-5`, `open-riot-account` |
| Login dialog | `login-dialog`, `login-steps`, `login-step-1` … `login-step-3`, `login-note`, `login-cancel` |
| Login result | `linked-dialog`, `linked-name`, `linked-codes`, `linked-approvals`, `linked-qr`, `linked-note-{i}`, `linked-done` |
| Working dialog | `working-dialog`, `working-message` |
| Push prompt | `mfa-prompt-dialog`, `mfa-who`, `mfa-location`, `mfa-map`, `mfa-time`, `mfa-note`, `mfa-status`, `mfa-refuse`, `mfa-allow`, `mfa-close` |
| QR picker | `qr-pick-dialog`, `qr-pick-list`, `qr-pick-{account_index}`, `qr-pick-cancel` |
| QR confirm | `qr-confirm-dialog`, `qr-confirm-name`, `qr-location`, `qr-map`, `qr-time`, `qr-note`, `qr-cancel`, `qr-allow` |
| Info dialog | `info-dialog`, `info-message`, `info-close` |
| Error dialog | `error-dialog`, `error-message`, `error-toggle-details`, `error-details`, `error-copy-details`, `error-close`, `error-action` |
| Release notice | `release-notice`, `open-release-page` |
| Feedback layer | `toast-layer`; the toast itself is role `status` or `alert`, keyed `toast-{deadline_ms}` so each new message remounts |

In a dialog, the built-in close control is keyed `close`; use a path selector
such as `add-account-dialog/close` when you need it. Text inputs mount their
editable node under key `input`, so reflected `presented_focus_key()` reads
`input`; use the outer keys above for clicks and field targeting.

## Windows installer

`rune bundle --format win-setup` appends a zip of the app to a copy of the app's
own executable. `src/setup.rs` runs first in `main` on Windows:

- With an attached payload and no arguments, it opens the setup window, which
  closes a running copy and then runs itself with `--install-windows`.
- `--install-windows [--desktop-shortcut] [--no-launch]` installs without a
  window, and `--uninstall [--quiet] [--purge]` removes the app. Both come from
  Rune's `win_install`, which swaps folders with rollback and writes the
  shortcuts and the Apps & features entry. `--purge` also deletes the vault.

`build.rs` embeds `assets/icon.ico` (drawn from `assets/icon.svg`), the version,
and `assets/app.manifest`. In a debug build on Linux or macOS, the setup window's
`welcome`, `running`, `installing`, `done`, and `failed` scenes render headless:

```sh
RIOT2FA_SETUP_PREVIEW=1 $BIN --scene welcome --at 0.6 --snap target/setup.png
```

## Tests

From the repository root:

```sh
cargo test
```

Use `cargo test --bin riot2fa-rune` to target only the binary test harness.

The suite covers shared TOTP logic, vault validation/encryption/migration and
keyring failure handling, share-code compatibility with the Python app including
session fields, FCM push parsing/token wakeups, Chromium login cookie helpers,
QR decoding, reverse-geocoding parsing, push staleness/geo formatting, tray
behavior, release-check handling, sign-in state transitions (push queue, MFA
responses, QR session refresh persistence, QR approval, push re-registration),
and UI flows/dialog rendering. Clipboard behavior is tested with Rune's
`MemoryClipboard` and explicit `complete_copy` callbacks.

UI tests that exercise persistence, migration, load guards, rollback, and
headless vault isolation write to a temporary vault and are gated to Linux,
where `XDG_CONFIG_HOME` redirects `dirs::config_dir()`, and take a test mutex.
The remaining UI tests run everywhere on synthetic state. Vault tests use
temporary files with an in-memory credential store; the permission test is
Unix-only. In test builds, both app-spec initializers return synthetic empty
state and background network jobs are rejected, so tests never touch the real
platform vault, credential store, FCM files, or network. Native CI is configured
to build and test on Linux, Windows, and macOS with NASM and `protoc` installed.

See [`../README.md`](../README.md) for the repository overview and sign-in quick
start.

## Limitations

- **Add with Riot login** requires Chrome, Edge, or Chromium on the machine and still
  depends on Riot's login page and hCaptcha; an interactive challenge may need
  to be solved in the browser window. Chromium's CDP connection still exposes
  some lesser signals beyond what this port hides.
- Push approval needs a Firebase API key baked in at build time and a working
  connection to Google/FCM. A build without `.fcm_api_key` or
  `RIOT2FA_FCM_API_KEY` reports push approval unavailable; codes and QR sign-in
  (for existing sessions) still work. Push registration retries every 15
  seconds while unavailable and the listener reconnects every 5 seconds after a
  drop.
- QR sign-in scans the whole screen after briefly hiding the app window rather
  than using a draggable reader overlay. It picks the first decodable QR on the
  displays; Wayland desktops may require screenshot permission through the
  compositor portal. A non-Riot QR or a blank screen shows an error.
- Login location lookups send coordinates to OpenStreetMap Nominatim when a push
  or QR confirm includes geolocation. Offline or failed lookups fall back to raw
  coordinates; prompts remain usable.
- Riot Mobile login flows and the underlying Riot endpoints are unofficial and
  can change or reject requests at any time. Only use accounts you own and
  control, and enable email-based MFA first.
- TOTP compatibility is Riot's SHA-256, 6-digit, 30-second profile. `otpauth`
  secrets with another algorithm, digit count, or period are rejected by the
  vault.
- Automatic migration covers only a plaintext Rune vault at
  `<platform config dir>/Riot2FA-Rune/accounts.json`. The previous GPUI/Python
  `Riot2FA/accounts.json` file is never read, migrated, or modified; use share
  codes to move accounts manually.
- There is no password-based recovery key. The encrypted vault and Riot session
  fields require the key in the system credential store; if that key is lost,
  restore accounts from previously exported `RIOT2FA1-…` share codes into a
  fresh vault.
- The UI is intentionally dark and compact. The window starts at 520×640 with a
  440×480 minimum, and dialogs stay 420 points wide and fit their content up to
  the window height.
- Release checks notify only through the fixed GitHub release link: there is no
  auto-download or auto-install. Tray integration is included; closing to the
  tray depends on a tray host and falls back to quitting when none is shown.
- Rune's agent tooling (headless `--snap`, `--script`, `--tree`,
  `--list-scenes`, …) is compiled into debug/dev builds only in this pinned
  configuration; the release binary is the windowed app and does not accept
  those headless flags.
- Verification: local Linux debug/release builds and headless UI rendering were
  exercised here; the real network flows against Riot/Firebase and native
  macOS/Windows desktop runs were not exercised in this environment.
