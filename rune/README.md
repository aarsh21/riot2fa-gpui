# Riot 2FA for Rune

The Riot 2FA desktop app, built on
[Rune](https://github.com/anomalyco/rune) and pinned to dev revision
`d721db38fc29469ce1c6eaba7b48a0f3915fdb3a`. It does not use GPUI. The repository
root is a Cargo virtual workspace whose sole package is this `rune/` package.

The window uses Rune's OpenCode dark theme (Inter and IBM Plex Mono, a neutral
near-black surface, blue accent, muted hairlines), fitted 480-point dialogs for
every form and confirmation, and a compact card of account rows.

## What it does

- Lists saved accounts with live 6-digit HMAC-SHA256 TOTP codes, a countdown,
  and a smooth 30-second progress bar.
- Codes are masked (`••• •••`) until you reveal them. The row eye button toggles
  only the code; secrets stay masked in the list.
- Copy code recomputes the current 6-digit code from wall-clock time at click,
  uses Rune's `copy_then` confirmation, and only then shows the row's check mark
  and success toast. If the clipboard rejects the write, an error toast appears
  and the code stays masked; reveal it with the eye button or retry Copy code.
- Copy secret (row menu and secret dialog) and Copy code (share dialog) use
  Rune's secret clipboard write (`copy_secret`): plain text only, excluded from
  clipboard histories where supported, and cleared automatically after 30
  seconds while unchanged. Success is acknowledged only when Rune reports the
  clipboard holding the value. On failure or a 5-second no-response timeout the
  dialog stays open with an inline error, the secret or share code remains
  visible but is not selectable, and Copy can be retried.
- Each row's `…` menu offers View secret, Copy secret, Share account, and Remove
  account.
- Add account accepts a display name and a hidden Base32 secret **or** a
  compatible `otpauth://totp` link (SHA-256, 6 digits, 30 seconds).
- Import share code accepts a local `RIOT2FA1-…` code. The input is a secure
  field, so pasted share codes stay masked and never appear in reflected UI
  text. Share account exports one and displays an explicit warning that anyone
  with the code can generate the account's 2FA codes.
- Remove account always requires confirmation. Failed removals keep both the
  account and the dialog open with the storage error.
- Encrypts the vault with AES-256-GCM using a random key stored in the system
  credential store, requires a persistent unlocked keyring, and migrates only an
  existing plaintext Rune vault on load. The previous app's data file is never
  read or migrated; see Storage, keyring, and recovery below.
- Attaches native tray controls (Show, Hide, Quit) on desktop launches. Closing
  the window closes it to the tray while a tray host is shown; if no tray host
  is available, closing quits instead of hiding the app. Visibility changes
  re-mask revealed codes and close secret/share dialogs.
- Checks GitHub once per desktop launch for the latest stable release. The check
  sends no account data, fails silently offline, and only offers a **View
  release** link to the official GitHub release page; it never downloads or
  installs updates. Headless and test runs never start a check.
- The **Riot Mobile** tab is a separate guidance view for the official
  phone-only Riot Mobile handoff: it opens `https://account.riotgames.com/` in
  the default browser and walks through enabling email MFA first, installing
  and signing in to the official Riot Mobile app on your phone, choosing
  **Activate** next to Riot Mobile, and scanning the QR code with the official
  phone app. Desktop TOTP codes and Riot Mobile are separate. This desktop app
  does not enroll, access sessions, call private APIs, emulate a phone, receive
  push requests, capture or approve QR sign-ins, or offer a bypass.
- Empty, load-error, and long account lists have dedicated layouts; long lists
  and the Riot Mobile guide scroll with the mouse wheel, trackpad, or keyboard.

## Build and launch

Requirements:

- Rust toolchain and Cargo on `PATH` (`export PATH="$HOME/.cargo/bin:$PATH"` in
  this environment).
