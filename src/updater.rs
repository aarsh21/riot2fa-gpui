//! Auto-update: check GitHub releases for a newer version and download it.
//! Port of `app/core/updater.py`. The Windows swap/relaunch is handled in
//! `launch_swap`; on other platforms the asset is just downloaded.

use std::io::{Read, Write};
use std::path::PathBuf;

use serde_json::Value;

pub const GITHUB_REPO: &str = "Askin242/RiotGames-Mobile-2FA-Bypass";

fn releases_api() -> String {
    format!("https://api.github.com/repos/{GITHUB_REPO}/releases/latest")
}
fn releases_page() -> String {
    format!("https://github.com/{GITHUB_REPO}/releases/latest")
}

// `tag` and `asset_url` are consumed by the Windows packaged auto-install path
// (download + installer launch); the cross-platform build only reads `version`,
// `url`, and `notes` for the update dialog.
#[allow(dead_code)]
#[derive(Clone, Debug, Default)]
pub struct UpdateInfo {
    pub tag: String,
    pub version: String,
    pub url: String,
    pub asset_url: Option<String>,
    pub notes: String,
}

/// Parse a version string into comparable numeric parts (ignores pre-release).
fn parse_version(version: &str) -> Vec<u64> {
    let v = version.trim_start_matches(['v', 'V']);
    let v = v.split(['-', '+']).next().unwrap_or("");
    v.split('.')
        .map(|p| p.parse::<u64>().unwrap_or(0))
        .collect()
}

/// True when `candidate` is strictly newer than `current`.
fn is_newer(candidate: &str, current: &str) -> bool {
    parse_version(candidate) > parse_version(current)
}

/// True when running as a packaged build. On Windows release builds we assume
/// frozen (the installer/portable exe); elsewhere updates just open the page.
/// Used by the Windows packaged auto-install path.
#[allow(dead_code)]
pub fn is_frozen() -> bool {
    cfg!(all(windows, not(debug_assertions)))
}

/// Return release info if a newer version exists, else None.
pub fn check_for_update(current_version: &str) -> Option<UpdateInfo> {
    let client = reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_secs(8))
        .build()
        .ok()?;
    let resp = client
        .get(releases_api())
        .header("Accept", "application/vnd.github+json")
        .header("User-Agent", "Riot2FA-Desktop")
        .send()
        .ok()?;
    if resp.status().as_u16() != 200 {
        return None;
    }
    let release: Value = resp.json().ok()?;
    let tag = release.get("tag_name").and_then(Value::as_str).unwrap_or("");
    if tag.is_empty() || !is_newer(tag, current_version) {
        return None;
    }
    let assets = release.get("assets").and_then(Value::as_array);
    let find_asset = |name: &str| -> Option<String> {
        assets?.iter().find_map(|a| {
            let n = a.get("name").and_then(Value::as_str)?.to_lowercase();
            if n == name {
                a.get("browser_download_url").and_then(Value::as_str).map(String::from)
            } else {
                None
            }
        })
    };
    let asset_url = find_asset("riot2fa-setup.exe").or_else(|| find_asset("riot2fa.exe"));
    Some(UpdateInfo {
        tag: tag.to_string(),
        version: tag.trim_start_matches(['v', 'V']).to_string(),
        url: release
            .get("html_url")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(String::from)
            .unwrap_or_else(releases_page),
        asset_url,
        notes: release
            .get("body")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string(),
    })
}

/// Download an update asset. `progress(done, total)` is called as bytes arrive.
/// Used by the Windows packaged auto-install path.
#[allow(dead_code)]
pub fn download_update(
    asset_url: &str,
    mut progress: impl FnMut(u64, u64),
) -> Result<PathBuf, String> {
    let is_installer = asset_url
        .rsplit('/')
        .next()
        .map(|s| s.to_lowercase() == "riot2fa-setup.exe")
        .unwrap_or(false);
    let new_path = if is_installer {
        let dir = std::env::temp_dir().join(format!("riot2fa-update-{}", std::process::id()));
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        dir.join("Riot2FA-Setup.exe")
    } else {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        PathBuf::from(format!("{}.new", exe.display()))
    };

    let client = reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_secs(120))
        .build()
        .map_err(|e| e.to_string())?;
    let result = (|| -> Result<(), String> {
        let mut resp = client.get(asset_url).send().map_err(|e| e.to_string())?;
        if !resp.status().is_success() {
            return Err(format!("HTTP {}", resp.status().as_u16()));
        }
        let total = resp.content_length().unwrap_or(0);
        let mut out = std::fs::File::create(&new_path).map_err(|e| e.to_string())?;
        let mut buf = [0u8; 65536];
        let mut done = 0u64;
        loop {
            let n = resp.read(&mut buf).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            out.write_all(&buf[..n]).map_err(|e| e.to_string())?;
            done += n as u64;
            progress(done, total);
        }
        if total != 0 && done < total {
            return Err(format!("Download incomplete ({done} of {total} bytes)."));
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&new_path);
    }
    result.map(|_| new_path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_parsing_and_comparison() {
        assert_eq!(parse_version("v2.1.7"), vec![2, 1, 7]);
        assert_eq!(parse_version("2.1.7-beta+build"), vec![2, 1, 7]);
        assert!(is_newer("2.1.8", "2.1.7"));
        assert!(is_newer("v2.2.0", "2.1.7"));
        assert!(is_newer("3.0.0", "2.9.9"));
        assert!(!is_newer("2.1.7", "2.1.7"));
        assert!(!is_newer("2.1.6", "2.1.7"));
        // Shorter/longer and zero-padding behave like tuple comparison.
        assert!(is_newer("2.1.7.1", "2.1.7"));
        assert!(!is_newer("2.1", "2.1.0"));
    }
}
