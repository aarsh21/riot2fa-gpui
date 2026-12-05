//! Encode/decode an account as a single shareable string.
//!
//! Same format as the original app (`app/core/share.py`), so codes move freely
//! between the Python and Rust versions:
//! `RIOT2FA1-` + urlsafe-base64(zlib(json)), carrying `name`, `seed`, and when
//! present `puuid`, `sso`, and `access_token`.

use std::io::{Read, Write};

use base64::alphabet::URL_SAFE;
use base64::engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig};
use base64::Engine;
use flate2::read::ZlibDecoder;
use flate2::write::ZlibEncoder;
use flate2::Compression;
use serde_json::{Map, Value};

use crate::store::Account;

pub const SHARE_PREFIX: &str = "RIOT2FA1-";

const B64: GeneralPurpose = GeneralPurpose::new(
    &URL_SAFE,
    GeneralPurposeConfig::new().with_decode_padding_mode(DecodePaddingMode::Indifferent),
);

/// Session fields carried in a share code besides name, seed, and puuid.
const EXTRA_FIELDS: [&str; 2] = ["sso", "access_token"];

pub fn export_account(account: &Account) -> String {
    let mut payload = Map::new();
    payload.insert("name".into(), account.name.clone().into());
    payload.insert("seed".into(), account.seed.clone().into());
    if let Some(puuid) = &account.puuid {
        payload.insert("puuid".into(), puuid.clone().into());
    }
    for key in EXTRA_FIELDS {
        if let Some(v) = account.extra.get(key).filter(|v| !v.is_null()) {
            payload.insert(key.into(), v.clone());
        }
    }
    let raw = serde_json::to_vec(&Value::Object(payload)).expect("JSON map serialises");
    let mut enc = ZlibEncoder::new(Vec::new(), Compression::best());
    enc.write_all(&raw).expect("writing to a Vec cannot fail");
    let packed = enc.finish().expect("writing to a Vec cannot fail");
    format!("{SHARE_PREFIX}{}", B64.encode(packed))
}

pub fn import_account(text: &str) -> Result<Account, String> {
    let packed = text
        .trim()
        .strip_prefix(SHARE_PREFIX)
        .ok_or("That doesn't look like a Riot 2FA share code.")?;
    let corrupted = || "The share code is corrupted or incomplete.".to_string();
    // Like Python's b64decode, ignore whitespace from wrapped or pasted codes.
    let packed: String = packed.chars().filter(|c| !c.is_whitespace()).collect();
    let compressed = B64.decode(packed).map_err(|_| corrupted())?;
    let mut raw = Vec::new();
    ZlibDecoder::new(&compressed[..])
        .read_to_end(&mut raw)
        .map_err(|_| corrupted())?;
    let data: Map<String, Value> = serde_json::from_slice(&raw).map_err(|_| corrupted())?;

    let seed = data
        .get("seed")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or("The share code is missing the account seed.")?;
    let name = data
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("Imported account");
    let mut account = Account::new(name, seed);
    account.puuid = data.get("puuid").and_then(Value::as_str).map(String::from);
    for key in EXTRA_FIELDS {
        if let Some(v) = data.get(key) {
            account.extra.insert(key.into(), v.clone());
        }
    }
    Ok(account)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Produced by the original Python `export_account` for an account that also
    /// had `sso_expires`, which share codes deliberately leave out.
    const PYTHON_CODE: &str = "RIOT2FA1-eNqrVspLzE1VslIKyEmsTC1Sdg0NV9JRKk5NTQGKeTkFh0cauwS4egR4GwdEBABlCkpLM0FSiUnJuoZGxiC1xflKVtVACixebKhUq6OUmJycWlwcX5KfnZoHFATSSrUAntQgUQ==";

    #[test]
    fn imports_code_made_by_python_app() {
        let a = import_account(PYTHON_CODE).unwrap();
        assert_eq!(a.name, "Player#EUW");
        assert_eq!(a.seed, "JBSWY3DPEHPK3PXP");
        assert_eq!(a.puuid.as_deref(), Some("abc-123"));
        assert_eq!(a.extra["access_token"], "tok");
        assert_eq!(a.extra["sso"]["ssid"], "s1");
        assert!(!a.extra.contains_key("sso_expires"));
    }

    #[test]
    fn export_drops_local_only_fields_and_round_trips() {
        let mut a = import_account(PYTHON_CODE).unwrap();
        a.extra.insert("sso_expires".into(), 99.into());
        let back = import_account(&export_account(&a)).unwrap();
        assert!(!back.extra.contains_key("sso_expires"));
        a.extra.remove("sso_expires");
        assert_eq!(back, a);
    }

    #[test]
    fn rejects_bad_codes() {
        assert!(import_account("hello").unwrap_err().contains("doesn't look like"));
        assert!(import_account("RIOT2FA1-!!!!").unwrap_err().contains("corrupted"));
        // Valid envelope, but the payload has no seed.
        let no_seed = {
            let mut enc = ZlibEncoder::new(Vec::new(), Compression::best());
            enc.write_all(br#"{"name":"x"}"#).unwrap();
            format!("{SHARE_PREFIX}{}", B64.encode(enc.finish().unwrap()))
        };
        assert!(import_account(&no_seed).unwrap_err().contains("missing the account seed"));
    }
}