- Network access on the first build so Cargo can fetch the pinned Rune revision
  and crates. `Cargo.lock` is committed at the repository root. At runtime,
  desktop launches make one optional GitHub release check per launch; offline
  checks silently do nothing and headless runs make no network request.
- A persistent, unlocked system credential store for the vault key: macOS
  Keychain, Windows Credential Manager, or a Linux Secret Service provider over
  the D-Bus session bus (GNOME Keyring, KWallet, KeePassXC, and similar).
  Ephemeral stores and `RUNE_CREDENTIALS=memory` are refused; without a usable
  credential store the vault cannot be loaded or saved.
- Linux GUI runtime libraries loaded by Rune: `libxkbcommon` and
  `libwayland-client` (Arch: `libxkbcommon wayland`; Debian/Ubuntu:
  `libxkbcommon0 libxkbcommon-x11-0 libwayland-client0`). X11 also needs its
  usual runtime libraries. Headless snapshots need no display server.
- Linux tray behavior needs a StatusNotifierItem host in the desktop session
  (for example a panel tray or AppIndicator extension). Without a tray host the
  app still runs, but closing the window quits instead of hiding.

From the repository root, the default workspace commands build and run this
package:

```sh
export PATH="$HOME/.cargo/bin:$PATH"
cargo build --release
./target/release/riot2fa-rune
```

Or run it directly:

```sh
cargo run --release
```

For a faster debug build use `cargo build` and run
`./target/debug/riot2fa-rune` from the repository root. Cargo writes to the
workspace `target/` directory unless `CARGO_TARGET_DIR` is set.

Desktop launches use Rune's single-instance handoff (`com.riot2fa.rune`): a
second launch brings the existing window forward instead of opening another
copy. Desktop launches also attach a native tray with Show, Hide, and Quit
actions. Closing the window closes it to the tray and keeps the app running
while a tray host is shown; clicking the tray icon toggles the window, and
hiding releases the GPU. If tray creation fails or no tray host is available,
closing quits the app instead of hiding it with no way to reopen it; if the host
disappears later, the window is shown again. The Hide menu action shows the
window when no tray host is shown. Visibility changes re-mask revealed codes and
close the secret/share dialogs. Headless tooling runs skip single-instance
claiming and tray attachment, start from synthetic in-memory state, and never
load or write the saved vault or credential store.

## Release checks and browser actions

Once per desktop launch, the app checks the GitHub API for the latest stable
release at
`https://api.github.com/repos/aarsh21/riot2fa-gpui/releases/latest`. The request
uses a fixed HTTPS URL and sends no account data. Drafts, prereleases, and
non-newer versions are ignored; a failed, invalid, or offline check silently
offers nothing. When a newer stable version exists, an in-app notice shows the
version and a **View release** button that opens
`https://github.com/aarsh21/riot2fa-gpui/releases/latest` in the default
browser (or shows a fallback toast with the URL if the browser cannot be
opened). It never downloads or installs updates. Headless and test runs never
start a release check and stay offline.

Account data stays local and is never synced. The only browser actions are
opening the Riot Account page from the Riot Mobile tab and opening the fixed
GitHub release page from the release notice.

## Storage, keyring, and recovery

- Vault file: `<platform config dir>/Riot2FA-Rune/accounts.json`. On Linux that
  is `$XDG_CONFIG_HOME/Riot2FA-Rune/accounts.json`, falling back to
  `~/.config/Riot2FA-Rune/accounts.json`. It is separate from the previous
  app's `Riot2FA/accounts.json`.
- Accounts are encrypted with AES-256-GCM (format `riot2fa-rune-vault`, version
  1, algorithm `aes-256-gcm`). Only `name` and `seed` are stored inside the
  ciphertext; the file contains format metadata, a random nonce, and ciphertext.
  Writes are atomic through a temporary file in the vault directory; on Unix the
  directory is `0700` and the file is `0600`, and existing permissions are
  tightened.
