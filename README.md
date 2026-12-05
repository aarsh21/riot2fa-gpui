# Riot 2FA (Rust + GPUI)

A Rust/GPUI rewrite of [Askin242/RiotGames-Mobile-2FA-Bypass](https://github.com/Askin242/RiotGames-Mobile-2FA-Bypass):
a desktop authenticator that shows live Riot Mobile 2FA codes for several Riot accounts.

## What it does

- Lists every saved account with its live 6-digit code (HMAC-SHA256, 30 s), a countdown and a progress bar.
- Hides codes until you hover a card; click a code to copy it.
- Per-account menu: View Seed, Copy Seed, Share Account, Remove (with confirmation).
- **Add manually**: account name plus a base32 secret or an `otpauth://` link.
- **Import**: paste a `RIOT2FA1-…` share code.
- **Add via Riot login**: opens a Chromium window (over CDP), waits for you to sign in, then
  enables Riot Mobile MFA and registers this app as the push device.
- **Push login approval**: listens on Firebase Cloud Messaging as the Riot Mobile app; a new login
  attempt raises an Allow / Refuse prompt with the attempt's account, location and time.
- **QR code sign-in**: captures a QR code off the screen, lets you pick which saved account to use,
  then approves the sign-in with that account's session.
- **Auto-update**: checks GitHub releases on launch and offers to download a newer version.
- **Single instance**: a second launch focuses the running window instead of opening another.

## Compatible with the Python app

- Same data file: `%APPDATA%\Riot2FA\accounts.json` on Windows (`~/.config/Riot2FA/` on Linux),
  so accounts you already added in the Python app show up here. Fields this version does not use
  (`sso`, `sso_expires`, `access_token`, …) are kept when it saves.
- Same share-code format, so codes work in both directions.

## Stealth login

The original uses Patchright (a stealth Playwright fork) to get the Riot sign-in page past hCaptcha's
bot detection. This port reproduces the part that actually matters — **CDP- and flag-level
fingerprinting**, not JS fingerprint spoofing (see `src/login.rs`):

- It **never sends `Runtime.enable`**, the single biggest CDP tell and the one Patchright is built to
  hide. chromiumoxide only enables the Runtime domain when you call `page.evaluate`; the login flow
  uses `addScriptToEvaluateOnNewDocument` and cookie reads only.
- It drops the automation launch flags (`--enable-automation`, …) and adds
  `--disable-blink-features=AutomationControlled`, so `navigator.webdriver` reports `false` natively.
- It sends no viewport emulation (`Emulation.setDeviceMetricsOverride`) and keeps the browser's real,
  current User-Agent.

Verified against [bot.sannysoft.com](https://bot.sannysoft.com): every detection row passes —
WebDriver *missing (passed)*, Chrome *present*, plugins present, real Chrome UA. hCaptcha can still
present an interactive challenge, which the user solves in the window; full end-to-end confirmation
needs a real Riot account.

## Caveats

- **No system tray.** GPUI has no tray support, so the app has no tray icon or minimise-to-tray;
  closing the window quits. Everything else (background push listening while the window is open,
  single instance, auto-update) works.

## Download

Prebuilt **Windows** binaries are on the [Releases](https://github.com/aarsh21/riot2fa-gpui/releases)
page (`riot2fa-windows-x86_64.exe`, built on CI). Linux and macOS: build from source below.

## Build

```sh
cargo build --release
./target/release/riot2fa      # riot2fa.exe on Windows
cargo test                    # TOTP, storage and share-code tests
```

GPUI is pinned to Zed tag `v1.31.0`. On Linux, `gpui_platform` needs its `wayland`/`x11` features
(set in `Cargo.toml`); without them the window opens but never draws.
