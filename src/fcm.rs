//! Background Firebase Cloud Messaging listener.
//!
//! Emulates the Riot mobile app's FCM client so Riot pushes login attempts to
//! this desktop. Port of `app/core/fcm_service.py`, using the `fcm-push-listener`
//! crate (which performs the same Android GCM check-in + MCS listen + Web Push
//! ECE decryption, and already handles the header/padding quirks the Python
//! `fcm_patch` fixed by hand).
//!
//! The Android identity headers required by Riot's API-key restriction are set
//! as defaults on the reqwest client, exactly as the Python passed them on its
//! aiohttp session.

use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use fcm_push_listener::fcm::Registration as FcmRegistration;
use fcm_push_listener::firebase::InstallationAuthToken;
use fcm_push_listener::{Message, MessageStream, Registration, Session};
use serde_json::{Map, Value};
use tokio::io::AsyncWriteExt;
use tokio_stream::StreamExt;

const FIREBASE_PROJECT_ID: &str = "leagueconnect-1f13a";
const FIREBASE_APP_ID: &str = "1:595870631183:android:cdbf60becd73557e";
const FIREBASE_SENDER_ID: &str = "595870631183";
const ANDROID_PACKAGE: &str = "com.riotgames.mobile.leagueconnect";
const ANDROID_CERT_SHA1: &str = "BB8C141D6E2CCE36551021FB3CD05188EF4D03F2";

/// Baked in by build.rs from `.fcm_api_key` (empty if unavailable).
const FIREBASE_API_KEY: &str = match option_env!("RIOT2FA_FCM_API_KEY") {
    Some(k) => k,
    None => "",
};

const MAX_PERSISTENT_IDS: usize = 256;

/// A received login-attempt push (the MfaNotificationData fields).
pub type Push = Map<String, Value>;

/// A cloneable handle to the FCM token, shareable with worker threads.
#[derive(Clone)]
pub struct TokenHandle(Arc<(Mutex<Option<String>>, Condvar)>);

impl TokenHandle {
    /// Block until the FCM token is available, or `timeout` elapses.
    pub fn wait_for_token(&self, timeout: Duration) -> Option<String> {
        let (lock, cvar) = &*self.0;
        let mut guard = lock.lock().unwrap();
        let deadline = std::time::Instant::now() + timeout;
        while guard.is_none() {
            let remaining = deadline.saturating_duration_since(std::time::Instant::now());
            if remaining.is_zero() {
                break;
            }
            let (g, timed_out) = cvar.wait_timeout(guard, remaining).unwrap();
            guard = g;
            if timed_out.timed_out() {
                break;
            }
        }
        guard.clone()
    }
}

/// Handle to the running FCM listener, held by the UI.
pub struct FcmHandle {
    token: TokenHandle,
    pub pushes: Receiver<Push>,
}

impl FcmHandle {
    /// A cloneable token handle for worker threads.
    pub fn token(&self) -> TokenHandle {
        self.token.clone()
    }
}

/// Start the listener on its own thread (with a dedicated Tokio runtime).
pub fn start() -> FcmHandle {
    let token = Arc::new((Mutex::new(None::<String>), Condvar::new()));
    let (push_tx, push_rx) = std::sync::mpsc::channel();
    let token_bg = token.clone();
    std::thread::Builder::new()
        .name("fcm-listener".into())
        .spawn(move || {
            let rt = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(rt) => rt,
                Err(_) => {
                    publish_token(&token_bg, String::new());
                    return;
                }
            };
            rt.block_on(run(token_bg, push_tx));
        })
        .ok();
    FcmHandle { token: TokenHandle(token), pushes: push_rx }
}

fn publish_token(token: &Arc<(Mutex<Option<String>>, Condvar)>, value: String) {
    let (lock, cvar) = &**token;
    *lock.lock().unwrap() = Some(value);
    cvar.notify_all();
}

fn credentials_path() -> std::path::PathBuf {
    crate::store::data_dir().join("fcm_credentials.json")
}
fn persistent_ids_path() -> std::path::PathBuf {
    crate::store::data_dir().join("fcm_persistent_ids.json")
}

fn load_registration() -> Option<Registration> {
    let text = std::fs::read_to_string(credentials_path()).ok()?;
    serde_json::from_str(&text).ok()
}

fn save_registration(reg: &Registration) {
    let _ = std::fs::create_dir_all(crate::store::data_dir());
    if let Ok(text) = serde_json::to_string_pretty(reg) {
        let _ = std::fs::write(credentials_path(), text);
    }
}

fn load_persistent_ids() -> Vec<String> {
    std::fs::read_to_string(persistent_ids_path())
        .ok()
        .and_then(|t| serde_json::from_str::<Vec<String>>(&t).ok())
        .unwrap_or_default()
}

fn save_persistent_ids(ids: &[String]) {
    let _ = std::fs::create_dir_all(crate::store::data_dir());
    let trimmed: Vec<&String> = ids.iter().rev().take(MAX_PERSISTENT_IDS).rev().collect();
    if let Ok(text) = serde_json::to_string(&trimmed) {
        let _ = std::fs::write(persistent_ids_path(), text);
    }
}

fn build_http() -> reqwest::Client {
    let mut headers = reqwest::header::HeaderMap::new();
    headers.insert("X-Android-Package", ANDROID_PACKAGE.parse().unwrap());
    headers.insert("X-Android-Cert", ANDROID_CERT_SHA1.parse().unwrap());
    reqwest::Client::builder()
        .default_headers(headers)
        .build()
        .unwrap_or_else(|_| reqwest::Client::new())
}

