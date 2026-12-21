use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use chromiumoxide::browser::{Browser, BrowserConfig};
use chromiumoxide::cdp::browser_protocol::network::Cookie;
use futures::StreamExt;

use crate::riot_api::{Cookies, SSO_COOKIE_NAMES};

pub struct Session {
    pub cookies: Cookies,
    pub sso: Cookies,
    pub sso_expires: Option<i64>,
    pub csrf: String,
}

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
    #[cfg(target_os = "macos")]
    {
        for candidate in [
            "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
            "/Applications/Chromium.app/Contents/MacOS/Chromium",
        ] {
            if std::path::Path::new(candidate).exists() {
                return Some(candidate.to_string());
            }
        }
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        for candidate in [
            "/usr/bin/chromium",
            "/usr/bin/google-chrome",
            "/usr/bin/chromium-browser",
            "/snap/bin/chromium",
        ] {
            if std::path::Path::new(candidate).exists() {
                return Some(candidate.to_string());
            }
        }
    }
    None
}

async fn login_async(
    cancelled: impl Fn() -> bool,
    timeout: Duration,
) -> Result<Option<Session>, String> {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let user_data =
        std::env::temp_dir().join(format!("riot2fa_pw_{}_{}", std::process::id(), stamp));
    let _ = std::fs::create_dir_all(&user_data);

    let mut builder = BrowserConfig::builder()
        .with_head()
        .viewport(None::<chromiumoxide::handler::viewport::Viewport>)
        .disable_default_args()
        .args(STEALTH_ARGS.iter().copied())
        .user_data_dir(&user_data);
    #[cfg(not(windows))]
    {
        builder = builder.no_sandbox();
    }
    if let Some(exe) = chrome_executable() {
        builder = builder.chrome_executable(exe);
    }
    let config = match builder.build() {
        Ok(config) => config,
        Err(err) => {
            let _ = std::fs::remove_dir_all(&user_data);
            return Err(err.to_string());
        }
    };

    let (mut browser, mut handler) = match Browser::launch(config).await {
        Ok(pair) => pair,
        Err(err) => {
            let _ = std::fs::remove_dir_all(&user_data);
            return Err(err.to_string());
        }
    };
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
    let page = browser
        .new_page("about:blank")
        .await
        .map_err(|e| e.to_string())?;
    let _ = page.evaluate_on_new_document(REMEMBER_JS).await;
    let _ = page.goto("https://account.riotgames.com/").await;

    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(1500)).await;
        if cancelled() {
            return Ok(None);
        }
        let cookies = match page.get_cookies().await {
            Ok(cookies) => cookies,
            Err(_) => continue,
        };
        let acc = jar_for_host(&cookies, "account.riotgames.com");
        let auth = jar_for_host(&cookies, "auth.riotgames.com");
        let signed_in = auth.get("ssid").is_some_and(|s| !s.is_empty())
            && acc.get("a12l-csrf-prod").is_some_and(|s| !s.is_empty());
        if signed_in {
            let mut sso = Cookies::new();
            for name in SSO_COOKIE_NAMES {
                if let Some(value) = auth.get(name) {
                    if !value.is_empty() {
                        sso.insert(name.to_string(), value.clone());
                    }
                }
            }
            let csrf = acc.get("a12l-csrf-prod").cloned().unwrap_or_default();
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
    let domain = cookie_domain.trim_start_matches('.');
    !domain.is_empty() && (host == domain || host.ends_with(&format!(".{domain}")))
}

fn jar_for_host(cookies: &[Cookie], host: &str) -> Cookies {
    let mut relevant: Vec<&Cookie> = cookies
        .iter()
        .filter(|cookie| domain_matches(&cookie.domain, host))
        .collect();
    relevant.sort_by_key(|cookie| cookie.domain.trim_start_matches('.').len());
    let mut jar = Cookies::new();
    for cookie in relevant {
        jar.insert(cookie.name.clone(), cookie.value.clone());
    }
    jar
}

fn cookie_expiry(cookies: &[Cookie], host: &str, name: &str) -> Option<i64> {
    for cookie in cookies {
        if cookie.name == name && domain_matches(&cookie.domain, host) {
            if cookie.expires > 0.0 {
                return Some(cookie.expires as i64);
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
        assert!(!domain_matches("", "auth.riotgames.com"));
    }
}
