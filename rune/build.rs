fn main() {
    println!("cargo:rerun-if-env-changed=RIOT2FA_FCM_API_KEY");
    println!("cargo:rerun-if-changed=../.fcm_api_key");

    let key = std::env::var("RIOT2FA_FCM_API_KEY")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| {
            let manifest = std::env::var("CARGO_MANIFEST_DIR").ok()?;
            std::fs::read_to_string(std::path::Path::new(&manifest).join("../.fcm_api_key"))
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        })
        .unwrap_or_default();
    println!("cargo:rustc-env=RIOT2FA_FCM_API_KEY={key}");
}
