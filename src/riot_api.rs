//! Riot's account/auth/MFA HTTP API.
//!
//! A faithful port of the original app's `app/api/riot_api.py`, using blocking
//! `reqwest` (the Python used blocking `requests`, always off the GUI thread).
//! Cookies are passed per-request as the Python did; `mint_access_token`
//! rotates the SSO cookies in place from the reauth response.

use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use regex::Regex;
use reqwest::blocking::{Client, Response};
use reqwest::header::{HeaderMap, HeaderValue, SET_COOKIE};
use reqwest::StatusCode;
use serde_json::{json, Map, Value};

use crate::totp;

pub type Cookies = Map<String, Value>;

/// SSO cookies Riot rotates on reauth; carried in the saved account's `sso`.
pub const SSO_COOKIE_NAMES: [&str; 7] = ["ssid", "clid", "csid", "tdid", "sub", "ccid", "asid"];

const USER_AGENT_149: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 \
    (KHTML, like Gecko) Chrome/149.0.0.0 Safari/537.36";
const USER_AGENT_150: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 \
    (KHTML, like Gecko) Chrome/150.0.0.0 Safari/537.36";
const RSO_AUTH_UA: &str = "RiotGamesApi/26.3.0.0 rso-authenticator \
    (Android;12.31;SKQ1.211019.001 test-keys;) ritoplus/5.3.0";

const MPS_REGISTER_MFA_URL: &str =
    "https://riot-geo.mps.si.riotgames.com/mps/v1/app/riotmobile-mfa/device";
const TOTP_VERIFICATION_URL: &str =
    "https://authenticate.riotgames.com/api/v1/session/totp-verification";
const RSO_AUTHORIZE_URL: &str = "https://auth.riotgames.com/api/v1/authorization";
const RSO_AUTH_HOST: &str = "https://authenticate.riotgames.com";

// ---------------------------------------------------------------------------
// Errors (the describe_exception dump the UI shows in its details pane)
// ---------------------------------------------------------------------------

/// An API failure carrying enough context for a copy-pasteable details pane,
/// mirroring the Python `describe_exception`.
#[derive(Debug, Clone)]
pub struct RiotError {
    pub message: String,
    pub request: Option<String>,
    pub status: Option<u16>,
    pub reason: Option<String>,
    pub headers: Option<String>,
    pub body: Option<String>,
}

impl RiotError {
    pub fn msg(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            request: None,
            status: None,
            reason: None,
            headers: None,
            body: None,
        }
    }

    /// Full, copy-pasteable description (request line, status, headers, body).
    pub fn describe(&self) -> String {
        let mut lines = vec![self.message.clone()];
        if let Some(req) = &self.request {
            lines.push(String::new());
            lines.push(format!("Request: {req}"));
        }
        if let Some(status) = self.status {
            lines.push(String::new());
            let reason = self.reason.clone().unwrap_or_default();
            lines.push(format!("Status: {status} {reason}").trim_end().to_string());
        }
        if let Some(headers) = &self.headers {
            if !headers.is_empty() {
                lines.push("Response headers:".into());
                lines.push(headers.clone());
            }
        }
        if let Some(body) = &self.body {
            lines.push("Response body:".into());
            lines.push(body.clone());
        }
        lines.join("\n")
    }
}

impl std::fmt::Display for RiotError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl std::error::Error for RiotError {}

impl From<reqwest::Error> for RiotError {
    fn from(e: reqwest::Error) -> Self {
        let mut err = RiotError::msg(e.to_string());
        if let Some(url) = e.url() {
            err.request = Some(format!("? {url}"));
        }
        if let Some(status) = e.status() {
            err.status = Some(status.as_u16());
        }
        err
    }
}

const MAX_BODY_CHARS: usize = 20000;

