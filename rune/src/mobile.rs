use std::time::{Duration, SystemTime, UNIX_EPOCH};

use chrono::{Local, TimeZone};
use serde_json::Value;

use crate::fcm::{Push, TokenHandle};
use crate::login::{self, LoginError, LoginProgress, LoginStage};
use crate::riot_api::{self, Cookies, RiotError};
use crate::vault::Account;

const PUSH_TTL_SECONDS: f64 = 180.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlowAction {
    RetryLogin,
    AddWithLogin,
    ScanAgain,
    OpenRiotAccount,
}

impl FlowAction {
    pub fn label(self) -> &'static str {
        match self {
            FlowAction::RetryLogin => "Try again",
            FlowAction::AddWithLogin => "Add with Riot login",
            FlowAction::ScanAgain => "Scan again",
            FlowAction::OpenRiotAccount => "Open Riot Account",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FlowError {
    pub title: String,
    pub message: String,
    pub details: Option<String>,
    pub action: Option<FlowAction>,
}

impl FlowError {
    pub fn new(title: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            message: message.into(),
            details: None,
            action: None,
        }
    }

    pub fn with_details(
        title: impl Into<String>,
        message: impl Into<String>,
        details: impl Into<String>,
    ) -> Self {
        Self {
            title: title.into(),
            message: message.into(),
            details: Some(details.into()),
            action: None,
        }
    }

    pub fn with_action(mut self, action: FlowAction) -> Self {
        self.action = Some(action);
        self
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionUpdate {
    pub sso: Cookies,
    pub access_token: String,
}

impl SessionUpdate {
    pub fn apply(&self, account: &mut Account) {
        account.sso = Some(self.sso.clone());
        account.access_token = Some(self.access_token.clone());
    }
}

pub type Approvals = Result<(), String>;

pub enum LoginOutcome {
    Cancelled,
    Error(FlowError),
    Success {
        account: Account,
        name: String,
        warn: Option<String>,
        approvals: Approvals,
    },
}

pub struct PushRegisterOutcome {
    pub index: usize,
    pub name: String,
    pub session_update: Option<SessionUpdate>,
    pub approvals: Approvals,
}

pub enum QrScanOutcome {
    Decoded { suuid: String, cluster: String },
    NotRiot { decoded: Option<String> },
    CaptureError(String),
}

pub struct QrInfoData {
    pub account_index: usize,
    pub name: String,
    pub suuid: String,
    pub cluster: String,
    pub token: String,
    pub geo: Option<(String, String)>,
    pub time: Option<String>,
}

pub struct QrInfoOutcome {
    pub account_index: usize,
    pub session_update: Option<SessionUpdate>,
    pub result: Result<QrInfoData, FlowError>,
}

pub struct QrApproveOutcome {
    pub name: String,
    pub result: Result<(), FlowError>,
}

pub enum MfaResponseOutcome {
    Answered { approved: bool },
    Expired,
    Failed(String),
}

pub struct GeocodeOutcome {
    pub id: u64,
    pub text: String,
}

pub fn background_allowed() -> bool {
    !cfg!(test) && !rune::is_headless()
}

pub fn now_wall_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

pub fn now_secs() -> f64 {
    now_wall_ms() as f64 / 1000.0
}

fn riot_flow_error(title: &str, err: &RiotError) -> FlowError {
    FlowError::with_details(title, err.to_string(), err.describe())
}

fn register_push(
    access_token: Option<&str>,
    puuid: Option<&str>,
    token: &TokenHandle,
) -> Approvals {
    if !puuid.is_some_and(|value| !value.is_empty()) {
        return Err("Riot didn't return this account's ID.".to_string());
    }
    let Some(access) = access_token.filter(|value| !value.is_empty()) else {
        return Err("Riot didn't return an access token for this account.".to_string());
    };
    let Some(fcm_token) = token
        .wait_for_token(Duration::from_secs(30))
        .filter(|value| !value.is_empty())
    else {
        return Err("This app isn't connected to Riot's push service.".to_string());
    };
    riot_api::register_mfa_push_device(access, &fcm_token)
        .map_err(|err| format!("Riot didn't register this device: {err}"))
}

fn login_flow_error(err: LoginError) -> FlowError {
    match err {
        LoginError::NoBrowser => FlowError::new(
            "No supported browser",
            "Riot login opens in Chrome, Edge, or Chromium. Install one of them, then try again.",
        ),
        LoginError::TimedOut => FlowError::new(
            "Sign-in timed out",
            "The sign-in window was open for 10 minutes without a finished sign-in. Nothing changed on your Riot account.",
        ),
        LoginError::Browser(details) => FlowError::with_details(
            "Couldn't open the sign-in window",
            "The browser didn't start. Nothing changed on your Riot account.",
            details,
        ),
    }
    .with_action(FlowAction::RetryLogin)
}

pub fn run_login(progress: &LoginProgress, fcm_token: TokenHandle) -> LoginOutcome {
    let session = match login::login(progress) {
        Ok(Some(session)) => session,
        Ok(None) => return LoginOutcome::Cancelled,
        Err(err) => return LoginOutcome::Error(login_flow_error(err)),
    };
    if !progress.advance(LoginStage::Linking) {
        return LoginOutcome::Cancelled;
    }
    let incomplete = |details: &str| {
        LoginOutcome::Error(
            FlowError::with_details(
                "Couldn't finish signing in",
                "Riot signed you in, but this app couldn't read the session. Nothing changed on your Riot account.",
                details,
            )
            .with_action(FlowAction::RetryLogin),
        )
    };
    if session.cookies.is_empty() {
        return incomplete("The session cookies were empty.");
    }
    let csrf =
        riot_api::fetch_new_csrf_token(&session.cookies).unwrap_or_else(|_| session.csrf.clone());
    if csrf.is_empty() {
        return incomplete("The CSRF token was empty.");
    }

    let (name, puuid) = match riot_api::fetch_account_user(&session.cookies, &csrf) {
        Ok(user) => (
            riot_api::riot_id_from_user(&user),
            riot_api::puuid_from_user(&user),
        ),
        Err(_) => ("Unknown".to_string(), None),
    };

    if let Ok(factors) = riot_api::fetch_mfa_factors(&session.cookies, &csrf) {
        if !riot_api::is_email_mfa_enabled(&factors) {
            return LoginOutcome::Error(
                FlowError::new(
                    "Turn on email codes first",
                    "Riot needs email codes before it allows an authenticator. On your Riot Account page, turn them on under Multi-factor authentication, then add the account again.",
                )
                .with_action(FlowAction::OpenRiotAccount),
            );
        }
    }

    let seed = match riot_api::enable_mfa(&session.cookies, &csrf) {
        Ok(seed) => seed,
        Err(err) => {
            return LoginOutcome::Error(
                riot_flow_error("Couldn't turn on 2FA", &err).with_action(FlowAction::RetryLogin),
            )
        }
    };

    let mut account = Account::new(name.clone(), seed.clone());
    account.puuid = puuid.clone();
    let mut access_token = None;
    let mut sso = session.sso;
    if sso.get("ssid").is_some_and(|value| !value.is_empty()) {
        if let Ok(Some(token)) = riot_api::mint_access_token(&mut sso) {
            access_token = Some(token.clone());
            account.access_token = Some(token);
        }
        account.sso = Some(sso);
        account.sso_expires = session.sso_expires;
    }

    let warn = access_token.as_deref().and_then(|token| {
        riot_api::verify_mfa(token, &seed)
            .err()
            .map(|err| format!("Riot didn't accept a test code: {err}. The account is saved."))
    });

    let approvals = register_push(access_token.as_deref(), puuid.as_deref(), &fcm_token);
    LoginOutcome::Success {
        account,
        name,
        warn,
        approvals,
    }
}

pub fn session_is_scoped(account: &Account) -> bool {
    account.sso.is_some() && account.sso_expires.is_none()
}

pub fn register_push_for_account(
    index: usize,
    name: String,
    account: &Account,
    fcm_token: TokenHandle,
) -> PushRegisterOutcome {
    let Some(puuid) = account.puuid.as_deref().filter(|value| !value.is_empty()) else {
        return PushRegisterOutcome {
            index,
            name,
            session_update: None,
            approvals: Err("Riot didn't return this account's ID.".to_string()),
        };
    };
    let mut sso = account.sso.clone().unwrap_or_default();
    let mut session_update = None;
    let mut access = None;
    if sso.get("ssid").is_some_and(|value| !value.is_empty()) {
        if let Ok(Some(token)) = riot_api::mint_access_token(&mut sso) {
            session_update = Some(SessionUpdate {
                sso: sso.clone(),
                access_token: token.clone(),
            });
            access = Some(token);
        }
    }
    if access.is_none() {
        if let Some(cached) = account
            .access_token
            .as_deref()
            .filter(|token| riot_api::is_valid_jwt(token))
        {
            access = Some(cached.to_string());
        }
    }
    let Some(access) = access else {
        return PushRegisterOutcome {
            index,
            name,
            session_update,
            approvals: Err("Riot didn't return an access token for this account.".to_string()),
        };
    };
    let approvals = register_push(Some(&access), Some(puuid), &fcm_token);
    PushRegisterOutcome {
        index,
        name,
        session_update,
        approvals,
    }
}

pub fn scan_screen_qr() -> QrScanOutcome {
    match crate::qr::decode_any_screen() {
        Ok(Some(text)) => match riot_api::parse_qr_login(&text) {
            (Some(suuid), Some(cluster)) => QrScanOutcome::Decoded { suuid, cluster },
            _ => QrScanOutcome::NotRiot {
                decoded: Some(text),
            },
        },
        Ok(None) => QrScanOutcome::NotRiot { decoded: None },
        Err(err) => QrScanOutcome::CaptureError(err),
    }
}

pub fn fetch_qr_info(
    account_index: usize,
    name: String,
    account: &Account,
    suuid: String,
    cluster: String,
) -> QrInfoOutcome {
    let mut sso = account.sso.clone().unwrap_or_default();
    let mut session_update = None;
    let mut token = None;
    if sso.get("ssid").is_some_and(|value| !value.is_empty()) {
        if let Ok(Some(minted)) = riot_api::mint_access_token(&mut sso) {
            session_update = Some(SessionUpdate {
                sso: sso.clone(),
                access_token: minted.clone(),
            });
            token = Some(minted);
        }
    }
    if token.is_none() {
        if let Some(cached) = account
            .access_token
            .as_deref()
            .filter(|token| riot_api::is_valid_jwt(token))
        {
            token = Some(cached.to_string());
        }
    }
    let Some(token) = token else {
        return QrInfoOutcome {
            account_index,
            session_update,
            result: Err(FlowError::new(
                "Session expired",
                format!(
                    "Couldn't refresh the session for {name}. Add the account again with Riot login."
                ),
            )),
        };
    };
    let result = match riot_api::qr_session_info(&token, &suuid, &cluster) {
        Ok(info) => {
            let (geo, time) = extract_qr_geo(&info);
            Ok(QrInfoData {
                account_index,
                name,
                suuid,
                cluster,
                token,
                geo,
                time,
            })
        }
        Err(err) => Err(riot_flow_error("Couldn't load the sign-in request", &err)
            .with_action(FlowAction::ScanAgain)),
    };
    QrInfoOutcome {
        account_index,
        session_update,
        result,
    }
}

pub fn approve_qr(name: String, token: String, suuid: String, cluster: String) -> QrApproveOutcome {
    let result = match riot_api::qr_approve(&token, &suuid, &cluster, true) {
        Ok(result) => {
            let ok = result.get("success") == Some(&Value::Bool(true))
                || result.as_object().is_some_and(|object| object.is_empty());
            if ok {
                Ok(())
            } else {
                Err(FlowError::with_details(
                    "Sign-in not confirmed",
                    "Riot didn't confirm the sign-in. QR codes expire quickly, so show a new one and scan again.",
                    format!("Riot returned:\n{result}"),
                )
                .with_action(FlowAction::ScanAgain))
            }
        }
        Err(err) => Err(riot_flow_error("Sign-in failed", &err).with_action(FlowAction::ScanAgain)),
    };
    QrApproveOutcome { name, result }
}

pub fn respond_to_mfa(
    suuid: String,
    cluster: String,
    puuid: String,
    seed: String,
    approve: bool,
) -> MfaResponseOutcome {
    match riot_api::respond_to_mfa(&suuid, &cluster, &puuid, &seed, approve) {
        Ok(()) => MfaResponseOutcome::Answered { approved: approve },
        Err(err) => match err.status {
            Some(status) if riot_api::is_expired_status(status) => MfaResponseOutcome::Expired,
            Some(status) => MfaResponseOutcome::Failed(format!("Riot returned error {status}")),
            None => MfaResponseOutcome::Failed("Riot couldn't be reached".to_string()),
        },
    }
}

pub fn reverse_geocode_location(lat: &str, lon: &str) -> String {
    match crate::geocode::reverse_geocode(lat, lon) {
        Some(place) => place,
        None => format!("{lat}, {lon}"),
    }
}

pub fn maps_url(lat: &str, lon: &str) -> Option<String> {
    let latitude: f64 = lat.parse().ok()?;
    let longitude: f64 = lon.parse().ok()?;
    if !latitude.is_finite()
        || !longitude.is_finite()
        || !(-90.0..=90.0).contains(&latitude)
        || !(-180.0..=180.0).contains(&longitude)
    {
        return None;
    }
    Some(format!(
        "https://www.google.com/maps?q={latitude},{longitude}"
    ))
}

fn normalize_coord(text: &str) -> Option<String> {
    let value: f64 = text.trim().parse().ok()?;
    value.is_finite().then(|| value.to_string())
}

fn value_coord(value: &Value) -> Option<String> {
    if let Some(text) = value.as_str() {
        return normalize_coord(text);
    }
    let number = value.as_f64()?;
    number.is_finite().then(|| number.to_string())
}

fn coord_pair(lat: Option<String>, lon: Option<String>) -> Option<(String, String)> {
    let lat: f64 = lat?.parse().ok()?;
    let lon: f64 = lon?.parse().ok()?;
    if !lat.is_finite()
        || !lon.is_finite()
        || !(-90.0..=90.0).contains(&lat)
        || !(-180.0..=180.0).contains(&lon)
    {
        return None;
    }
    Some((lat.to_string(), lon.to_string()))
}

fn value_ms(value: &Value) -> Option<i64> {
    if let Some(integer) = value.as_i64() {
        return Some(integer);
    }
    if let Some(number) = value.as_f64() {
        if number.is_finite() {
            return Some(number.trunc() as i64);
        }
        return None;
    }
    let text = value.as_str()?.trim();
    if let Ok(integer) = text.parse::<i64>() {
        return Some(integer);
    }
    let number: f64 = text.parse().ok()?;
    number.is_finite().then(|| number.trunc() as i64)
}

fn fmt_ms(ms: i64) -> String {
    Local
        .timestamp_millis_opt(ms)
        .single()
        .map(|time| time.format("%H:%M:%S").to_string())
        .unwrap_or_else(|| "just now".to_string())
}

pub fn push_time(push: &Push) -> String {
    let Some(value) = push.get("attempted_at") else {
        return "just now".to_string();
    };
    let Some(ms) = value_ms(value) else {
        return "just now".to_string();
    };
    fmt_ms(ms)
}

pub fn push_is_stale(push: &Push, now_secs: f64) -> bool {
    let Some(value) = push.get("attempted_at") else {
        return false;
    };
    let Some(ms) = value_ms(value) else {
        return false;
    };
    now_secs - (ms as f64 / 1000.0) > PUSH_TTL_SECONDS
}

pub fn push_who(push: &Push, account: &Account) -> String {
    let game_name = push
        .get("riot_id_game_name")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty());
    let tag_line = push
        .get("riot_id_tag_line")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty());
    match (game_name, tag_line) {
        (Some(game_name), Some(tag_line)) => format!("{game_name}#{tag_line}"),
        (Some(game_name), None) => game_name.to_string(),
        _ => account.name.clone(),
    }
}

pub fn push_geo(push: &Push) -> Option<(String, String)> {
    let lat = push.get("geolocation_latitude").and_then(value_coord);
    let lon = push.get("geolocation_longitude").and_then(value_coord);
    coord_pair(lat, lon)
}

pub fn extract_qr_geo(info: &Value) -> (Option<(String, String)>, Option<String>) {
    for key in ["request", "auth_session"] {
        let Some(node) = info.get(key).and_then(Value::as_object) else {
            continue;
        };
        let geo = node.get("geolocation").and_then(Value::as_object);
        let lat = geo.and_then(|geo| geo.get("lat")).and_then(value_coord);
        let lon = geo.and_then(|geo| geo.get("lon")).and_then(value_coord);
        let Some(pair) = coord_pair(lat, lon) else {
            continue;
        };
        let time = node.get("timestamp").and_then(value_ms).map(fmt_ms);
        return (Some(pair), time);
    }
    (None, None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn account(name: &str) -> Account {
        Account::new(name, "JBSWY3DPEHPK3PXP")
    }

    #[test]
    fn push_staleness_uses_three_minute_window() {
        let now = 1_700_000_000.0;
        let fresh = json!({"attempted_at": ((now - 10.0) * 1000.0) as i64})
            .as_object()
            .unwrap()
            .clone();
        assert!(!push_is_stale(&fresh, now));
        let edge = json!({"attempted_at": ((now - 179.0) * 1000.0) as i64})
            .as_object()
            .unwrap()
            .clone();
        assert!(!push_is_stale(&edge, now));
        let stale = json!({"attempted_at": ((now - 181.0) * 1000.0) as i64})
            .as_object()
            .unwrap()
            .clone();
        assert!(push_is_stale(&stale, now));
        let string_stale = json!({"attempted_at": (((now - 181.0) * 1000.0) as i64).to_string()})
            .as_object()
            .unwrap()
            .clone();
        assert!(push_is_stale(&string_stale, now));
        let missing = json!({}).as_object().unwrap().clone();
        assert!(!push_is_stale(&missing, now));
        let invalid = json!({"attempted_at": "later"})
            .as_object()
            .unwrap()
            .clone();
        assert!(!push_is_stale(&invalid, now));
    }

    #[test]
    fn push_who_prefers_riot_id_then_account_name() {
        let acct = account("Stored");
        let full = json!({"riot_id_game_name": "Faker", "riot_id_tag_line": "KR1"})
            .as_object()
            .unwrap()
            .clone();
        assert_eq!(push_who(&full, &acct), "Faker#KR1");
        let game_only = json!({"riot_id_game_name": "Faker", "riot_id_tag_line": ""})
            .as_object()
            .unwrap()
            .clone();
        assert_eq!(push_who(&game_only, &acct), "Faker");
        let none = json!({}).as_object().unwrap().clone();
        assert_eq!(push_who(&none, &acct), "Stored");
    }

    #[test]
    fn push_time_formats_clock_or_just_now() {
        let push = json!({"attempted_at": 1_700_000_000_000i64})
            .as_object()
            .unwrap()
            .clone();
        let text = push_time(&push);
        assert_eq!(text.len(), 8, "{text}");
        assert_eq!(text.matches(':').count(), 2, "{text}");
        let missing = json!({}).as_object().unwrap().clone();
        assert_eq!(push_time(&missing), "just now");
    }

    #[test]
    fn push_geo_accepts_strings_and_numbers() {
        let strings =
            json!({"geolocation_latitude": "19.0760", "geolocation_longitude": "72.8777"})
                .as_object()
                .unwrap()
                .clone();
        assert_eq!(
            push_geo(&strings),
            Some(("19.076".to_string(), "72.8777".to_string()))
        );
        let numbers = json!({"geolocation_latitude": 19.076, "geolocation_longitude": 72.8777})
            .as_object()
            .unwrap()
            .clone();
        assert_eq!(
            push_geo(&numbers),
            Some(("19.076".to_string(), "72.8777".to_string()))
        );
        let invalid = json!({"geolocation_latitude": "999", "geolocation_longitude": "72"})
            .as_object()
            .unwrap()
            .clone();
        assert_eq!(push_geo(&invalid), None);
        let missing = json!({}).as_object().unwrap().clone();
        assert_eq!(push_geo(&missing), None);
    }

    #[test]
    fn qr_info_geo_extracts_both_node_shapes() {
        let info = json!({
            "request": {"geolocation": {"lat": "19.076", "lon": 72.8777}, "timestamp": 1_700_000_000_000i64}
        });
        let (geo, time) = extract_qr_geo(&info);
        assert_eq!(geo, Some(("19.076".to_string(), "72.8777".to_string())));
        let time = time.unwrap();
        assert_eq!(time.len(), 8);
        assert_eq!(time.matches(':').count(), 2);

        let wrapped = json!({
            "auth_session": {"geolocation": {"lat": -33.87, "lon": 151.21}, "timestamp": "1700000000000"}
        });
        let (geo, time) = extract_qr_geo(&wrapped);
        assert_eq!(geo, Some(("-33.87".to_string(), "151.21".to_string())));
        assert!(time.is_some());

        let missing = json!({"request": {"geolocation": {"lat": "bad", "lon": 1}}});
        assert_eq!(extract_qr_geo(&missing), (None, None));
    }

    #[test]
    fn maps_url_validates_coordinates() {
        assert_eq!(
            maps_url("19.076", "72.8777").as_deref(),
            Some("https://www.google.com/maps?q=19.076,72.8777")
        );
        assert_eq!(maps_url("91", "0"), None);
        assert_eq!(maps_url("0", "181"), None);
        assert_eq!(maps_url("nan", "0"), None);
        assert_eq!(maps_url("abc", "0"), None);
    }

    #[test]
    fn register_push_degrades_without_ids_or_access() {
        let outcome = register_push_for_account(
            0,
            "Manual".into(),
            &account("Manual"),
            TokenHandle::unavailable(),
        );
        assert!(outcome.approvals.unwrap_err().contains("account's ID"));
        assert!(outcome.session_update.is_none());

        let mut with_id = account("Manual");
        with_id.puuid = Some("puuid".into());
        let outcome =
            register_push_for_account(0, "Manual".into(), &with_id, TokenHandle::unavailable());
        assert!(outcome.approvals.unwrap_err().contains("access token"));
        assert!(outcome.session_update.is_none());
    }

    #[test]
    fn fetch_qr_info_reports_expired_session_without_network() {
        let outcome = fetch_qr_info(
            2,
            "Codes Only".into(),
            &account("Codes Only"),
            "suuid".into(),
            "cluster".into(),
        );
        assert_eq!(outcome.account_index, 2);
        assert!(outcome.session_update.is_none());
        let err = outcome.result.err().unwrap();
        assert_eq!(err.title, "Session expired");
        assert!(err.message.contains("Codes Only"));
        assert!(err.message.contains("Riot login"));
    }

    #[test]
    fn session_scope_detection_matches_reference() {
        let mut acct = account("Player");
        assert!(!session_is_scoped(&acct));
        acct.sso = Some(Cookies::from([("ssid".to_string(), "x".to_string())]));
        assert!(session_is_scoped(&acct));
        acct.sso_expires = Some(1_900_000_000);
        assert!(!session_is_scoped(&acct));
    }
}
