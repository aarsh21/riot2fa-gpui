//! Account persistence.
//!
//! Mirrors the original app: a JSON array of account objects, each with at least
//! `name` and `seed`. On Windows this lives in `%APPDATA%\Riot2FA\accounts.json`
//! (the original path); on other platforms it uses the OS config directory so
//! the app is usable there too.

use std::fs;
use std::io;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// A single Riot account. Unknown fields (the RSO session: `sso`, `sso_expires`,
/// `access_token`, …) are preserved verbatim through `extra` so files written by
/// the original Python app round-trip losslessly.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Account {
    pub name: String,
    pub seed: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub puuid: Option<String>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Account {
    pub fn new(name: impl Into<String>, seed: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            seed: seed.into(),
            puuid: None,
            extra: Map::new(),
        }
    }
}

/// Directory holding the app's data (`…/Riot2FA`).
pub fn data_dir() -> PathBuf {
    let base = dirs::config_dir().unwrap_or_else(|| PathBuf::from("."));
    base.join("Riot2FA")
}

/// Path to `accounts.json`.
pub fn accounts_file() -> PathBuf {
    data_dir().join("accounts.json")
}

/// Load the saved accounts, or an empty list if the file does not exist.
pub fn load_accounts() -> Vec<Account> {
    let path = accounts_file();
    let Ok(text) = fs::read_to_string(&path) else {
        return Vec::new();
    };
    serde_json::from_str(&text).unwrap_or_default()
}

/// Write the accounts to disk, creating the data directory if needed.
pub fn save_accounts(accounts: &[Account]) -> io::Result<()> {
    let dir = data_dir();
    fs::create_dir_all(&dir)?;
    let text = serde_json::to_string_pretty(accounts)?;
    fs::write(accounts_file(), text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_known_and_unknown_fields() {
        // An account as the Python app would write it, including session fields.
        let json = r#"[
          {"name":"Player#EUW","seed":"JBSWY3DPEHPK3PXP","puuid":"abc-123",
           "sso":{"ssid":"x"},"sso_expires":1799999999,"access_token":"tok"}
        ]"#;
        let accts: Vec<Account> = serde_json::from_str(json).unwrap();
        assert_eq!(accts.len(), 1);
        assert_eq!(accts[0].name, "Player#EUW");
        assert_eq!(accts[0].seed, "JBSWY3DPEHPK3PXP");
        assert_eq!(accts[0].puuid.as_deref(), Some("abc-123"));
        // Session fields survive in `extra`.
        assert_eq!(accts[0].extra.get("access_token").unwrap(), "tok");
        assert!(accts[0].extra.contains_key("sso"));
        assert_eq!(accts[0].extra.get("sso_expires").unwrap(), 1799999999i64);

        // Re-serialising preserves every field.
        let out = serde_json::to_value(&accts[0]).unwrap();
        assert_eq!(out.get("name").unwrap(), "Player#EUW");
        assert_eq!(out.get("access_token").unwrap(), "tok");
        assert_eq!(out.get("sso_expires").unwrap(), 1799999999i64);
    }

    #[test]
    fn minimal_account_has_no_null_puuid() {
        let a = Account::new("Me", "SEED");
        let out = serde_json::to_value(&a).unwrap();
        // puuid is omitted entirely rather than written as null.
        assert!(out.get("puuid").is_none());
        assert_eq!(out.get("name").unwrap(), "Me");
    }
}