/// Turn a non-success response into a rich error; pass a success response through.
fn check(resp: Response) -> Result<Response, RiotError> {
    let status = resp.status();
    if status.is_success() {
        return Ok(resp);
    }
    let method_url = format!("{} {}", "", resp.url());
    let reason = status.canonical_reason().unwrap_or("").to_string();
    let headers = resp
        .headers()
        .iter()
        .map(|(k, v)| format!("  {k}: {}", v.to_str().unwrap_or("")))
        .collect::<Vec<_>>()
        .join("\n");
    let mut body = resp.text().unwrap_or_else(|_| "(body unavailable)".into());
    if body.is_empty() {
        body = "(empty body)".into();
    }
    if let Ok(parsed) = serde_json::from_str::<Value>(&body) {
        if let Ok(pretty) = serde_json::to_string_pretty(&parsed) {
            body = pretty;
        }
    }
    body.truncate(MAX_BODY_CHARS);
    Err(RiotError {
        message: format!("HTTP {} for {}", status.as_u16(), resp_url_cleanup(&method_url)),
        request: Some(method_url),
        status: Some(status.as_u16()),
        reason: Some(reason),
        headers: Some(headers),
        body: Some(body),
    })
}

fn resp_url_cleanup(s: &str) -> String {
    s.trim_start_matches(' ').to_string()
}

fn client() -> &'static Client {
    static CLIENT: OnceLock<Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        Client::builder()
            .timeout(std::time::Duration::from_secs(20))
            .build()
            .expect("reqwest client")
    })
}

/// A client that does not follow redirects (for the RSO reauth 3xx dance).
fn no_redirect_client() -> &'static Client {
    static CLIENT: OnceLock<Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(std::time::Duration::from_secs(20))
            .build()
            .expect("reqwest client")
    })
}

fn cookie_header(cookies: &Cookies) -> String {
    cookies
        .iter()
        .filter_map(|(k, v)| v.as_str().map(|s| format!("{k}={s}")))
        .collect::<Vec<_>>()
        .join("; ")
}

// ---------------------------------------------------------------------------
// JWT
// ---------------------------------------------------------------------------

pub fn decode_jwt_payload(token: &str) -> Option<Value> {
    let parts: Vec<&str> = token.split('.').collect();
    if parts.len() != 3 {
        return None;
    }
    let payload = URL_SAFE_NO_PAD.decode(parts[1]).ok()?;
    serde_json::from_slice(&payload).ok()
}

pub fn is_valid_jwt(token: &str) -> bool {
    let Some(payload) = decode_jwt_payload(token) else {
        return false;
    };
    if let Some(exp) = payload.get("exp").and_then(Value::as_f64) {
        if exp < now_secs() {
            return false;
        }
    }
    true
}

/// The account puuid is the `sub` claim of the login id_token.
/// Kept as part of the faithful API surface (the login flow reads the puuid from
/// `account/v1/user` instead).
#[allow(dead_code)]
pub fn extract_puuid(id_token: &str) -> Option<String> {
    decode_jwt_payload(id_token)?
        .get("sub")
        .and_then(Value::as_str)
        .map(String::from)
}

fn now_secs() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

// ---------------------------------------------------------------------------
// account / mfa
// ---------------------------------------------------------------------------

fn riot_api_headers(csrf_token: &str) -> HeaderMap {
    let mut h = HeaderMap::new();
    let set = |h: &mut HeaderMap, k: &'static str, v: &str| {
        if let Ok(val) = HeaderValue::from_str(v) {
            h.insert(k, val);
        }
    };
    set(&mut h, "accept", "application/json");
    set(&mut h, "accept-language", "en-US,en;q=0.9");
    set(&mut h, "cache-control", "no-cache");
    set(&mut h, "content-type", "application/json");
    set(&mut h, "csrf-token", csrf_token);
    set(&mut h, "origin", "https://account.riotgames.com");
    set(&mut h, "pragma", "no-cache");
    set(&mut h, "priority", "u=1, i");
    set(&mut h, "referer", "https://account.riotgames.com/");
    set(
        &mut h,
        "sec-ch-ua",
        "\"Not;A=Brand\";v=\"8\", \"Chromium\";v=\"150\", \"Brave\";v=\"150\"",
    );
    set(&mut h, "sec-ch-ua-mobile", "?0");
    set(&mut h, "sec-ch-ua-platform", "\"Windows\"");
    set(&mut h, "sec-fetch-dest", "empty");
    set(&mut h, "sec-fetch-mode", "cors");
    set(&mut h, "sec-fetch-site", "same-origin");
    set(&mut h, "user-agent", USER_AGENT_150);
    h
}

/// Raw `account/v1/user`. Doubles as a login probe (401/403 when not signed in).
pub fn fetch_account_user(cookies: &Cookies, csrf_token: &str) -> Result<Value, RiotError> {
    let resp = client()
        .get("https://account.riotgames.com/api/account/v1/user")
        .headers(riot_api_headers(csrf_token))
        .header("cookie", cookie_header(cookies))
        .send()?;
    Ok(check(resp)?.json()?)
}

