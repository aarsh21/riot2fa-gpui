//! Live check: register as the Riot Android app against Riot's FCM sender.
//! Reuses the crate's GCM check-in + Firebase installation + FCM v1 registration,
//! but does the GCM `register3` step ourselves with Riot's package + numeric
//! sender (the crate hardcodes a web-push sender, which Riot never pushes to).
//! Run: cargo run --example fcm_check

use fcm_push_listener::fcm::Registration as FcmRegistration;
use fcm_push_listener::firebase::InstallationAuthToken;
use fcm_push_listener::Session;

const PROJECT_ID: &str = "leagueconnect-1f13a";
const APP_ID: &str = "1:595870631183:android:cdbf60becd73557e";
const SENDER_ID: &str = "595870631183";
const PACKAGE: &str = "com.riotgames.mobile.leagueconnect";
const CERT: &str = "BB8C141D6E2CCE36551021FB3CD05188EF4D03F2";

async fn android_register_token(
    http: &reqwest::Client,
    session: &Session,
) -> Result<String, String> {
    let android_id = session.android_id.to_string();
    let auth = format!("AidLogin {}:{}", android_id, session.security_token);
    let params = [
        ("app", PACKAGE),
        ("X-subtype", SENDER_ID),
        ("device", android_id.as_str()),
        ("sender", SENDER_ID),
    ];
    // register3 famously returns PHONE_REGISTRATION_ERROR transiently; retry.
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
        tokio::time::sleep(std::time::Duration::from_secs(1 << attempt)).await;
    }
    Err(format!("register3 failed: {last}"))
}

#[tokio::main]
async fn main() {
    let key = option_env!("RIOT2FA_FCM_API_KEY").unwrap_or("");
    if key.is_empty() {
        eprintln!("no API key baked in");
        std::process::exit(2);
    }
    let mut headers = reqwest::header::HeaderMap::new();
    headers.insert("X-Android-Package", PACKAGE.parse().unwrap());
    headers.insert("X-Android-Cert", CERT.parse().unwrap());
    let http = reqwest::Client::builder()
        .default_headers(headers)
        .build()
        .unwrap();

    let session = match Session::create(&http).await {
        Ok(s) => s,
        Err(e) => {
            eprintln!("CHECKIN_ERR {e:?}");
            std::process::exit(1);
        }
    };
    println!("CHECKIN_OK android_id_present={}", session.android_id != 0);

    let gcm_token = match android_register_token(&http, &session).await {
        Ok(t) => t,
        Err(e) => {
            eprintln!("GCM_REGISTER_ERR {e}");
            std::process::exit(1);
        }
    };
    println!("GCM_REGISTER_OK gcm_token_len={}", gcm_token.len());

    let install =
        match InstallationAuthToken::request(&http, APP_ID, PROJECT_ID, key).await {
            Ok(i) => i,
            Err(e) => {
                eprintln!("INSTALL_ERR {e:?}");
                std::process::exit(1);
            }
        };
    println!("INSTALL_OK");

    match FcmRegistration::request(&http, PROJECT_ID, key, None, &install.value, &gcm_token).await {
        Ok(reg) => println!("FCM_REGISTER_OK fcm_token_len={}", reg.fcm_token.len()),
        Err(e) => {
            eprintln!("FCM_REGISTER_ERR {e:?}");
            std::process::exit(1);
        }
    }
}
