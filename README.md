# Riot 2FA

Riot 2FA is a desktop authenticator for Riot accounts, built with
[Rune](https://github.com/anomalyco/rune). It is the default application in this
repository and lives in the sole workspace package under [`rune/`](rune/README.md).

## What it does

- Lists saved accounts with live 6-digit HMAC-SHA256 TOTP codes and one shared
  30-second countdown.
- Masks codes until you reveal them. Clicking an account copies its code; copy
  actions verify clipboard results before reporting success, and secrets use bounded auto-clearing clipboard
  writes.
- Adds accounts manually from a Base32 secret or `otpauth://totp` link, imports
  `RIOT2FA1-…` share codes, exports share codes with an explicit warning, and
  requires confirmation before removing an account.
- Includes a **Sign-in** tab that manages Riot Mobile 2FA from the desktop,
  matching the workflow of
  [Askin242/RiotGames-Mobile-2FA-Bypass](https://github.com/Askin242/RiotGames-Mobile-2FA-Bypass):
  - **Add with Riot login** opens a separate browser window (system Chrome,
    Edge, or Chromium, or the path in `RIOT2FA_CHROME`) with stealth CDP/launch settings,
    waits for Riot sign-in, checks that email-based 2FA is already enabled,
    enables Riot Mobile MFA, fetches the TOTP secret, verifies it when possible,
    and registers this PC as a push device. A checklist shows each step. You can
    cancel until Riot starts turning on 2FA; after that, keep the app open until it
    finishes, because it is receiving the new secret.
  - **Push login approvals** run a background Firebase Cloud Messaging listener
    using Riot's Android FCM sender. Sign-in attempts for accounts added with
    Riot login raise an Allow / Refuse prompt showing the account, time, and
    location (reverse geocoded through OpenStreetMap when coordinates are
    present, with a Google Maps link). The window is brought forward from the
    tray for each prompt.
  - **QR sign-in** briefly hides the window, captures connected displays,
    decodes a Riot client sign-in QR code, asks which
    account to use when several are linked, shows the sign-in location/time, and approves it with
    that account's saved session.
  - Shows push listener status and which accounts have a saved Riot session
    ready for push approval and QR sign-in.
- Includes the official phone app setup guide inside the **Sign-in** tab, under
  **Use the official phone app instead**: enable email MFA first, open the Riot Account
  page, sign in to Riot Mobile on your phone, choose Activate, and scan the QR
  code. **Codes** and **Sign-in** are the only two tabs.
- Export share codes that include saved Riot session fields when present, and
  re-register push approval for this device on import, compatible with the
  Python app's `RIOT2FA1-…` format.
- Encrypts saved accounts and Riot sessions with AES-256-GCM in
  `<platform config dir>/Riot2FA-Rune/accounts.json`, using a random key kept in
  the system credential store (macOS Keychain, Windows Credential Manager, or
  Linux Secret Service over D-Bus). Plaintext Rune vaults migrate on load; the
  previous app's `Riot2FA/accounts.json` is never read or changed.
- Stores the Firebase device registration and acknowledged push IDs as
  owner-only files in `<platform config dir>/Riot2FA-Rune/`. The Firebase API
  key is read at build time from `.fcm_api_key` (gitignored) or the
  `RIOT2FA_FCM_API_KEY` environment variable; a build without it still supports
  codes and QR sign-in, with push approval marked unavailable.
- Includes native tray controls (Show, Hide, Quit) and closes the window to the
  tray while a tray host is shown. If no tray host is available, closing quits
  instead of hiding the app where it cannot be reopened. Push prompts bring the
  window back.
- Checks GitHub once per desktop launch for the latest stable release. The
  check sends no account data, fails silently when offline, and only offers a
  **View release** link to the official GitHub release page; it never downloads
  or installs updates. Headless runs make no release check and stay offline.

## Install on Windows

Download `Riot-2FA-Setup-x86_64.exe` from the
[latest release](https://github.com/aarsh21/riot2fa-gpui/releases/latest) and
run it. It installs into `%LOCALAPPDATA%\Programs\Riot 2FA` for your Windows
account only, needs no administrator rights, and adds a Start menu shortcut, an
optional desktop shortcut, and an **Apps & features** entry. Run a newer
installer to update; it replaces the app and leaves your accounts alone.

Uninstall from **Apps & features**. Your encrypted vault stays in
`%APPDATA%\Riot2FA-Rune` so a later install finds it; delete that folder and the
`com.riot2fa.rune.vault` entry in Credential Manager to remove it. The files are
unsigned, so SmartScreen may warn. `riot2fa-rune-windows-x86_64.exe` is the same
app as a single portable file.

## Sign-in tab setup

Only use this with accounts you own and control.

1. Enable email-based Multi-Factor Authentication on your Riot account first
   at <https://account.riotgames.com/> (Security → Multi-factor authentication).
   Riot requires email 2FA before Riot Mobile can be activated.
2. Install Chrome, Edge, or Chromium if none is available, then open the
   **Sign-in** tab and choose **Add with Riot login**.
3. Sign in to Riot in the browser window that opens. The app checks email 2FA,
   activates Riot Mobile MFA, fetches the TOTP secret, verifies it when
   possible, saves the account and session in the encrypted vault, and registers
   this PC's FCM token for push approvals. The new account's codes appear under
   **Codes**.
4. Keep Riot 2FA running, including in the tray. When someone signs in to an
   account with Riot Mobile enabled, an Allow / Refuse prompt appears; **Allow**
   approves the attempt, **Refuse** denies it.
5. For QR sign-in, display the Riot client's sign-in QR code on screen and
   choose **Sign in with QR**. The window hides briefly while it captures the
   screen, then returns with the account picker and confirmation prompt.

Push approval and QR sign-in need an account added with **Add with Riot login**
(or a share code that carries a saved session). Accounts added manually with a
secret only generate TOTP codes.

## Storage, keyring, and recovery

- Vault path: `<platform config dir>/Riot2FA-Rune/accounts.json`. On Linux that
  is `$XDG_CONFIG_HOME/Riot2FA-Rune/accounts.json`, falling back to
  `~/.config/Riot2FA-Rune/accounts.json`.
- Accounts are encrypted with AES-256-GCM. Each account stores `name`, `seed`,
  and when present `puuid`, `sso` cookies, `sso_expires`, and `access_token`
  inside the ciphertext; the file contains format metadata, a random nonce, and
  ciphertext. Writes are atomic, and on Unix the directory is `0700` and the
  file is `0600`.
- The 32-byte vault key is stored in the system credential store under service
  `com.riot2fa.rune.vault` and account `vault-key-v1`. Desktop use requires a
  persistent, unlocked keyring: macOS Keychain, Windows Credential Manager, or a
  Linux Secret Service provider over the D-Bus session bus (GNOME Keyring,
  KWallet, KeePassXC, and similar). Ephemeral stores and
  `RUNE_CREDENTIALS=memory` are refused.
- FCM device credentials live in `Riot2FA-Rune/fcm_credentials.json` and
  acknowledged push IDs in `Riot2FA-Rune/fcm_persistent_ids.json`. They are
  written atomically with owner-only permissions on Unix and never leave the
  machine except for requests to Firebase/Google's FCM service.
- On first load of an existing plaintext Rune vault, the app validates the
  accounts, gets or creates the keyring key, and atomically replaces the file
  with the encrypted vault. If keyring access, key creation, encryption, or
  writing fails, the original file is left unchanged. Automatic migration
  applies only to the Rune vault file; the previous GPUI/Python
  `Riot2FA/accounts.json` is never read, imported, migrated, or modified. Use
  `RIOT2FA1-…` share codes to move accounts.
- Recovery: if the vault cannot be loaded (locked, missing, or invalid key;
  tampered, corrupt, or unsupported file; invalid accounts), the app shows the
  error, disables add/import/sign-in actions, and never overwrites the file. Use
  **Try again** after unlocking or restoring the credential store. There is no
  password-based recovery key: if the credential-store key is lost, encrypted
  session data cannot be decrypted by the app. Accounts can be restored from
  previously exported `RIOT2FA1-…` share codes into a fresh vault by closing the
  app, moving the unreadable `accounts.json` aside, restarting, and importing the
  codes. Failed saves leave the vault file and the in-memory list unchanged.
- Share codes include `name`, `seed`, and any saved `puuid`, `sso`, and
  `access_token` (never `sso_expires`), matching the Python app's format. Anyone
  with a share code can generate that account's codes and use its saved Riot
  session, so only share with yourself or someone you trust.

## Network activity

Account data stays local. Sign-in features contact these services only for the
actions you trigger:

- `account.riotgames.com`, `auth.riotgames.com`, `api.account.riotgames.com`,
  and `authenticate.riotgames.com` for Riot login, MFA activation, session
  refresh, push registration, and QR sign-in.
- Google/Firebase endpoints for FCM device registration and listening
  (`android.clients.google.com`, `firebaseinstallations.googleapis.com`, and
  Riot's FCM sender `leagueconnect-1f13a`).
- `nominatim.openstreetmap.org` to resolve coordinates in login prompts to a
  place name; the prompt also offers a Google Maps link.
- GitHub's release API once per desktop launch for update notices.
- The default browser opens `https://account.riotgames.com/` from the official
  phone app setup guide in the Sign-in tab, map links from prompts, and the
  fixed GitHub release page when you choose **View release**.

Headless tooling runs and tests stay offline and make no network requests.

## Build and run

The repository root is a Cargo virtual workspace whose sole package is
[`rune/`](rune/README.md), with binary target `riot2fa-rune`. Root Cargo
commands build, run, and test the app.

Additional build requirements for the Sign-in tab: `protoc` (for
`fcm-push-listener`), NASM (for vendored OpenSSL on Windows and `aws-lc-rs`),
and a C toolchain. Optionally place Riot's Firebase API key in `.fcm_api_key`
at the repository root (gitignored) or export `RIOT2FA_FCM_API_KEY`; without it
push approval is unavailable but everything else builds.

```sh
export PATH="$HOME/.cargo/bin:$PATH"
cargo run --release
cargo build --release
./target/release/riot2fa-rune
cargo test
```

On Windows the built binary is `target\release\riot2fa-rune.exe`. To package it
as an installer, install Rune's packager at the revision pinned in
`rune/Cargo.toml`, then bundle the built binary:

```sh
cargo install --locked --git https://github.com/anomalyco/rune --rev <rev> rune-cli
rune bundle --manifest-path rune/Cargo.toml --target x86_64-pc-windows-msvc \
  --bin-path target/release/riot2fa-rune.exe --format win-setup --out-dir dist
```

At runtime the desktop app needs a persistent system credential store for the
vault key and, on Linux, a Secret Service provider over D-Bus plus a
StatusNotifierItem tray host for tray behavior; login needs Chrome, Edge, or Chromium,
and push approval needs the Firebase key baked in at build time. See
[`rune/README.md`](rune/README.md) for headless scenes, scripts, control keys,
tests, and limitations.

## Platforms and CI

CI is configured to build and test on Linux, Windows, and macOS, installing
NASM and `protoc` for the FCM/native dependencies. The release workflow builds
the Windows x86_64 release binary, passes the `RIOT2FA_FCM_API_KEY` repository
secret for push support, packages the installer, checks that it installs and
uninstalls, and publishes the installer and the portable binary on `v*` tags;
manual runs upload the build artifacts without publishing.