pub fn riot_id_from_user(data: &Value) -> String {
    let alias = data.get("alias");
    let gn = alias.and_then(|a| a.get("game_name")).and_then(Value::as_str);
    let tl = alias.and_then(|a| a.get("tag_line")).and_then(Value::as_str);
    match (gn, tl) {
        (Some(gn), Some(tl)) if !gn.is_empty() && !tl.is_empty() => return format!("{gn}#{tl}"),
        (Some(gn), _) if !gn.is_empty() => return gn.to_string(),
        _ => {}
    }
    data.get("username")
        .and_then(Value::as_str)
        .or_else(|| data.get("sub").and_then(Value::as_str))
        .unwrap_or("Unknown")
        .to_string()
}

pub fn puuid_from_user(data: &Value) -> Option<String> {
    data.get("puuid")
        .and_then(Value::as_str)
        .or_else(|| data.get("sub").and_then(Value::as_str))
        .map(String::from)
}

pub fn fetch_mfa_factors(cookies: &Cookies, csrf_token: &str) -> Result<Value, RiotError> {
    let resp = client()
        .get("https://account.riotgames.com/api/mfa/v2/factors")
        .headers(riot_api_headers(csrf_token))
        .header("cookie", cookie_header(cookies))
        .send()?;
    Ok(check(resp)?.json()?)
}

/// True if the account has email MFA enabled (a prerequisite for riotmobile).
pub fn is_email_mfa_enabled(factors: &Value) -> bool {
    let items = if factors.is_array() {
        factors.as_array().cloned().unwrap_or_default()
    } else {
        factors
            .get("factors")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    };
    items.iter().any(|f| {
        f.get("factor").and_then(Value::as_str) == Some("email")
            && f.get("status").and_then(Value::as_str) == Some("enabled")
    })
}

/// Fetch a fresh CSRF token from the account page `<meta name='csrf-token'>`.
pub fn fetch_new_csrf_token(cookies: &Cookies) -> Result<String, RiotError> {
    let mut h = HeaderMap::new();
    let set = |h: &mut HeaderMap, k: &'static str, v: &str| {
        if let Ok(val) = HeaderValue::from_str(v) {
            h.insert(k, val);
        }
    };
    set(&mut h, "accept", "text/html,application/xhtml+xml,application/xml;q=0.9,image/avif,image/webp,image/apng,*/*;q=0.8");
    set(&mut h, "accept-language", "en-US,en;q=0.9");
    set(&mut h, "cache-control", "no-cache");
    set(&mut h, "pragma", "no-cache");
    set(&mut h, "priority", "u=0, i");
    set(&mut h, "sec-ch-ua", "\"Not;A=Brand\";v=\"8\", \"Chromium\";v=\"150\", \"Brave\";v=\"150\"");
    set(&mut h, "sec-ch-ua-mobile", "?0");
    set(&mut h, "sec-ch-ua-platform", "\"Windows\"");
    set(&mut h, "sec-fetch-dest", "document");
    set(&mut h, "sec-fetch-mode", "navigate");
    set(&mut h, "sec-fetch-site", "none");
    set(&mut h, "sec-fetch-user", "?1");
    set(&mut h, "upgrade-insecure-requests", "1");
    set(&mut h, "user-agent", USER_AGENT_150);

    let resp = client()
        .get("https://account.riotgames.com/")
        .headers(h)
        .header("cookie", cookie_header(cookies))
        .send()?;
    let text = check(resp)?.text()?;
    text.split_once("<meta name='csrf-token' content='")
        .and_then(|(_, rest)| rest.split_once('\''))
        .map(|(token, _)| token.to_string())
        .ok_or_else(|| RiotError::msg("CSRF token not found on account page"))
}

