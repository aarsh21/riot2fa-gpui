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

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_windows_resources();
    }
}

fn embed_windows_resources() {
    let resources = rune_update::win_install::resources::Resources::new(
        std::path::Path::new("assets/icon.ico"),
        std::path::Path::new("assets/app.manifest"),
        "riot2fa-rune.exe",
        env!("CARGO_PKG_VERSION"),
    )
    .names("Riot 2FA", "Riot 2FA", "aarsh21");
    if let Err(err) = rune_update::win_install::resources::embed(&resources) {
        panic!("{err}");
    }
}