- The 32-byte vault key is randomly generated on first use and stored in the
  operating system credential store under service `com.riot2fa.rune.vault` and
  account `vault-key-v1`. Desktop use requires a persistent, unlocked system
  credential store: macOS Keychain, Windows Credential Manager, or a Linux
  Secret Service provider over the D-Bus session bus (GNOME Keyring, KWallet,
  KeePassXC, and similar). The store may prompt to unlock. Ephemeral stores are
  refused, including `RUNE_CREDENTIALS=memory`; if the credential store is
  unavailable, locked, or denied, loading or saving fails and the existing vault
  file is left unchanged.
- Automatic migration applies only to the Rune vault file. On load, an existing
  plaintext Rune array (`[{"name":...,"seed":...}]`) is validated, encrypted
  with the credential-store key (created if needed), and atomically replaces the
  original. If keyring access, key creation, encryption, or writing fails, the
  original plaintext file is left unchanged and the error is shown. The previous
  GPUI/Python `Riot2FA/accounts.json` is never read, imported, migrated, or
  modified; move accounts manually with `RIOT2FA1-…` share codes or re-add
  their secrets.
- Recovery: if the vault cannot be loaded (missing, locked, or invalid key;
  tampered, corrupted, or unsupported file; invalid accounts), the app shows the
  error, disables add/import, and never writes until **Try again** succeeds.
  Unlock or restore the system credential store, then try again. There is no
  password-based recovery key: if the credential-store key is lost, the
  encrypted file cannot be decrypted by the app. Accounts can be recovered from
  previously exported `RIOT2FA1-…` share codes into a fresh vault by closing the
  app, moving the unreadable `accounts.json` aside, restarting, and importing
  the codes. A failed save leaves the in-memory list untouched, keeps the form
  or confirmation open with the error, and leaves the vault file unchanged.
- Every headless tooling run (including an omitted `--scene` and the `default`
  scene) starts from a synthetic in-memory empty state, makes no release check,
  attaches no tray, and never loads or writes the saved vault or credential
  store; demo scenes are registered only for headless runs. A desktop launch
  registers no scenes and uses `State::load()` with real vault persistence;
  synthetic state keeps its `in_memory` guard, so it can never save over the
  real file. In-memory mutations (including confirming a removal) and retry
  clicks never read or write the vault.
- In test builds, vault access uses an in-memory credential store and both
  app-spec initializers return synthetic empty state, so even a missed
  `.with_state` cannot read the real platform credential store or vault.
- Clipboard operations are verified through Rune's `copy_then` / `SecretCopy`
  results rather than assumed. Secret and share-code writes use `copy_secret`
  with a 30-second clear deadline; an unresolved write times out after 5
  seconds, is cancelled, and surfaces an error. Any newer copy supersedes an
  unfinished one without announcing stale success.
- `rune/src/main.rs` declares the local `totp` module from
  `rune/src/totp.rs` and reuses `totp::totp_sha256_at` and `totp::PERIOD`
  instead of duplicating TOTP logic.
  `Clock::now` samples the wall clock once and derives unix seconds, subseconds,
  countdown, and progress from that single sample; Copy code resamples the wall
  clock at click time.

## Keyboard and pointer

| Action | Control |
| --- | --- |
| Move focus / activate | `Tab` / `Shift+Tab`, then `Enter` or `Space` on focused controls |
| Close dialog or menu | `Esc` |
| Add account | `Ctrl+N` / `⌘N` |
| Import share code | `Ctrl+I` / `⌘I` |
| Show Codes tab | `Ctrl+1` / `⌘1` |
| Show Riot Mobile tab | `Ctrl+2` / `⌘2` |
| Submit forms | `Enter` in either text field or on a dialog button |
| Scroll account list or setup guide | Mouse wheel / trackpad over the region |

Shortcuts are ignored while a modal dialog is open so typing is never
intercepted. The account list uses Rune's vertical scroll viewport; the Riot
Mobile guide is also a scroll viewport.