pub fn enable_mfa(cookies: &Cookies, csrf_token: &str) -> Result<String, RiotError> {
    let resp = client()
        .post("https://account.riotgames.com/api/mfa/v2/factors/riotmobile/enable")
        .headers(riot_api_headers(csrf_token))
        .header("cookie", cookie_header(cookies))
        .send()?;
    let resp = check(resp)?;
    let data: Value = resp.json().unwrap_or(Value::Null);
    match data.get("secret").and_then(Value::as_str) {
        Some(secret) if !secret.is_empty() => Ok(secret.to_string()),
        _ => Err(RiotError::msg(
            "Riot returned no MFA secret — Riot Mobile MFA is likely already enabled on this \
             account. Disable it, then re-add. (Open details for Riot's exact reply.)",
        )),
    }
}

pub fn verify_mfa(id_token: &str, seed: &str) -> Result<(), RiotError> {
    let otp = totp::get_code(seed).map_err(|_| RiotError::msg("invalid seed"))?;
    let body = json!({ "device": "Redmi Note 12 Pro", "otp": otp });
    let resp = client()
        .post("https://api.account.riotgames.com/mfa/v1/factor/riotmobile/verify")
        .header("Authorization", format!("Bearer {id_token}"))
        .header("Content-Type", "application/json")
        .body(serde_json::to_vec(&body).unwrap())
        .send()?;
    check(resp)?;
    Ok(())
}

/// Register our FCM token with Riot MPS so this account's logins push to us.
pub fn register_mfa_push_device(access_token: &str, fcm_token: &str) -> Result<(), RiotError> {
    let body = json!({ "device_token": fcm_token, "platform": "android", "locale": "en-US" });
    let resp = client()
        .put(MPS_REGISTER_MFA_URL)
        .header("Authorization", format!("Bearer {access_token}"))
        .header("Content-Type", "application/json")
        .header("Accept", "application/json")
        .body(serde_json::to_vec(&body).unwrap())
        .send()?;
    check(resp)?;
    Ok(())
}

// ---------------------------------------------------------------------------
// RSO reauth (mint access token from stored SSO cookies)
// ---------------------------------------------------------------------------

fn reauth_body() -> Value {
    json!({
        "client_id": "ritoplus",
        "nonce": "1",
        "redirect_uri": "http://localhost/redirect",
        "response_type": "token id_token",
        "scope": "openid account link ban lol summoner offline_access \
                  riot://riot.authenticator/session.auth",
    })
}

/// Mint a fresh RSO access token from stored SSO cookies (needs `ssid`).
///
/// Returns the access token, or None if the session has expired. Riot rotates
/// the SSO cookies on reauth; the new values are written back into `sso_cookies`
/// in place, so the caller must save the account afterwards.
pub fn mint_access_token(sso_cookies: &mut Cookies) -> Result<Option<String>, RiotError> {
    if sso_cookies.get("ssid").and_then(Value::as_str).unwrap_or("").is_empty() {
        return Ok(None);
    }
    let cookie = sso_cookies
        .iter()
        .filter_map(|(k, v)| v.as_str().map(|s| format!("{k}={s}")))
        .collect::<Vec<_>>()
        .join("; ");

    let resp = no_redirect_client()
        .post(RSO_AUTHORIZE_URL)
        .header("Content-Type", "application/json")
        .header("User-Agent", USER_AGENT_149)
        .header("cookie", cookie)
        .body(serde_json::to_vec(&reauth_body()).unwrap())
        .send()?;

    // Rotated cookies come back as Set-Cookie regardless of body outcome.
    let rotated = parse_set_cookies(resp.headers());
    let resp = check(resp)?;
    let data: Value = resp.json()?;
    if data.get("type").and_then(Value::as_str) != Some("response") {
        // Session rejected: keep stored cookies untouched.
        return Ok(None);
    }
    for (name, value) in rotated {
        if SSO_COOKIE_NAMES.contains(&name.as_str()) && !value.is_empty() {
            sso_cookies.insert(name, Value::String(value));
        }
    }
    let uri = data
        .get("response")
        .and_then(|r| r.get("parameters"))
        .and_then(|p| p.get("uri"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let re = access_token_re();
    Ok(re
        .captures(uri)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().to_string()))
}

fn access_token_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"access_token=([^&]+)").unwrap())
}

