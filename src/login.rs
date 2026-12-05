//! Riot login via a real Chromium driven over CDP (port of `patchright_login.py`).
//!
//! The user signs in in a visible browser; once the RSO session cookies appear
//! we hand them back. Detection is by polling the cookie jar only (never poking
//! the page), exactly like the original.
//!
//! ## Patchright-style stealth
//!
//! The original uses Patchright (a stealth Playwright fork) to get past
//! hCaptcha's bot detection. What Patchright and undetected-chromedriver
//! actually defeat is **CDP- and flag-level fingerprinting**, not JS
//! fingerprints — so that is what we reproduce here, within what chromiumoxide
//! allows (see [`login_async`] for the details):
//!
//! * We never emit `Runtime.enable` — the single biggest CDP tell, and the one
//!   Patchright is built to hide. chromiumoxide only enables the Runtime domain
//!   when you call [`Page::evaluate`]; this flow never does.
//! * We drop the automation launch flags (`--enable-automation` et al.) and add
//!   `--disable-blink-features=AutomationControlled`, so `navigator.webdriver`
//!   reports `false` natively.
//! * We send no viewport emulation and keep the browser's real User-Agent.
//!
//! What remains (removable only by forking chromiumoxide, which is out of
//! scope): the handler still sends `Target.setAutoAttach`, `Log.enable` and
//! `Performance.enable` per target. These are far weaker signals than
//! `Runtime.enable` or the automation flags.

use std::time::{Duration, Instant};

use chromiumoxide::browser::{Browser, BrowserConfig};
use chromiumoxide::cdp::browser_protocol::network::Cookie;
use futures::StreamExt;
use serde_json::Value;

use crate::riot_api::{Cookies, SSO_COOKIE_NAMES};

/// A captured signed-in session.
pub struct Session {
    pub cookies: Cookies,
    pub sso: Cookies,
    pub sso_expires: Option<i64>,
    pub csrf: String,
}

// Tick "Stay signed in" with a real click so Riot issues a persistent ssid.
const REMEMBER_JS: &str = r#"
(() => {
  if (window.top !== window || window.__rso_remember) return;
  window.__rso_remember = true;
  let tries = 0;
  const timer = setInterval(() => {
    if (tries >= 40) return clearInterval(timer);
    const el = document.getElementById('rememberme');
    if (!el || el.checked) return;
    if (el.closest('[data-testid="mfa-rememberme-checkbox"]')) return;
    tries++;
    el.click();
  }, 500);
})();
"#;

/// Chromium launch flags for a believable, non-automated browser.
///
/// This is the stock puppeteer/chromiumoxide flag set with the automation tells
/// removed — `--enable-automation` (which adds the "controlled by automated
/// software" infobar and flips `navigator.webdriver` to `true`),
/// `--enable-blink-features=IdleDetection`, and `--disable-extensions` (real
/// browsers have extensions) — and `--disable-blink-features=AutomationControlled`
/// added, which is exactly how undetected-chromedriver and Patchright present a
/// clean browser.
const STEALTH_ARGS: &[&str] = &[
    "--disable-background-networking",
    "--enable-features=NetworkService,NetworkServiceInProcess",
    "--disable-background-timer-throttling",
    "--disable-backgrounding-occluded-windows",
    "--disable-breakpad",
    "--disable-client-side-phishing-detection",
    "--disable-component-extensions-with-background-pages",
    "--disable-default-apps",
    "--disable-dev-shm-usage",
    "--disable-features=TranslateUI",
    "--disable-hang-monitor",
    "--disable-ipc-flooding-protection",
    "--disable-popup-blocking",
    "--disable-prompt-on-repost",
    "--disable-renderer-backgrounding",
    "--disable-sync",
    "--force-color-profile=srgb",
    "--metrics-recording-only",
    "--no-first-run",
    "--no-default-browser-check",
    "--password-store=basic",
    "--use-mock-keychain",
    "--lang=en-US",
    "--disable-blink-features=AutomationControlled",
];

/// Blocking login: opens the browser, waits for sign-in, returns the session.
/// `Ok(None)` means the user closed the browser or it timed out.
pub fn login(cancelled: impl Fn() -> bool + Send + 'static) -> Result<Option<Session>, String> {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    rt.block_on(login_async(cancelled, Duration::from_secs(600)))
}

fn chrome_executable() -> Option<String> {
    if let Ok(path) = std::env::var("RIOT2FA_CHROME") {
        if !path.is_empty() {
            return Some(path);
        }
    }
    #[cfg(not(windows))]
    for c in ["/usr/bin/chromium", "/usr/bin/google-chrome", "/usr/bin/chromium-browser"] {
        if std::path::Path::new(c).exists() {
            return Some(c.to_string());
        }
    }
    None
}