## Headless usage

Build once, then use the debug binary. Rune's agent tooling (`--snap`,
`--script`, `--tree`, `--list-scenes`, …) is available in debug/dev builds;
the release binary is the windowed app without the headless CLI.

**Always give headless runs an isolated, absolute `XDG_CONFIG_HOME`.** Headless
runs already start from in-memory synthetic state, make no release check, attach
no tray, and never read or write the saved vault or credential store, and demo
scenes are registered only in headless mode; isolation is an extra guard that
keeps the real config untouched even if a headless command is mistyped.

```sh
export PATH="$HOME/.cargo/bin:$PATH"
cargo build
export XDG_CONFIG_HOME="$(mktemp -d)"
BIN=./target/debug/riot2fa-rune

$BIN --list-scenes
$BIN --scene accounts --snap target/accounts.png
$BIN --scene copy-feedback --snap target/copy-feedback.png
$BIN --scene share-dialog --at 0.5 --snap target/share-dialog.png
$BIN --scene mobile --snap target/mobile.png
$BIN --scene update-available --snap target/update-available.png
$BIN --scene accounts --script rune/scripts/remove-demo.json --at 1.6 --snap target/remove-demo.png
$BIN --scene accounts --script rune/scripts/mobile-scroll.json --at 1.6 --snap target/mobile-bottom.png
$BIN --scene accounts --tree target/accounts-tree.json
```

`--at 0.5` lets dialog/menu open transitions settle before the snapshot. The
scripts are plain Rune headless input scripts:

- `rune/scripts/remove-demo.json` opens the first account's menu, chooses
  **Remove account**, and confirms removal. On the synthetic `accounts` scene
  this only edits memory.
- `rune/scripts/mobile-scroll.json` switches to the Riot Mobile tab and scrolls
  to the separation notice and local-backup note.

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
| `mobile` | Riot Mobile setup guide, top |
| `load-error` | Protected load-failure state with retry |
| `many-accounts` | Nine synthetic accounts in a scrolling list |
| `update-available` | Synthetic accounts with a newer stable release notice and **View release** button |

### Control keys

Use these with `rt.click("…")`, headless `{"type": "tap", "key": "…"}`, or
`--tree` inspection. Row indices are zero-based.

| Area | Keys |
| --- | --- |
| Shell | `app`, `app-header`, `app-title`, `local-only-badge`, `view-tabs`, `tab-codes`, `tab-riot-mobile` |
| Accounts page | `accounts-page`, `accounts-toolbar`, `accounts-card`, `accounts-scroll`, `accounts-list`, `accounts-empty`, `accounts-load-error`, `load-error-detail`, `retry-load`, `accounts-footer` |
| Toolbar / empty actions | `open-import`, `open-manual` (the same keys whether buttons sit in the toolbar or empty state) |
| Account row `i` | `account-row-{i}`, `account-name-{i}`, `account-secret-mask-{i}`, `row-code-{i}`, `row-progress-{i}`, `row-timer-{i}`, `row-reveal-{i}`, `row-copy-{i}`, `account-menu-{i}`, `account-actions-{i}` |
| Row menu items | `row-action-view-secret`, `row-action-copy-secret`, `row-action-share`, `row-action-remove` |
| Add account dialog | `add-account-dialog`, `manual-name-field`, `manual-name-input`, `manual-secret-field`, `manual-secret-input`, `manual-save-error`, `manual-cancel`, `manual-submit` (built-in close key is `close`) |
| Import dialog | `import-share-dialog`, `import-code-field`, `import-code-input`, `import-warning`, `import-save-error`, `import-cancel`, `import-submit` |
| Secret dialog | `view-secret-dialog`, `secret-label`, `secret-value`, `secret-warning`, `secret-copy-error`, `secret-close`, `secret-copy` |
| Share dialog | `share-account-dialog`, `share-warning`, `share-code-value`, `share-copy-error`, `share-close`, `share-copy` |
| Remove dialog | `confirm-remove-dialog`, `remove-warning`, `remove-save-error`, `remove-cancel`, `remove-submit` |
| Riot Mobile tab | `mobile-page`, `mobile-header`, `mobile-scroll`, `mobile-content`, `mobile-steps`, `mobile-step-1` … `mobile-step-5`, `open-riot-account`, `mobile-boundary`, `mobile-local-note` |
| Release notice | `release-notice`, `open-release-page` |
| Feedback layer | `toast-layer`; the toast itself is role `status` or `alert`, keyed `toast-{deadline_ms}` so each new message remounts |