/// Parse `name=value` pairs out of a response's Set-Cookie headers.
fn parse_set_cookies(headers: &HeaderMap) -> Vec<(String, String)> {
    headers
        .get_all(SET_COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .filter_map(|c| {
            let first = c.split(';').next()?;
            let (name, value) = first.split_once('=')?;
            Some((name.trim().to_string(), value.trim().to_string()))
        })
        .collect()
}

// ---------------------------------------------------------------------------
// QR sign-in
// ---------------------------------------------------------------------------

fn rso_auth_headers(access_token: &str) -> HeaderMap {
    let mut h = HeaderMap::new();
    if let Ok(v) = HeaderValue::from_str(&format!("Bearer {access_token}")) {
        h.insert("Authorization", v);
    }
    h.insert("Content-Type", HeaderValue::from_static("application/json"));
    h.insert("Accept", HeaderValue::from_static("application/json"));
    h.insert("User-Agent", HeaderValue::from_static(RSO_AUTH_UA));
    h
}

/// Extract (suuid, cluster) from a scanned Riot QR login string.
pub fn parse_qr_login(text: &str) -> (Option<String>, Option<String>) {
    let text = text.trim();
    if text.starts_with("http") {
        if let Ok(parsed) = url::Url::parse(text) {
            let mut suuid = None;
            let mut cluster = None;
            for (k, v) in parsed.query_pairs() {
                match k.as_ref() {
                    "suuid" => suuid = Some(v.into_owned()),
                    "cluster" => cluster = Some(v.into_owned()),
                    _ => {}
                }
            }
            return (suuid, cluster);
        }
        return (None, None);
    }
    if let Some((suuid, cluster)) = text.split_once(':') {
        return (Some(suuid.trim().to_string()), Some(cluster.trim().to_string()));
    }
    (None, None)
}

/// Fetch the pending QR-login details (geolocation, request info).
pub fn qr_session_info(
    access_token: &str,
    suuid: &str,
    cluster: &str,
) -> Result<Value, RiotError> {
    let url = format!("{RSO_AUTH_HOST}/api/v1/session/info?suuid={suuid}&cluster={cluster}");
    let resp = client().get(url).headers(rso_auth_headers(access_token)).send()?;
    Ok(check(resp)?.json()?)
}

/// Approve a QR login attempt, signing the device in.
pub fn qr_approve(
    access_token: &str,
    suuid: &str,
    cluster: &str,
    remember: bool,
) -> Result<Value, RiotError> {
    let body = json!({ "suuid": suuid, "cluster": cluster, "remember": remember });
    let resp = client()
        .post(format!("{RSO_AUTH_HOST}/api/v1/session/authentication"))
        .headers(rso_auth_headers(access_token))
        .body(serde_json::to_vec(&body).unwrap())
        .send()?;
    let resp = check(resp)?;
    let bytes = resp.bytes()?;
    if bytes.is_empty() {
        return Ok(json!({}));
    }
    Ok(serde_json::from_slice(&bytes).unwrap_or(json!({})))
}

// ---------------------------------------------------------------------------
// push response (approve/deny a login attempt received via FCM)
// ---------------------------------------------------------------------------

/// Approve or deny a login attempt, signed by the current TOTP for `seed`.
pub fn respond_to_mfa(
    suuid: &str,
    cluster: &str,
    puuid: &str,
    seed: &str,
    approve: bool,
) -> Result<(), RiotError> {
    let body = mfa_response_body(suuid, cluster, puuid, seed, approve)?;
    let resp = client()
        .post(TOTP_VERIFICATION_URL)
        .header("Content-Type", "application/json")
        .header("Accept", "application/json")
        .body(serde_json::to_vec(&body).unwrap())
        .send()?;
    check(resp)?;
    Ok(())
}

/// The totp-verification request body (pure, so it is unit-testable).
pub fn mfa_response_body(
    suuid: &str,
    cluster: &str,
    puuid: &str,
    seed: &str,
    approve: bool,
) -> Result<Value, RiotError> {
    let totp = totp::get_code(seed).map_err(|_| RiotError::msg("invalid seed"))?;
    Ok(json!({
        "suuid": suuid,
        "cluster": cluster,
        "puuid": puuid,
        "totp": totp,
        "action": if approve { "approve" } else { "deny" },
        "known_value": Value::Null,
    }))
}

/// Classify an HTTP status the way the push prompt does: these mean the attempt
/// expired or was already handled.
pub fn is_expired_status(status: u16) -> bool {
    matches!(StatusCode::from_u16(status), Ok(s) if matches!(s.as_u16(), 400 | 404 | 409 | 410))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn jwt(payload: Value) -> String {
        let header = URL_SAFE_NO_PAD.encode(br#"{"alg":"none"}"#);
        let body = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&payload).unwrap());
        format!("{header}.{body}.sig")
    }

    #[test]
    fn jwt_decode_and_validity() {
        let token = jwt(json!({"sub": "puuid-xyz", "exp": now_secs() + 3600.0}));
        assert_eq!(decode_jwt_payload(&token).unwrap()["sub"], "puuid-xyz");
        assert!(is_valid_jwt(&token));
        assert_eq!(extract_puuid(&token).as_deref(), Some("puuid-xyz"));

        let expired = jwt(json!({"sub": "x", "exp": now_secs() - 10.0}));
        assert!(!is_valid_jwt(&expired));
        assert!(!is_valid_jwt("not-a-jwt"));
    }

    #[test]
    fn riot_id_and_puuid_extraction() {
        let full = json!({"alias": {"game_name": "Faker", "tag_line": "KR1"}, "sub": "s"});
        assert_eq!(riot_id_from_user(&full), "Faker#KR1");
        let gn_only = json!({"alias": {"game_name": "Solo", "tag_line": ""}, "username": "u"});
        assert_eq!(riot_id_from_user(&gn_only), "Solo");
        let none = json!({"username": "legacyname"});
        assert_eq!(riot_id_from_user(&none), "legacyname");
        assert_eq!(riot_id_from_user(&json!({"sub": "s"})), "s");

        assert_eq!(puuid_from_user(&json!({"puuid": "p"})).as_deref(), Some("p"));
        assert_eq!(puuid_from_user(&json!({"sub": "s"})).as_deref(), Some("s"));
        assert_eq!(puuid_from_user(&json!({})), None);
    }

    #[test]
    fn email_mfa_detection_both_shapes() {
        let list = json!([{"factor": "email", "status": "enabled"}]);
        assert!(is_email_mfa_enabled(&list));
        let wrapped = json!({"factors": [{"factor": "email", "status": "disabled"}]});
        assert!(!is_email_mfa_enabled(&wrapped));
        let other = json!([{"factor": "riotmobile", "status": "enabled"}]);
        assert!(!is_email_mfa_enabled(&other));
    }

    #[test]
    fn qr_login_parsing() {
        let (s, c) = parse_qr_login("https://auth.riotgames.com/x?suuid=ABC&cluster=useast");
        assert_eq!(s.as_deref(), Some("ABC"));
        assert_eq!(c.as_deref(), Some("useast"));
        let (s, c) = parse_qr_login("  SUU:clustr  ");
        assert_eq!(s.as_deref(), Some("SUU"));
        assert_eq!(c.as_deref(), Some("clustr"));
        assert_eq!(parse_qr_login("garbage"), (None, None));
    }

    #[test]
    fn mfa_body_matches_python_shape() {
        // JBSWY3DPEHPK3PXP at a fixed time → known code; action/known_value exact.
        let body = mfa_response_body("su", "cl", "pu", "JBSWY3DPEHPK3PXP", true).unwrap();
        assert_eq!(body["suuid"], "su");
        assert_eq!(body["cluster"], "cl");
        assert_eq!(body["puuid"], "pu");
        assert_eq!(body["action"], "approve");
        assert!(body["known_value"].is_null());
        assert!(body["totp"].as_str().unwrap().len() == 6);

        let deny = mfa_response_body("s", "c", "p", "JBSWY3DPEHPK3PXP", false).unwrap();
        assert_eq!(deny["action"], "deny");
    }

    #[test]
    fn set_cookie_parsing_takes_name_value() {
        let mut h = HeaderMap::new();
        h.append(SET_COOKIE, HeaderValue::from_static("ssid=NEWVAL; Domain=auth.riotgames.com; Path=/; Secure"));
        h.append(SET_COOKIE, HeaderValue::from_static("tdid=TD; Path=/"));
        let got = parse_set_cookies(&h);
        assert!(got.contains(&("ssid".to_string(), "NEWVAL".to_string())));
        assert!(got.contains(&("tdid".to_string(), "TD".to_string())));
    }

    #[test]
    fn expired_status_classification() {
        for s in [400, 404, 409, 410] {
            assert!(is_expired_status(s));
        }
        for s in [200, 401, 403, 500] {
            assert!(!is_expired_status(s));
        }
    }
}