async fn login_async(
    cancelled: impl Fn() -> bool,
    timeout: Duration,
) -> Result<Option<Session>, String> {
    let user_data = std::env::temp_dir().join(format!("riot2fa_pw_{}", std::process::id()));
    let _ = std::fs::create_dir_all(&user_data);

    // Launch a real, headful Chromium that looks like a user's browser rather
    // than an automated one (see the module docs for why this is the part that
    // matters). `disable_default_args` lets us replace chromiumoxide's launch
    // flags — which include the tell-tale `--enable-automation` — with a clean
    // set, and `viewport(None)` stops it sending `Emulation.setDeviceMetricsOverride`
    // (the Python uses `no_viewport=True` for the same reason).
    let mut builder = BrowserConfig::builder()
        .with_head()
        .viewport(None::<chromiumoxide::handler::viewport::Viewport>)
        .disable_default_args()
        .args(STEALTH_ARGS.iter().copied())
        .user_data_dir(&user_data);
    // Real users — and the Windows build this targets — run a sandboxed browser.
    // Only drop the sandbox where the environment needs it (Linux containers /
    // CI), never on Windows, so the shipped app stays both sandboxed and quiet.
    #[cfg(not(windows))]
    {
        builder = builder.no_sandbox();
    }
    if let Some(exe) = chrome_executable() {
        builder = builder.chrome_executable(exe);
    }
    let config = builder.build()?;

    let (mut browser, mut handler) = Browser::launch(config).await.map_err(|e| e.to_string())?;
    let handler_task = tokio::spawn(async move { while handler.next().await.is_some() {} });

    let result = run_flow(&browser, &cancelled, timeout).await;

    let _ = browser.close().await;
    handler_task.abort();
    let _ = std::fs::remove_dir_all(&user_data);
    result
}

async fn run_flow(
    browser: &Browser,
    cancelled: &impl Fn() -> bool,
    timeout: Duration,
) -> Result<Option<Session>, String> {
    let page = browser.new_page("about:blank").await.map_err(|e| e.to_string())?;
    let _ = page.evaluate_on_new_document(REMEMBER_JS).await;
    let _ = page.goto("https://account.riotgames.com/").await;

    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(1500)).await;
        if cancelled() {
            return Ok(None);
        }
        let cookies = match page.get_cookies().await {
            Ok(c) => c,
            Err(_) => continue,
        };
        let acc = jar_for_host(&cookies, "account.riotgames.com");
        let auth = jar_for_host(&cookies, "auth.riotgames.com");
        // ssid = RSO auth done; a12l-csrf-prod = account session live.
        let signed_in = auth.get("ssid").and_then(Value::as_str).is_some_and(|s| !s.is_empty())
            && acc.get("a12l-csrf-prod").and_then(Value::as_str).is_some_and(|s| !s.is_empty());
        if signed_in {
            let mut sso = Cookies::new();
            for name in SSO_COOKIE_NAMES {
                if let Some(v) = auth.get(name).and_then(Value::as_str) {
                    if !v.is_empty() {
                        sso.insert(name.to_string(), Value::String(v.to_string()));
                    }
                }
            }
            let csrf = acc
                .get("a12l-csrf-prod")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            return Ok(Some(Session {
                cookies: acc,
                sso,
                sso_expires: cookie_expiry(&cookies, "auth.riotgames.com", "ssid"),
                csrf,
            }));
        }
    }
    Ok(None)
}

fn domain_matches(cookie_domain: &str, host: &str) -> bool {
    let d = cookie_domain.trim_start_matches('.');
    !d.is_empty() && (host == d || host.ends_with(&format!(".{d}")))
}

/// Build a name→value jar for `host`; when several cookies share a name the one
/// on the more specific (longer) domain wins, matching the Python sort.
fn jar_for_host(cookies: &[Cookie], host: &str) -> Cookies {
    let mut relevant: Vec<&Cookie> =
        cookies.iter().filter(|c| domain_matches(&c.domain, host)).collect();
    relevant.sort_by_key(|c| c.domain.trim_start_matches('.').len());
    let mut jar = Cookies::new();
    for c in relevant {
        jar.insert(c.name.clone(), Value::String(c.value.clone()));
    }
    jar
}

/// Unix expiry of cookie `name` for `host`; None for a session cookie.
fn cookie_expiry(cookies: &[Cookie], host: &str, name: &str) -> Option<i64> {
    for c in cookies {
        if c.name == name && domain_matches(&c.domain, host) {
            let expires = c.expires;
            if expires > 0.0 {
                return Some(expires as i64);
            }
            return None;
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cookie(name: &str, value: &str, domain: &str, expires: f64) -> Cookie {
        use chromiumoxide::cdp::browser_protocol::network::{CookiePriority, CookieSourceScheme};
        Cookie::builder()
            .name(name)
            .value(value)
            .domain(domain)
            .path("/")
            .expires(expires)
            .size(0i64)
            .http_only(false)
            .secure(true)
            .session(expires <= 0.0)
            .priority(CookiePriority::Medium)
            .source_scheme(CookieSourceScheme::Secure)
            .source_port(443i64)
            .build()
            .unwrap()
    }

    #[test]
    fn jar_prefers_more_specific_domain() {
        let cookies = vec![
            cookie("ssid", "broad", "riotgames.com", 123.0),
            cookie("ssid", "specific", "auth.riotgames.com", 123.0),
        ];
        let jar = jar_for_host(&cookies, "auth.riotgames.com");
        assert_eq!(jar["ssid"], "specific");
    }

    #[test]
    fn session_cookie_has_no_expiry() {
        let cookies = vec![cookie("ssid", "v", "auth.riotgames.com", -1.0)];
        assert_eq!(cookie_expiry(&cookies, "auth.riotgames.com", "ssid"), None);
        let persistent = vec![cookie("ssid", "v", "auth.riotgames.com", 1_800_000_000.0)];
        assert_eq!(
            cookie_expiry(&persistent, "auth.riotgames.com", "ssid"),
            Some(1_800_000_000)
        );
    }

    #[test]
    fn domain_matching() {
        assert!(domain_matches(".riotgames.com", "auth.riotgames.com"));
        assert!(domain_matches("auth.riotgames.com", "auth.riotgames.com"));
        assert!(!domain_matches("other.com", "auth.riotgames.com"));
    }
}
