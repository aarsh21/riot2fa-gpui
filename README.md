# Riot 2FA

Riot 2FA is a local desktop authenticator for Riot accounts, built with
[Rune](https://github.com/anomalyco/rune). It is the default application in this
repository and lives in the sole workspace package under [`rune/`](rune/README.md).

## What it does

- Lists saved accounts with live 6-digit HMAC-SHA256 TOTP codes, a countdown,
  and a 30-second progress bar.
- Masks codes until you reveal them; copy actions verify clipboard results
  before reporting success, and secrets use bounded auto-clearing clipboard
  writes.
- Adds accounts manually from a Base32 secret or `otpauth://totp` link, imports
  `RIOT2FA1-…` share codes, exports share codes with an explicit warning, and
  requires confirmation before removing an account.
- Encrypts saved accounts with AES-256-GCM in
  `<platform config dir>/Riot2FA-Rune/accounts.json`, using a random key kept in
  the system credential store (macOS Keychain, Windows Credential Manager, or
  Linux Secret Service over D-Bus). Only an existing plaintext Rune vault is
  migrated automatically; the previous app's `Riot2FA/accounts.json` is never
  read or changed.
- Includes native tray controls (Show, Hide, Quit) and closes the window to the
  tray while a tray host is shown. If no tray host is available, closing quits
  instead of hiding the app where it cannot be reopened.
- Includes a **Riot Mobile** tab that links to the Riot Account page and
  explains the official phone-only handoff.
- Checks GitHub once per desktop launch for the latest stable release. The
  check sends no account data, fails silently when offline, and only offers a
  **View release** link to the official GitHub release page; it never downloads
  or installs updates. Headless runs make no release check and stay offline.

## Storage, keyring, and recovery

- Vault path: `<platform config dir>/Riot2FA-Rune/accounts.json`. On Linux that
  is `$XDG_CONFIG_HOME/Riot2FA-Rune/accounts.json`, falling back to
  `~/.config/Riot2FA-Rune/accounts.json`.
- Accounts are encrypted with AES-256-GCM. Only `name` and `seed` are stored
  inside the ciphertext; the file contains format metadata, a random nonce, and
  ciphertext. Writes are atomic, and on Unix the directory is `0700` and the
  file is `0600`.
- The 32-byte vault key is stored in the system credential store under service
  `com.riot2fa.rune.vault` and account `vault-key-v1`. Desktop use requires a
  persistent, unlocked keyring: macOS Keychain, Windows Credential Manager, or a
  Linux Secret Service provider over the D-Bus session bus (GNOME Keyring,
  KWallet, KeePassXC, and similar). Ephemeral stores and
  `RUNE_CREDENTIALS=memory` are refused.
- On first load of an existing plaintext Rune vault, the app validates the
  accounts, gets or creates the keyring key, and atomically replaces the file
  with the encrypted vault. If keyring access, key creation, encryption, or
  writing fails, the original file is left unchanged. Automatic migration
  applies only to the Rune vault file; the previous GPUI/Python
  `Riot2FA/accounts.json` is never read, imported, migrated, or modified.
- Recovery: if the vault cannot be loaded (locked, missing, or invalid key;
  tampered, corrupt, or unsupported file; invalid accounts), the app shows the
  error, disables add/import, and never overwrites the file. Unlock or restore
  the system credential store and use **Try again**. There is no password-based
  recovery key: if the credential-store key is lost, the encrypted file cannot
  be decrypted by the app. Accounts can be restored from previously exported
  `RIOT2FA1-…` share codes into a fresh vault by closing the app, moving the
  unreadable `accounts.json` aside, restarting, and importing the codes. Failed
  saves leave the vault file and the in-memory list unchanged.

## Riot Mobile setup (phone only)

Desktop TOTP codes and Riot Mobile are separate. The Riot Mobile tab does not
activate, enroll, or approve anything on your behalf. Use Riot's official phone
app:

1. Open <https://account.riotgames.com/> in your default browser and sign in.
2. Enable email-based multi-factor authentication first; Riot requires this
   before Riot Mobile can be activated.
3. Install the official Riot Mobile app on your phone and sign in with the same
   Riot account.
4. On the Riot Account page, find Riot Mobile under Multi-factor authentication
   and choose **Activate**.
5. Scan the QR code shown by Riot with the official Riot Mobile app on your
   phone. The phone becomes your authenticator for sign-in approvals.

Riot 2FA never reads Riot Mobile's QR code or enrolls on your behalf. It has no
Riot authentication automation, session access, private API calls, phone
emulation, push listener, QR capture, QR approval, or bypass. Account data stays
local and is never synced. The only browser actions are opening the Riot
Account page in your default browser and opening the fixed GitHub release page
when you choose **View release**. For desktop codes, add a compatible Base32
secret or `otpauth://totp` link manually under Codes.

## Build and run

The repository root is a Cargo virtual workspace whose sole package is
[`rune/`](rune/README.md), with binary target `riot2fa-rune`. Root Cargo
commands build, run, and test the app.

```sh
export PATH="$HOME/.cargo/bin:$PATH"
cargo run --release
cargo build --release
./target/release/riot2fa-rune
cargo test
```

On Windows the built binary is `target\release\riot2fa-rune.exe`.

The first build fetches the pinned Rune revision and crates; `Cargo.lock` is
committed at the repository root. Runtime needs a persistent system credential
store for the vault key and, on Linux, a Secret Service provider over D-Bus plus
a StatusNotifierItem tray host for tray behavior; see
[`rune/README.md`](rune/README.md) for details. The GitHub release check is
optional at runtime and silently does nothing when offline.

For headless scenes, scripts, keyboard shortcuts, control keys, storage details,
tests, and limitations, see [`rune/README.md`](rune/README.md).

## Platforms and CI

CI is configured to build and test on Linux, Windows, and macOS. The release
workflow builds the Windows x86_64 release binary (`riot2fa-rune.exe`); pushes
of `v*` tags publish that binary to a GitHub Release, while manual runs upload
the build artifact without publishing.

The Linux release build has been run on an isolated X11 display. Native macOS
and Windows desktop runs have not been exercised in this environment. The
Linux-gated platform-config UI tests are Linux-only because they redirect
`XDG_CONFIG_HOME`; the other tests run on macOS and Windows as well, except for
one Unix-only vault permission test.