/// Register as the Riot Android app against Riot's FCM sender.
///
/// Reuses the crate's GCM check-in, Firebase installation, and FCM v1
/// registration, but performs the GCM `register3` step ourselves with Riot's
/// package + numeric sender (the crate hardcodes a web-push sender, which Riot
/// never pushes to). Verified end-to-end against Riot's live Firebase.
async fn register_android(http: &reqwest::Client) -> Result<Registration, String> {
    let session = Session::create(http).await.map_err(|e| format!("checkin: {e:?}"))?;
    let gcm_token = android_register_token(http, &session).await?;
    let install =
        InstallationAuthToken::request(http, FIREBASE_APP_ID, FIREBASE_PROJECT_ID, FIREBASE_API_KEY)
            .await
            .map_err(|e| format!("installation: {e:?}"))?;
    let reg = FcmRegistration::request(
        http,
        FIREBASE_PROJECT_ID,
        FIREBASE_API_KEY,
        None,
        &install.value,
        &gcm_token,
    )
    .await
    .map_err(|e| format!("fcm register: {e:?}"))?;
    Ok(Registration {
        fcm_token: reg.fcm_token,
        gcm: session,
        keys: reg.keys,
    })
}

/// GCM `register3` for the Android app. Riot pushes via sender 595870631183, so
/// the token must be subscribed to that sender. `PHONE_REGISTRATION_ERROR` is
/// transient, so retry with backoff.
async fn android_register_token(http: &reqwest::Client, session: &Session) -> Result<String, String> {
    let android_id = session.android_id.to_string();
    let auth = format!("AidLogin {}:{}", android_id, session.security_token);
    let params = [
        ("app", ANDROID_PACKAGE),
        ("X-subtype", FIREBASE_SENDER_ID),
        ("device", android_id.as_str()),
        ("sender", FIREBASE_SENDER_ID),
    ];
    let mut last = String::new();
    for attempt in 0..5u32 {
        let resp = http
            .post("https://android.clients.google.com/c2dm/register3")
            .form(&params)
            .header(reqwest::header::AUTHORIZATION, &auth)
            .send()
            .await
            .map_err(|e| e.to_string())?;
        let text = resp.text().await.map_err(|e| e.to_string())?;
        if let Some(tok) = text.strip_prefix("token=") {
            return Ok(tok.trim().to_string());
        }
        last = text;
        tokio::time::sleep(Duration::from_secs(1u64 << attempt)).await;
    }
    Err(format!("register3 failed: {last}"))
}

async fn run(token: Arc<(Mutex<Option<String>>, Condvar)>, push_tx: Sender<Push>) {
    if FIREBASE_API_KEY.is_empty() {
        // No key baked in: push approval is unavailable, codes still work.
        publish_token(&token, String::new());
        return;
    }
    let http = build_http();

    let registration = match load_registration() {
        Some(reg) => reg,
        None => match register_android(&http).await {
            Ok(r) => {
                save_registration(&r);
                r
            }
            Err(e) => {
                eprintln!("[fcm] registration failed: {e}");
                publish_token(&token, String::new());
                return;
            }
        },
    };

    publish_token(&token, registration.fcm_token.clone());

    let mut persistent_ids = load_persistent_ids();
    loop {
        if let Err(e) = listen_once(&http, &registration, &mut persistent_ids, &push_tx).await {
            log_err("FCM listener dropped; reconnecting", Some(e));
        }
        tokio::time::sleep(Duration::from_secs(5)).await;
    }
}

async fn listen_once(
    http: &reqwest::Client,
    registration: &Registration,
    persistent_ids: &mut Vec<String>,
    push_tx: &Sender<Push>,
) -> Result<(), fcm_push_listener::Error> {
    let checked = registration.gcm.checkin(http).await?;
    let connection = checked.new_connection(persistent_ids.clone()).await?;
    let mut stream = MessageStream::wrap(connection, &registration.keys);

    while let Some(message) = stream.next().await {
        match message? {
            Message::Data(data) => {
                if let Some(pid) = data.persistent_id.clone() {
                    persistent_ids.push(pid);
                    save_persistent_ids(persistent_ids);
                }
                if let Some(push) = parse_push(&data.body) {
                    // UI gone => stop.
                    if push_tx.send(push).is_err() {
                        return Ok(());
                    }
                }
            }
            Message::HeartbeatPing => {
                let _ = stream.write_all(&fcm_push_listener::new_heartbeat_ack()).await;
            }
            Message::Other(_, _) => {}
        }
    }
    Ok(())
}

/// Decode the decrypted push body into the login-attempt data map, mirroring the
/// Python `data = notification.get("data", notification)`.
fn parse_push(body: &[u8]) -> Option<Push> {
    let value: Value = serde_json::from_slice(body).ok()?;
    if let Some(data) = value.get("data").and_then(Value::as_object) {
        return Some(data.clone());
    }
    value.as_object().cloned()
}

fn log_err(context: &str, err: Option<fcm_push_listener::Error>) {
    match err {
        Some(e) => eprintln!("[fcm] {context}: {e:?}"),
        None => eprintln!("[fcm] {context}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_push_takes_data_subobject() {
        let body = br#"{"data":{"puuid":"p","suuid":"s","cluster":"c"},"from":"x"}"#;
        let push = parse_push(body).unwrap();
        assert_eq!(push["puuid"], "p");
        assert_eq!(push["suuid"], "s");
        assert_eq!(push["cluster"], "c");
    }

    #[test]
    fn parse_push_falls_back_to_whole_object() {
        let body = br#"{"puuid":"p2","suuid":"s2"}"#;
        let push = parse_push(body).unwrap();
        assert_eq!(push["puuid"], "p2");
        assert_eq!(push["suuid"], "s2");
    }

    #[test]
    fn parse_push_rejects_non_json() {
        assert!(parse_push(b"not json").is_none());
    }
}