In a dialog, the built-in close control is keyed `close`; use a path selector
such as `add-account-dialog/close` when you need it. Text inputs mount their
editable node under key `input`, so reflected `presented_focus_key()` reads
`input`; use the outer keys above for clicks and field targeting.

## Tests

From the repository root:

```sh
cargo test
```

Use `cargo test --bin riot2fa-rune` to target only the binary test harness.

The suite covers shared TOTP logic, vault validation/encryption/migration and
keyring failure handling, tray behavior, release-check handling, and UI flows.
Clipboard behavior is tested with Rune's `MemoryClipboard` and explicit
`complete_copy` callbacks.

UI tests that exercise persistence, migration, load guards, rollback, and
headless vault isolation write to a temporary vault and are gated to Linux,
where `XDG_CONFIG_HOME` redirects `dirs::config_dir()`, and take a test mutex.
The remaining UI tests run everywhere on synthetic state. Vault tests use
temporary files with an in-memory credential store; the permission test is
Unix-only. In test builds, both app-spec initializers return synthetic empty
state and vault access uses the in-memory credential store, so tests never touch
the real platform vault or credential store. Native CI is configured to run the
build and tests on Linux, Windows, and macOS.

See [`../README.md`](../README.md) for the repository overview and Riot Mobile
handoff.

## Limitations

- The Riot Mobile tab covers the official phone-only handoff only. Riot Mobile
  is Riot's official phone app; desktop TOTP codes are separate. This package
  has no Riot authentication automation, session access, private API calls,
  bypass, mobile emulation, push listener, QR capture, or QR approval. Account
  data stays local and is never synced; the only browser actions are opening
  `https://account.riotgames.com/` in the default browser and opening the fixed
  GitHub release page when you choose **View release**.
- TOTP compatibility is Riot's SHA-256, 6-digit, 30-second profile. `otpauth`
  secrets with another algorithm, digit count, or period are rejected by the
  vault.
- Automatic migration covers only a plaintext Rune vault at
  `<platform config dir>/Riot2FA-Rune/accounts.json`. The previous GPUI/Python
  `Riot2FA/accounts.json` file is never read, migrated, or modified; use share
  codes to move accounts manually.
- There is no password-based recovery key. The encrypted vault requires the key
  in the system credential store; if that key is lost, restore accounts from
  previously exported `RIOT2FA1-…` share codes into a fresh vault.
- The UI is intentionally dark and compact. The window starts at 600×660 with a
  520×480 minimum, and dialogs stay 480 points wide and fit their content up to
  the window height.
- Release checks notify only: there is no auto-download, auto-install, login
  automation, push prompts, or QR sign-in from the previous app. Tray integration
  is included; closing to the tray depends on a tray host and falls back to
  quitting when none is shown.
- Rune's agent tooling (headless `--snap`, `--script`, `--tree`,
  `--list-scenes`, …) is compiled into debug/dev builds only in this pinned
  configuration; the release binary is the windowed app and does not accept
  those headless flags.
- Verification: the Linux release build was exercised on an isolated X11
  display, including clipboard copy, the 30-second clear, replacement
  preservation, keyring migration, and tray behavior with a simulated watcher.
  Native macOS and Windows desktop runs have not been exercised here.
