use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use fcm_push_listener::fcm::Registration as FcmRegistration;
use fcm_push_listener::firebase::InstallationAuthToken;
use fcm_push_listener::{Message, MessageStream, Registration, Session};
use rune::Waker;
use serde_json::{Map, Value};
use tokio::io::AsyncWriteExt;
use tokio_stream::StreamExt;

const FIREBASE_PROJECT_ID: &str = "leagueconnect-1f13a";
const FIREBASE_APP_ID: &str = "1:595870631183:android:cdbf60becd73557e";
const FIREBASE_SENDER_ID: &str = "595870631183";
const ANDROID_PACKAGE: &str = "com.riotgames.mobile.leagueconnect";
const ANDROID_CERT_SHA1: &str = "BB8C141D6E2CCE36551021FB3CD05188EF4D03F2";
const FIREBASE_API_KEY: &str = match option_env!("RIOT2FA_FCM_API_KEY") {
    Some(key) => key,
    None => "",
};

const MAX_PERSISTENT_IDS: usize = 256;
const FCM_CREDENTIALS_FILE: &str = "fcm_credentials.json";
const FCM_PERSISTENT_IDS_FILE: &str = "fcm_persistent_ids.json";

pub type Push = Map<String, Value>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FcmStatus {
    Starting,
    Ready,
    Unavailable(String),
}

pub enum FcmEvent {
    Status(FcmStatus),
    Push(Push),
}

enum TokenState {
    Pending,
    Ready(String),
    Unavailable,
}

#[derive(Clone)]
pub struct TokenHandle(Arc<(Mutex<TokenState>, Condvar)>);

impl TokenHandle {
    pub fn unavailable() -> Self {
        Self(Arc::new((
            Mutex::new(TokenState::Unavailable),
            Condvar::new(),
        )))
    }

    fn pending() -> Self {
        Self(Arc::new((Mutex::new(TokenState::Pending), Condvar::new())))
    }

    fn set(&self, state: TokenState) {
        let (lock, cvar) = &*self.0;
        let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        *guard = state;
        cvar.notify_all();
    }

    pub fn wait_for_token(&self, timeout: Duration) -> Option<String> {
        let (lock, cvar) = &*self.0;
        let deadline = Instant::now() + timeout;
        let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            match &*guard {
                TokenState::Ready(token) => return Some(token.clone()),
                TokenState::Unavailable => return None,
                TokenState::Pending => {}
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return None;
            }
            let (next, timed_out) = cvar
                .wait_timeout(guard, remaining)
                .unwrap_or_else(|e| e.into_inner());
            guard = next;
            if timed_out.timed_out() {
                return None;
            }
        }
    }
}

pub struct FcmHandle {
    pub events: Receiver<FcmEvent>,
    pub token: TokenHandle,
}

struct Events {
    tx: Sender<FcmEvent>,
    waker: Arc<Mutex<Option<Waker>>>,
}

impl Events {
    fn send(&self, event: FcmEvent) -> bool {
        let ok = self.tx.send(event).is_ok();
        let waker = self.waker.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if let Some(waker) = waker {
            waker();
        }
        ok
    }
}

pub fn start(waker: Arc<Mutex<Option<Waker>>>) -> FcmHandle {
    let token = TokenHandle::pending();
    let (tx, rx) = std::sync::mpsc::channel();
    let token_bg = token.clone();
    let events = Events { tx, waker };
    let _ = std::thread::Builder::new()
        .name("fcm-listener".into())
        .spawn(move || {
            let rt = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(rt) => rt,
                Err(err) => {
                    token_bg.set(TokenState::Unavailable);
                    events.send(FcmEvent::Status(FcmStatus::Unavailable(format!(
                        "Could not start the push runtime: {err}"
                    ))));
                    return;
                }
            };
            rt.block_on(run(token_bg, events));
        });
    FcmHandle { events: rx, token }
}

fn load_registration() -> Option<Registration> {
    let text = crate::vault::read_runtime_file(FCM_CREDENTIALS_FILE).ok()??;
    serde_json::from_str(&text).ok()
}

fn save_registration(reg: &Registration) {
    if let Ok(text) = serde_json::to_string_pretty(reg) {
        let _ = crate::vault::write_runtime_file(FCM_CREDENTIALS_FILE, text.as_bytes());
    }
}

fn load_persistent_ids() -> Vec<String> {
    crate::vault::read_runtime_file(FCM_PERSISTENT_IDS_FILE)
        .ok()
        .flatten()
        .and_then(|text| serde_json::from_str::<Vec<String>>(&text).ok())
        .unwrap_or_default()
}

fn save_persistent_ids(ids: &[String]) {
    let start = ids.len().saturating_sub(MAX_PERSISTENT_IDS);
    let trimmed = &ids[start..];
    if let Ok(text) = serde_json::to_string(trimmed) {
        let _ = crate::vault::write_runtime_file(FCM_PERSISTENT_IDS_FILE, text.as_bytes());
    }
}

