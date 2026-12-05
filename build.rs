//! Bakes the Riot Firebase API key into the binary without putting it in source.
//!
//! The key is the same one shipped in Riot Mobile's public APK (and in the
//! original app). It is read from the `RIOT2FA_FCM_API_KEY` environment variable
//! or a local `.fcm_api_key` file, and exposed to the crate as the compile-time
//! env var of the same name. When neither is present the key is empty and push
//! approval degrades gracefully (codes still work).

use std::path::Path;

fn main() {
    println!("cargo:rerun-if-env-changed=RIOT2FA_FCM_API_KEY");
    println!("cargo:rerun-if-changed=.fcm_api_key");

    let key = std::env::var("RIOT2FA_FCM_API_KEY")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let key = key.or_else(|| {
        let path = Path::new(".fcm_api_key");
        std::fs::read_to_string(path)
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    });
    let key = key.unwrap_or_default();
    // A build-time env var the crate reads with option_env!.
    println!("cargo:rustc-env=RIOT2FA_FCM_API_KEY={key}");
}
