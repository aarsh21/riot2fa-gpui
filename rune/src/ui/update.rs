
use std::cmp::Ordering;
use std::time::Duration;

use rune::{Latest, Tx, Waker};
use semver::{BuildMetadata, Version};
use serde::Deserialize;

use super::state::{State, ToastKind};

const LATEST_RELEASE_API: &str =
    "https://api.github.com/repos/aarsh21/riot2fa-gpui/releases/latest";
pub const RELEASES_URL: &str = "https://github.com/aarsh21/riot2fa-gpui/releases/latest";
const USER_AGENT: &str = concat!("riot2fa-rune/", env!("CARGO_PKG_VERSION"));
const REQUEST_TIMEOUT: Duration = Duration::from_secs(6);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(3);
const MAX_RESPONSE_BYTES: u64 = 64 * 1024;
const MAX_RESPONSE_HEADER_BYTES: usize = 16 * 1024;

#[derive(Deserialize)]
struct LatestRelease {
    tag_name: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
}

#[derive(Default)]
pub struct UpdateState {
    started: bool,
    release: Latest<String>,
    available: Option<String>,
}

impl UpdateState {
    pub fn start_for_desktop(&mut self) {
        if self.started || cfg!(test) || rune::is_headless() {
            return;
        }
        self.started = true;
        self.release.request_opt((), |_| {
            fetch_latest_json()
                .and_then(|body| evaluate_release(env!("CARGO_PKG_VERSION"), &body))
        });
    }

    pub fn set_waker(&self, waker: Waker) {
        self.release.set_waker(waker);
    }

    pub fn available(&self) -> Option<&str> {
        self.available.as_deref()
    }

    pub fn poll(&mut self) -> bool {
        let Some(version) = self.release.take() else {
            return false;
        };
        self.available = Some(version);
        true
    }

    pub fn preview(&mut self, version: &str) {
        self.available = Some(version.to_string());
    }
}

pub fn open_release_page(state: &mut State, tx: &mut Tx) {
    let fallback = format!("Couldn't open your browser. Visit {RELEASES_URL} manually.");
    let in_callback = fallback.clone();
    let result = tx.open_url_then(RELEASES_URL, move |state: &mut State, result, _| {
        if result.is_err() {
            state.show_toast(ToastKind::Error, in_callback);
        }
    });
    if result.is_err() {
        state.show_toast(ToastKind::Error, fallback);
    }
}

fn fetch_latest_json() -> Option<String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .https_only(true)
        .max_redirects(0)
        .max_response_header_size(MAX_RESPONSE_HEADER_BYTES)
        .timeout_global(Some(REQUEST_TIMEOUT))
        .timeout_connect(Some(CONNECT_TIMEOUT))
        .build()
        .into();
    let mut response = agent
        .get(LATEST_RELEASE_API)
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .header("User-Agent", USER_AGENT)
        .call()
        .ok()?;
    if response.status().as_u16() != 200 {
        return None;
    }
    response
        .body_mut()
        .with_config()
        .limit(MAX_RESPONSE_BYTES)
        .read_to_string()
        .ok()
}

