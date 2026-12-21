use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use chromiumoxide::browser::{Browser, BrowserConfig};
use chromiumoxide::cdp::browser_protocol::network::Cookie;
use chromiumoxide::detection::{default_executable, DetectionOptions};
use chromiumoxide::Page;
use futures::StreamExt;
use rune::Waker;

use crate::riot_api::{Cookies, SSO_COOKIE_NAMES};

pub struct Session {
    pub cookies: Cookies,
    pub sso: Cookies,
    pub sso_expires: Option<i64>,
    pub csrf: String,
}

const SIGN_IN_TIMEOUT: Duration = Duration::from_secs(600);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoginStage {
    Opening,
    SigningIn,
    Linking,
    Cancelled,
}

#[derive(Clone)]
pub struct LoginProgress {
    stage: Arc<Mutex<LoginStage>>,
    waker: Arc<Mutex<Option<Waker>>>,
}

impl LoginProgress {
    pub fn new(waker: Arc<Mutex<Option<Waker>>>) -> Self {
        Self {
            stage: Arc::new(Mutex::new(LoginStage::Opening)),
            waker,
        }
    }

    pub fn stage(&self) -> LoginStage {
        *self.stage.lock().unwrap_or_else(|err| err.into_inner())
    }

    pub fn advance(&self, next: LoginStage) -> bool {
        {
            let mut stage = self.stage.lock().unwrap_or_else(|err| err.into_inner());
            if *stage == LoginStage::Cancelled {
                return false;
            }
            *stage = next;
        }
        let waker = self
            .waker
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .clone();
        if let Some(waker) = waker {
            waker();
        }
        true
    }

    pub fn cancel(&self) -> bool {
        let mut stage = self.stage.lock().unwrap_or_else(|err| err.into_inner());
        if *stage == LoginStage::Linking {
            return false;
        }
        *stage = LoginStage::Cancelled;
        true
    }
}

#[derive(Debug)]
pub enum LoginError {
    NoBrowser,
    TimedOut,
    Browser(String),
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
    "--window-size=520,840",
];

pub fn login(progress: &LoginProgress) -> Result<Option<Session>, LoginError> {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .map_err(|err| LoginError::Browser(err.to_string()))?;
    rt.block_on(login_async(progress, SIGN_IN_TIMEOUT))
}

fn chrome_executable() -> Option<PathBuf> {
    if let Ok(path) = std::env::var("RIOT2FA_CHROME") {
        if !path.is_empty() {
            return Some(path.into());
        }
    }
    #[cfg(target_os = "macos")]
    {
        for candidate in [
            "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
            "/Applications/Chromium.app/Contents/MacOS/Chromium",
        ] {
            if std::path::Path::new(candidate).exists() {
                return Some(candidate.into());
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
                return Some(candidate.into());
            }
        }
    }
    default_executable(DetectionOptions {
        msedge: true,
        unstable: false,
    })
    .ok()
}

async fn login_async(
    progress: &LoginProgress,
    timeout: Duration,
) -> Result<Option<Session>, LoginError> {
    let executable = chrome_executable().ok_or(LoginError::NoBrowser)?;
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let user_data =
        std::env::temp_dir().join(format!("riot2fa_pw_{}_{}", std::process::id(), stamp));
    let _ = std::fs::create_dir_all(&user_data);
    let result = run_browser(executable, &user_data, progress, timeout).await;
    let _ = std::fs::remove_dir_all(&user_data);
    result
}

async fn run_browser(
    executable: PathBuf,
    user_data: &Path,
    progress: &LoginProgress,
    timeout: Duration,
) -> Result<Option<Session>, LoginError> {
    let builder = BrowserConfig::builder()
        .with_head()
        .viewport(None::<chromiumoxide::handler::viewport::Viewport>)
        .disable_default_args()
        .args(STEALTH_ARGS.iter().copied())
        .chrome_executable(executable)
        .user_data_dir(user_data);
    #[cfg(not(windows))]
    let builder = builder.no_sandbox();
    let config = builder.build().map_err(LoginError::Browser)?;
    let (mut browser, mut handler) = Browser::launch(config)
        .await
        .map_err(|err| LoginError::Browser(err.to_string()))?;
    let mut handler_task = tokio::spawn(async move { while handler.next().await.is_some() {} });

    let cancelled = async {
        while progress.stage() != LoginStage::Cancelled {
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    };
    let result = tokio::select! {
        session = sign_in(&browser, progress) => session,
        _ = cancelled => Ok(None),
        _ = &mut handler_task => Ok(None),
        _ = tokio::time::sleep(timeout) => Err(LoginError::TimedOut),
    };

    if matches!(browser.try_wait(), Ok(None)) {
        let _ = tokio::time::timeout(Duration::from_secs(3), browser.close()).await;
    }
    if tokio::time::timeout(Duration::from_secs(3), browser.wait())
        .await
        .is_err()
    {
        let _ = browser.kill().await;
    }
    handler_task.abort();
    result
}

async fn open_page(browser: &Browser) -> Result<Page, LoginError> {
    let page = browser
        .new_page("about:blank")
        .await
        .map_err(|err| LoginError::Browser(err.to_string()))?;
    for other in browser.pages().await.unwrap_or_default() {
        if other.target_id() != page.target_id() {
            let _ = other.close().await;
        }
    }
    Ok(page)
}

async fn sign_in(
    browser: &Browser,
    progress: &LoginProgress,
) -> Result<Option<Session>, LoginError> {
    let page = open_page(browser).await?;
    let _ = page.evaluate_on_new_document(REMEMBER_JS).await;
    let _ = page.goto("https://account.riotgames.com/").await;
    progress.advance(LoginStage::SigningIn);

    loop {
        tokio::time::sleep(Duration::from_millis(1500)).await;
        let cookies = match page.get_cookies().await {
            Ok(cookies) => cookies,
            Err(_) if browser.get_page(page.target_id().clone()).await.is_err() => {
                return Ok(None);
            }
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