fn remember_persistent_id(ids: &mut Vec<String>, id: String) {
    if ids.iter().any(|existing| existing == &id) {
        return;
    }
    ids.push(id);
    if ids.len() > MAX_PERSISTENT_IDS {
        let excess = ids.len() - MAX_PERSISTENT_IDS;
        ids.drain(..excess);
    }
    save_persistent_ids(ids);
}

fn build_http() -> reqwest::Client {
    let mut headers = reqwest::header::HeaderMap::new();
    headers.insert(
        "X-Android-Package",
        ANDROID_PACKAGE.parse().expect("valid header"),
    );
    headers.insert(
        "X-Android-Cert",
        ANDROID_CERT_SHA1.parse().expect("valid header"),
    );
    reqwest::Client::builder()
        .default_headers(headers)
        .build()
        .unwrap_or_else(|_| reqwest::Client::new())
}

async fn register_android(http: &reqwest::Client) -> Result<Registration, String> {
    let session = Session::create(http)
        .await
        .map_err(|e| format!("checkin: {e:?}"))?;
    let gcm_token = android_register_token(http, &session).await?;
    let install = InstallationAuthToken::request(
        http,
        FIREBASE_APP_ID,
        FIREBASE_PROJECT_ID,
        FIREBASE_API_KEY,
    )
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

async fn android_register_token(
    http: &reqwest::Client,
    session: &Session,
) -> Result<String, String> {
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
        if let Some(token) = text.strip_prefix("token=") {
            let token = token.trim();
            if !token.is_empty() {
                return Ok(token.to_string());
            }
        }
        last = text;
        tokio::time::sleep(Duration::from_secs(1u64 << attempt)).await;
    }
    Err(format!("register3 failed: {last}"))
}

async fn run(token: TokenHandle, events: Events) {
    if FIREBASE_API_KEY.is_empty() {
        token.set(TokenState::Unavailable);
        events.send(FcmEvent::Status(FcmStatus::Unavailable(
            "This build has no Firebase API key, so push approval is unavailable.".into(),
        )));
        return;
    }
    let http = build_http();

    let registration = loop {
        if let Some(reg) = load_registration() {
            break reg;
        }
        match register_android(&http).await {
            Ok(reg) => {
                save_registration(&reg);
                break reg;
            }
            Err(err) => {
                token.set(TokenState::Unavailable);
                if !events.send(FcmEvent::Status(FcmStatus::Unavailable(format!(
                    "Could not register this device for push approval: {err}"
                )))) {
                    return;
                }
                tokio::time::sleep(Duration::from_secs(15)).await;
                token.set(TokenState::Pending);
                if !events.send(FcmEvent::Status(FcmStatus::Starting)) {
                    return;
                }
            }
        }
    };

    token.set(TokenState::Ready(registration.fcm_token.clone()));
    if !events.send(FcmEvent::Status(FcmStatus::Ready)) {
        return;
    }

    let mut persistent_ids = load_persistent_ids();
    loop {
        match listen_once(&http, &registration, &mut persistent_ids, &events).await {
            Ok(true) => {}
            Ok(false) => return,
            Err(_) => {}
        }
        token.set(TokenState::Ready(registration.fcm_token.clone()));
        if !events.send(FcmEvent::Status(FcmStatus::Starting)) {
            return;
        }
        tokio::time::sleep(Duration::from_secs(5)).await;
    }
}

async fn listen_once(
    http: &reqwest::Client,
    registration: &Registration,
    persistent_ids: &mut Vec<String>,
    events: &Events,
) -> Result<bool, fcm_push_listener::Error> {
    let checked = registration.gcm.checkin(http).await?;
    let connection = checked.new_connection(persistent_ids.clone()).await?;
    let mut stream = MessageStream::wrap(connection, &registration.keys);

    while let Some(message) = stream.next().await {
        match message? {
            Message::Data(data) => {
                if let Some(pid) = data.persistent_id.clone() {
                    remember_persistent_id(persistent_ids, pid);
                }
                if let Some(push) = parse_push(&data.body) {
                    if !events.send(FcmEvent::Push(push)) {
                        return Ok(false);
                    }
                }
            }
            Message::HeartbeatPing => {
                let _ = stream
                    .write_all(&fcm_push_listener::new_heartbeat_ack())
                    .await;
            }
            Message::Other(_, _) => {}
        }
    }
    Ok(true)
}

pub fn parse_push(body: &[u8]) -> Option<Push> {
    let value: Value = serde_json::from_slice(body).ok()?;
    if let Some(data) = value.get("data").and_then(Value::as_object) {
        return Some(data.clone());
    }
    value.as_object().cloned()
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
        assert!(push.get("from").is_none());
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

    #[test]
    fn token_handle_reports_unavailable_immediately() {
        let token = TokenHandle::unavailable();
        assert_eq!(token.wait_for_token(Duration::from_secs(1)), None);
    }

    #[test]
    fn token_handle_wakes_on_ready() {
        let token = TokenHandle::pending();
        let waiter = token.clone();
        let handle = std::thread::spawn(move || waiter.wait_for_token(Duration::from_secs(2)));
        std::thread::sleep(Duration::from_millis(30));
        token.set(TokenState::Ready("fcm-token".into()));
        assert_eq!(handle.join().unwrap().as_deref(), Some("fcm-token"));
    }
}