fn evaluate_release(current_version: &str, body: &str) -> Option<String> {
    let current = Version::parse(current_version).ok()?;
    let release: LatestRelease = serde_json::from_str(body).ok()?;
    if release.draft || release.prerelease {
        return None;
    }
    let tag = release.tag_name.trim();
    let tag = tag.strip_prefix(['v', 'V']).unwrap_or(tag);
    let mut candidate = Version::parse(tag).ok()?;
    if !candidate.pre.is_empty() || candidate.cmp_precedence(&current) != Ordering::Greater {
        return None;
    }
    candidate.build = BuildMetadata::EMPTY;
    Some(candidate.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_comparison_uses_semver_precedence() {
        assert_eq!(
            evaluate_release("2.1.8", r#"{"tag_name":"v2.1.9"}"#).as_deref(),
            Some("2.1.9")
        );
        assert_eq!(
            evaluate_release("2.1.9", r#"{"tag_name":"2.1.10"}"#).as_deref(),
            Some("2.1.10")
        );
        assert_eq!(
            evaluate_release("2.1.8", r#"{"tag_name":"v3.0.0"}"#).as_deref(),
            Some("3.0.0")
        );
        assert_eq!(
            evaluate_release("2.1.8", r#"{"tag_name":"2.1.9+ci.5"}"#).as_deref(),
            Some("2.1.9")
        );
        assert_eq!(
            evaluate_release("2.1.8+local", r#"{"tag_name":"v2.1.8+remote"}"#),
            None
        );
        assert_eq!(
            evaluate_release("2.1.8", r#"{"tag_name":"v2.1.8"}"#),
            None
        );
        assert_eq!(
            evaluate_release("2.1.8", r#"{"tag_name":"v2.1.7"}"#),
            None
        );
        assert_eq!(
            evaluate_release("2.1.8", r#"{"tag_name":"v2.1.8.1"}"#),
            None
        );
        assert_eq!(
            evaluate_release("2.1.8", r#"{"tag_name":"2.1"}"#),
            None
        );
    }

    #[test]
    fn only_newer_stable_release_is_offered() {
        let newer = r#"{"tag_name":"v2.2.0","draft":false,"prerelease":false,"html_url":"https://evil.example/download","assets":[{"browser_download_url":"https://evil.example/setup.exe"}]}"#;
        assert_eq!(
            evaluate_release("2.1.8", newer).as_deref(),
            Some("2.2.0")
        );
        assert_eq!(
            evaluate_release("2.1.8", r#"{"tag_name":"v2.2.0","draft":true}"#),
            None
        );
        assert_eq!(
            evaluate_release("2.1.8", r#"{"tag_name":"v2.2.0","prerelease":true}"#),
            None
        );
        assert_eq!(
            evaluate_release("2.1.8", r#"{"tag_name":"v2.2.0-rc.1"}"#),
            None
        );
        assert_eq!(
            RELEASES_URL,
            "https://github.com/aarsh21/riot2fa-gpui/releases/latest"
        );
    }

    #[test]
    fn failed_or_invalid_release_check_offers_nothing() {
        assert!(REQUEST_TIMEOUT <= Duration::from_secs(10));
        assert!(CONNECT_TIMEOUT <= Duration::from_secs(5));
        assert!(MAX_RESPONSE_BYTES <= 64 * 1024);
        assert_eq!(evaluate_release("2.1.8", ""), None);
        assert_eq!(evaluate_release("2.1.8", "not json"), None);
        assert_eq!(evaluate_release("2.1.8", "[]"), None);
        assert_eq!(evaluate_release("2.1.8", r#"{"body":"missing tag"}"#), None);
        assert_eq!(
            evaluate_release("not-semver", r#"{"tag_name":"v2.2.0"}"#),
            None
        );

        let mut state = UpdateState::default();
        state.release.request_opt((), |_| None);
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while state.release.is_busy() {
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(!state.poll());
        assert!(state.available().is_none());
    }

    #[test]
    fn landed_release_wakes_through_setup_waker() {
        let mut state = UpdateState::default();
        let woke = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let signal = woke.clone();
        state.set_waker(std::sync::Arc::new(move || {
            signal.store(true, std::sync::atomic::Ordering::SeqCst);
        }));
        state
            .release
            .request_opt((), |_| Some("2.2.0".to_string()));
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while !woke.load(std::sync::atomic::Ordering::SeqCst) {
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(state.poll());
        assert_eq!(state.available(), Some("2.2.0"));
    }

    #[test]
    fn headless_and_test_builds_never_start_a_check() {
        let mut state = UpdateState::default();
        state.start_for_desktop();
        assert!(!state.started);
        assert!(!state.release.is_busy());
        assert!(state.available().is_none());

        state.preview("2.2.0");
        assert_eq!(state.available(), Some("2.2.0"));
    }
}
