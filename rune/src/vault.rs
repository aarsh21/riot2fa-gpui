
use std::collections::HashSet;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use base64::alphabet::URL_SAFE;
use base64::engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig};
use base64::Engine;
use data_encoding::BASE32;
use flate2::read::ZlibDecoder;
use flate2::write::ZlibEncoder;
use flate2::Compression;
use serde::de::{Error as DeError, MapAccess, Visitor};
use serde::{Deserialize, Serialize};
use tempfile::NamedTempFile;
use url::Url;

use crate::totp;

const APP_DIR: &str = "Riot2FA-Rune";
const ACCOUNTS_FILE: &str = "accounts.json";
const SHARE_PREFIX: &str = "RIOT2FA1-";

const MAX_SHARE_TEXT_BYTES: usize = 64 * 1024;
const MAX_SHARE_JSON_BYTES: usize = 16 * 1024;

const B64: GeneralPurpose = GeneralPurpose::new(
    &URL_SAFE,
    GeneralPurposeConfig::new().with_decode_padding_mode(DecodePaddingMode::Indifferent),
);

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Account {
    pub name: String,
    pub seed: String,
}

impl<'de> Deserialize<'de> for Account {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        struct AccountVisitor;

        impl<'de> Visitor<'de> for AccountVisitor {
            type Value = Account;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("an account object with name and seed")
            }

            fn visit_map<A>(self, mut map: A) -> Result<Account, A::Error>
            where
                A: MapAccess<'de>,
            {
                let mut name: Option<String> = None;
                let mut seed: Option<String> = None;
                while let Some(key) = map.next_key::<String>()? {
                    match key.as_str() {
                        "name" => {
                            if name.is_some() {
                                return Err(<A::Error as DeError>::duplicate_field("name"));
                            }
                            name = Some(map.next_value()?);
                        }
                        "seed" => {
                            if seed.is_some() {
                                return Err(<A::Error as DeError>::duplicate_field("seed"));
                            }
                            seed = Some(map.next_value()?);
                        }
                        _ => {
                            return Err(<A::Error as DeError>::unknown_field(
                                &key,
                                &["name", "seed"],
                            ))
                        }
                    }
                }
                let name = name.ok_or_else(|| <A::Error as DeError>::missing_field("name"))?;
                let seed = seed.ok_or_else(|| <A::Error as DeError>::missing_field("seed"))?;
                Ok(Account { name, seed })
            }
        }

        deserializer.deserialize_map(AccountVisitor)
    }
}

fn accounts_path_in(config_dir: &Path) -> PathBuf {
    config_dir.join(APP_DIR).join(ACCOUNTS_FILE)
}

fn accounts_path() -> Result<PathBuf, String> {
    let config_dir = dirs::config_dir()
        .ok_or_else(|| "Could not determine the config directory.".to_string())?;
    Ok(accounts_path_in(&config_dir))
}

pub fn load() -> Result<Vec<Account>, String> {
    let path = accounts_path()?;
    load_from_path(&path)
}

pub fn save(accounts: &[Account]) -> Result<(), String> {
    let path = accounts_path()?;
    save_to_path(&path, accounts)
}

pub fn manual(name: &str, secret: &str, existing: &[Account]) -> Result<Account, String> {
    let name = validate_name(name)?;
    let seed = parse_manual_secret(secret)?;
    let account = Account { name, seed };
    ensure_shareable(&account)?;
    if has_seed(existing, &account.seed) {
        return Err("This secret is already in your list.".to_string());
    }
    Ok(account)
}

pub fn import(text: &str, existing: &[Account]) -> Result<Account, String> {
    if text.len() > MAX_SHARE_TEXT_BYTES {
        return Err("The share code is too large.".to_string());
    }
    let packed = text
        .trim()
        .strip_prefix(SHARE_PREFIX)
        .ok_or_else(|| "That doesn't look like a Riot 2FA share code.".to_string())?;
    let packed: String = packed.chars().filter(|c| !c.is_whitespace()).collect();
    if packed.is_empty() {
        return Err(corrupted_share());
    }
    let compressed = B64.decode(packed).map_err(|_| corrupted_share())?;

    let mut decoder = ZlibDecoder::new(compressed.as_slice());
    let mut raw = Vec::new();
    {
        let mut limited = decoder.by_ref().take((MAX_SHARE_JSON_BYTES + 1) as u64);
        limited
            .read_to_end(&mut raw)
            .map_err(|_| corrupted_share())?;
    }
    if raw.len() > MAX_SHARE_JSON_BYTES {
        return Err("The share code expands to too much data.".to_string());
    }
    if decoder.total_in() as usize != compressed.len() {
        return Err(corrupted_share());
    }

    let payload: Account = serde_json::from_slice(&raw).map_err(describe_share_json_error)?;
    let name = validate_name(&payload.name)?;
    let seed = canonical_seed(&payload.seed)?;
    let account = Account { name, seed };
    if has_seed(existing, &account.seed) {
        return Err("This secret is already in your list.".to_string());
    }
    Ok(account)
}

pub fn export(account: &Account) -> String {
    let raw = serde_json::to_vec(account).expect("account serializes");
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::best());
    encoder
        .write_all(&raw)
        .expect("writing compressed share bytes to memory cannot fail");
    let compressed = encoder
        .finish()
        .expect("finishing in-memory compression cannot fail");
    format!("{SHARE_PREFIX}{}", B64.encode(compressed))
}

fn validate_name(name: &str) -> Result<String, String> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        Err("Enter an account name.".to_string())
    } else {
        Ok(trimmed.to_string())
    }
}

fn invalid_secret() -> String {
    "That secret key isn't valid base32.".to_string()
}

fn ensure_shareable(account: &Account) -> Result<(), String> {
    let len = serde_json::to_vec(account)
        .map_err(|_| "Could not encode the account.".to_string())?
        .len();
    if len > MAX_SHARE_JSON_BYTES {
        return Err("The account is too large to save or share.".to_string());
    }
    Ok(())
}

fn canonical_seed(input: &str) -> Result<String, String> {
    let mut cleaned: String = input.chars().filter(|c| !c.is_whitespace()).collect();
    cleaned.make_ascii_uppercase();

    let padded = if cleaned.contains('=') {
        if cleaned.len() % 8 != 0 {
            return Err(invalid_secret());
        }
        cleaned
    } else {
        let mut padded = cleaned;
        while padded.len() % 8 != 0 {
            padded.push('=');
        }
        padded
    };
    let unpadded = padded.trim_end_matches('=');
    if unpadded.is_empty() {
        return Err(invalid_secret());
    }
    BASE32
        .decode(padded.as_bytes())
        .map_err(|_| invalid_secret())?;
    Ok(unpadded.to_string())
}

fn has_seed(existing: &[Account], seed: &str) -> bool {
    existing.iter().any(|account| {
        account.seed == seed
            || canonical_seed(&account.seed)
                .map(|existing_seed| existing_seed == seed)
                .unwrap_or(false)
    })
}

fn parse_manual_secret(input: &str) -> Result<String, String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err("Enter the secret key.".to_string());
    }
    let starts_with_otpauth = trimmed
        .get(..8)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("otpauth:"));
    if starts_with_otpauth {
        return parse_otpauth(trimmed);
    }
    if trimmed.contains("://") {
        return Err("Only otpauth://totp links are supported.".to_string());
    }
    canonical_seed(trimmed)
}

fn parse_otpauth(input: &str) -> Result<String, String> {
    let url = Url::parse(input).map_err(|_| "That otpauth link isn't valid.".to_string())?;
    if !url.scheme().eq_ignore_ascii_case("otpauth")
        || !url
            .host_str()
            .is_some_and(|host| host.eq_ignore_ascii_case("totp"))
    {
        return Err("Only otpauth://totp links are supported.".to_string());
    }

    let mut seen_params = HashSet::new();
    let mut secret: Option<String> = None;
    let mut algorithm: Option<String> = None;
    let mut digits: Option<String> = None;
    let mut period: Option<String> = None;
    for (key, value) in url.query_pairs() {
        if !seen_params.insert(key.to_string()) {
            return Err("The otpauth link repeats a parameter.".to_string());
        }
        match key.as_ref() {
            "secret" => secret = Some(value.into_owned()),
            "algorithm" => algorithm = Some(value.into_owned()),
            "digits" => digits = Some(value.into_owned()),
            "period" => period = Some(value.into_owned()),
            "issuer" => {}
            _ => return Err("The otpauth link has an unsupported parameter.".to_string()),
        }
    }

    let secret = secret.ok_or_else(|| "The otpauth link is missing its secret.".to_string())?;
    if secret.trim().is_empty() {
        return Err("The otpauth link is missing its secret.".to_string());
    }
    let algorithm = algorithm.ok_or_else(|| {
        "The otpauth link must set algorithm=SHA256; SHA1 links are not supported.".to_string()
    })?;
    if !algorithm.eq_ignore_ascii_case("SHA256") {
        return Err("Only SHA256 otpauth links are supported.".to_string());
    }
    if let Some(digits) = digits {
        if digits.parse::<u32>().ok() != Some(totp::DIGITS) {
            return Err(format!("Only {} digits are supported.", totp::DIGITS));
        }
    }
    if let Some(period) = period {
        if period.parse::<u64>().ok() != Some(totp::PERIOD) {
            return Err(format!(
                "Only {} second periods are supported.",
                totp::PERIOD
            ));
        }
    }

    canonical_seed(&secret)
}

fn corrupted_share() -> String {
    "The share code is corrupted or incomplete.".to_string()
}

fn describe_share_json_error(err: serde_json::Error) -> String {
    let message = err.to_string();
    if message.contains("unknown field") {
        "The share code contains extra fields; only name and seed are allowed.".to_string()
    } else if message.contains("duplicate field") {
        "The share code contains duplicate fields.".to_string()
    } else if message.contains("missing field `seed`") {
        "The share code is missing the account seed.".to_string()
    } else if message.contains("missing field `name`") {
        "The share code is missing the account name.".to_string()
    } else {
        corrupted_share()
    }
}

fn validate_account(account: &Account) -> Result<(), String> {
    if account.name.trim().is_empty() {
        return Err("The account name is empty.".to_string());
    }
    let canonical = canonical_seed(&account.seed)
        .map_err(|_| "The account secret isn't valid base32.".to_string())?;
    if canonical != account.seed {
        return Err("The account secret isn't canonical base32.".to_string());
    }
    ensure_shareable(account)
}

fn validate_accounts(accounts: &[Account]) -> Result<(), String> {
    let mut seen = HashSet::new();
    for (index, account) in accounts.iter().enumerate() {
        let position = index + 1;
        validate_account(account).map_err(|err| format!("account {position}: {err}"))?;
        if !seen.insert(account.seed.as_str()) {
            return Err(format!(
                "account {position} duplicates another account's secret"
            ));
        }
    }
    Ok(())
}

fn load_from_path(path: &Path) -> Result<Vec<Account>, String> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(format!("Could not read {}: {err}", path.display())),
    };
    let accounts: Vec<Account> = serde_json::from_str(&text).map_err(|err| {
        format!(
            "Could not parse {}: invalid data at line {}, column {}",
            path.display(),
            err.line(),
            err.column()
        )
    })?;
    validate_accounts(&accounts)
        .map_err(|err| format!("Invalid accounts in {}: {err}", path.display()))?;
    Ok(accounts)
}

fn save_to_path(path: &Path, accounts: &[Account]) -> Result<(), String> {
    validate_accounts(accounts).map_err(|err| format!("Invalid accounts: {err}"))?;
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .ok_or_else(|| "Could not determine the accounts directory.".to_string())?;
    fs::create_dir_all(parent)
        .map_err(|err| format!("Could not create {}: {err}", parent.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(parent, fs::Permissions::from_mode(0o700)).map_err(|err| {
            format!(
                "Could not set owner-only permissions on {}: {err}",
                parent.display()
            )
        })?;
    }

    let mut data = serde_json::to_vec_pretty(accounts)
        .map_err(|_| "Could not encode accounts.".to_string())?;
    data.push(b'\n');

    let mut temp = NamedTempFile::new_in(parent)
        .map_err(|err| format!("Could not create a temporary accounts file: {err}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        temp.as_file()
            .set_permissions(fs::Permissions::from_mode(0o600))
            .map_err(|err| format!("Could not secure the temporary accounts file: {err}"))?;
    }
    temp.write_all(&data)
        .map_err(|err| format!("Could not write accounts: {err}"))?;
    temp.as_file()
        .sync_all()
        .map_err(|err| format!("Could not sync accounts: {err}"))?;
    temp.persist(path)
        .map_err(|err| format!("Could not save {}: {}", path.display(), err.error))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;
    use std::collections::BTreeSet;

    const SEED: &str = "JBSWY3DPEHPK3PXP";
    const SEED_2: &str = "MZXW6YTBOI";

    fn account(name: &str, seed: &str) -> Account {
        Account {
            name: name.to_string(),
            seed: seed.to_string(),
        }
    }

    fn compress(raw: &[u8]) -> Vec<u8> {
        let mut encoder = ZlibEncoder::new(Vec::new(), Compression::best());
        encoder.write_all(raw).unwrap();
        encoder.finish().unwrap()
    }

    fn make_share(json: &str) -> String {
        format!("{SHARE_PREFIX}{}", B64.encode(compress(json.as_bytes())))
    }

    fn share_json(code: &str) -> String {
        let packed = code.strip_prefix(SHARE_PREFIX).unwrap();
        let compressed = B64.decode(packed).unwrap();
        let mut decoder = ZlibDecoder::new(compressed.as_slice());
        let mut raw = String::new();
        decoder.read_to_string(&mut raw).unwrap();
        raw
    }

    #[test]
    fn canonical_seed_normalises_valid_input() {
        assert_eq!(canonical_seed(SEED).unwrap(), SEED);
        assert_eq!(canonical_seed("jbswy3dp ehpk3pxp").unwrap(), SEED);
        assert_eq!(canonical_seed("  JBSWY3DP\tEHPK3PXP\n").unwrap(), SEED);
        assert_eq!(canonical_seed("MZXW6").unwrap(), "MZXW6");
        assert_eq!(canonical_seed("MZXW6===").unwrap(), "MZXW6");
        assert_eq!(canonical_seed("mzxw6===").unwrap(), "MZXW6");
    }

    #[test]
    fn canonical_seed_rejects_invalid_and_noncanonical_input() {
        for bad in [
            "",
            "   ",
            "not base32 !!!",
            "A",
            "ABC",
            "AB",
            "JBSWY3DPEHPK3PX0",
            "JBSWY3DP=EHPK3PXP",
            "MZXW6=",
            "MZXW6====",
            "JBSWY3DPEHPK3PXP====",
            "JBSWY3DPEHPK3PXP========",
            "====",
            "JBü",
        ] {
            assert!(
                canonical_seed(bad).is_err(),
                "expected rejection for {bad:?}"
            );
        }
    }

    #[test]
    fn manual_validates_name_secret_and_duplicates() {
        let added = manual("  Alice  ", "jbswy3dp ehpk3pxp", &[]).unwrap();
        assert_eq!(added, account("Alice", SEED));

        for name in ["", "   ", "\t\n"] {
            let err = manual(name, SEED, &[]).unwrap_err();
            assert!(err.to_ascii_lowercase().contains("name"), "{err}");
        }
        for secret in ["", "   "] {
            let err = manual("Alice", secret, &[]).unwrap_err();
            assert!(err.to_ascii_lowercase().contains("secret"), "{err}");
        }
        let err = manual("Alice", "not base32!", &[]).unwrap_err();
        assert!(err.to_ascii_lowercase().contains("base32"), "{err}");

        let existing = vec![account("Alice", SEED)];
        let err = manual("Someone else", "jbswy3dpehpk3pxp", &existing).unwrap_err();
        assert!(err.contains("already"), "{err}");
        assert_eq!(
            manual("Alice", SEED_2, &existing).unwrap(),
            account("Alice", SEED_2)
        );
    }

    #[test]
    fn manual_accepts_compatible_otpauth_links() {
        let full = format!(
            "otpauth://totp/Example:alice?secret={SEED}&issuer=Example&algorithm=SHA256&digits=6&period=30"
        );
        assert_eq!(manual("Alice", &full, &[]).unwrap(), account("Alice", SEED));

        let minimal = "otpauth://totp/alice?secret=jbswy3dp%20ehpk3pxp&algorithm=sha256";
        assert_eq!(
            manual("Alice", minimal, &[]).unwrap(),
            account("Alice", SEED)
        );

        let with_trimmed_padding =
            "otpauth://totp/alice?secret=MZXW6YTBOI%3D%3D%3D%3D%3D%3D&algorithm=SHA256&digits=6&period=30";
        assert_eq!(
            manual("Alice", with_trimmed_padding, &[]).unwrap(),
            account("Alice", SEED_2)
        );
    }

    #[test]
    fn manual_rejects_incompatible_otpauth_links() {
        let cases = [
            format!("otpauth://totp/alice?secret={SEED}"),
            format!("otpauth://totp/alice?secret={SEED}&algorithm=SHA1"),
            format!("otpauth://totp/alice?secret={SEED}&algorithm=SHA512"),
            format!("otpauth://totp/alice?secret={SEED}&algorithm=SHA256&digits=8"),
            format!("otpauth://totp/alice?secret={SEED}&algorithm=SHA256&digits=abc"),
            format!("otpauth://totp/alice?secret={SEED}&algorithm=SHA256&period=60"),
            format!("otpauth://totp/alice?secret={SEED}&algorithm=SHA256&period=0"),
            format!("otpauth://totp/alice?secret={SEED}&algorithm=SHA256&unknown=1"),
            format!("otpauth://totp/alice?secret={SEED}&secret={SEED_2}&algorithm=SHA256"),
            format!("otpauth://totp/alice?secret={SEED}&algorithm=SHA256&algorithm=SHA256"),
            "otpauth://totp/alice?algorithm=SHA256".to_string(),
            format!("otpauth://totp/alice?secret={SEED}&issuer=Example"),
            format!("otpauth://hotp/alice?secret={SEED}&algorithm=SHA256&counter=1"),
            format!("https://example.test/?seed={SEED}"),
            format!("http://example.test/?seed={SEED}"),
            "otpauth://totp/alice?secret=not-base32&algorithm=SHA256".to_string(),
            "otpauth://totp/alice?secret={bad".to_string(),
        ];
        for link in cases {
            assert!(manual("Alice", &link, &[]).is_err(), "accepted {link}");
        }

        let err = manual("Alice", &format!("otpauth://totp/a?secret={SEED}"), &[]).unwrap_err();
        assert!(err.contains("algorithm"), "{err}");
        let err = manual(
            "Alice",
            &format!("otpauth://totp/a?secret={SEED}&algorithm=SHA1"),
            &[],
        )
        .unwrap_err();
        assert!(err.contains("SHA1") || err.contains("SHA256"), "{err}");
    }

    #[test]
    fn export_contains_only_name_and_seed_and_round_trips() {
        let acct = account("Alice", SEED);
        let code = export(&acct);
        assert!(code.starts_with(SHARE_PREFIX));

        let raw = share_json(&code);
        let value: Value = serde_json::from_str(&raw).unwrap();
        let object = value.as_object().unwrap();
        assert_eq!(object.len(), 2);
        let keys: BTreeSet<_> = object.keys().map(String::as_str).collect();
        assert_eq!(keys, BTreeSet::from(["name", "seed"]));
        assert_eq!(object["name"], "Alice");
        assert_eq!(object["seed"], SEED);

        assert_eq!(import(&code, &[]).unwrap(), acct);

        let unicode = account("Üser #1 \"quoted\"", SEED_2);
        assert_eq!(import(&export(&unicode), &[]).unwrap(), unicode);
    }

    #[test]
    fn account_json_size_boundary_round_trips_and_rejects_overflow() {
        let base_len = serde_json::to_vec(&account("a", SEED)).unwrap().len();
        let mut name = String::from("a");
        name.push_str(&"\"".repeat((MAX_SHARE_JSON_BYTES - base_len) / 2));
        let at_limit = account(&name, SEED);
        assert_eq!(
            serde_json::to_vec(&at_limit).unwrap().len(),
            MAX_SHARE_JSON_BYTES
        );
        assert!(at_limit.name.len() < MAX_SHARE_JSON_BYTES);

        let made = manual(&name, SEED, &[]).unwrap();
        assert_eq!(made, at_limit);
        assert_eq!(import(&export(&made), &[]).unwrap(), at_limit);

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Riot2FA-Rune").join("accounts.json");
        save_to_path(&path, &[at_limit.clone()]).unwrap();
        assert_eq!(load_from_path(&path).unwrap(), vec![at_limit.clone()]);

        let mut over_name = name;
        over_name.push('a');
        let over_limit = account(&over_name, SEED);
        assert_eq!(
            serde_json::to_vec(&over_limit).unwrap().len(),
            MAX_SHARE_JSON_BYTES + 1
        );
        assert!(manual(&over_name, SEED, &[]).is_err());
        assert!(save_to_path(&path, &[over_limit.clone()]).is_err());
        fs::write(&path, serde_json::to_vec(&[&over_limit]).unwrap()).unwrap();
        assert!(load_from_path(&path).is_err());
        assert!(import(&export(&over_limit), &[]).is_err());
    }

    #[test]
    fn errors_do_not_reflect_user_values_or_serde_details() {
        let marker = "MARKER_SECRET_42";

        let err = manual("Alice", marker, &[]).unwrap_err();
        assert!(!err.contains(marker), "{err}");
        let link = format!("otpauth://totp/a?secret={SEED}&algorithm={marker}");
        let err = manual("Alice", &link, &[]).unwrap_err();
        assert!(!err.contains(marker), "{err}");
        let link = format!("otpauth://totp/a?secret={SEED}&algorithm=SHA256&{marker}=1");
        let err = manual("Alice", &link, &[]).unwrap_err();
        assert!(!err.contains(marker), "{err}");

        let share = make_share(&format!(
            r#"{{"name":"Alice","seed":"{SEED}","{marker}":"x"}}"#
        ));
        let err = import(&share, &[]).unwrap_err();
        assert!(!err.contains(marker), "{err}");

        let existing = vec![account("Existing", SEED)];
        let dup = make_share(&format!(r#"{{"name":"{marker}","seed":"{SEED}"}}"#));
        let err = import(&dup, &existing).unwrap_err();
        assert!(!err.contains(marker), "{err}");

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Riot2FA-Rune").join("accounts.json");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(
            &path,
            format!(r#"[{{"name":"Alice","seed":"{SEED}","{marker}":1}}]"#),
        )
        .unwrap();
        let err = load_from_path(&path).unwrap_err();
        assert!(err.contains("Could not parse"), "{err}");
        assert!(!err.contains(marker), "{err}");
    }

    #[test]
    fn import_accepts_name_and_seed_payloads() {
        let code = make_share(r#"{"name":"Alice","seed":"JBSWY3DPEHPK3PXP"}"#);
        assert_eq!(import(&code, &[]).unwrap(), account("Alice", SEED));

        let normalized = make_share(r#"{"name":"  Alice  ","seed":"jbswy3dp ehpk3pxp"}"#);
        assert_eq!(import(&normalized, &[]).unwrap(), account("Alice", SEED));

        let wrapped = format!("  {}\n{}\t", &code[..20], &code[20..]);
        assert_eq!(import(&wrapped, &[]).unwrap(), account("Alice", SEED));
    }

    #[test]
    fn import_rejects_extra_fields_and_invalid_payloads() {
        let extra_fields = [
            r#"{"name":"Alice","seed":"JBSWY3DPEHPK3PXP","puuid":"abc"}"#,
            r#"{"name":"Alice","seed":"JBSWY3DPEHPK3PXP","sso":{"ssid":"x"}}"#,
            r#"{"name":"Alice","seed":"JBSWY3DPEHPK3PXP","access_token":"tok"}"#,
            r#"{"name":"Alice","seed":"JBSWY3DPEHPK3PXP","sso_expires":1}"#,
            r#"{"name":"Alice","seed":"JBSWY3DPEHPK3PXP","issuer":"Example"}"#,
        ];
        for json in extra_fields {
            let err = import(&make_share(json), &[]).unwrap_err();
            assert!(err.contains("extra fields"), "unexpected error: {err}");
        }

        let missing_name = make_share(r#"{"seed":"JBSWY3DPEHPK3PXP"}"#);
        assert!(import(&missing_name, &[]).unwrap_err().contains("name"));
        let missing_seed = make_share(r#"{"name":"Alice"}"#);
        assert!(import(&missing_seed, &[])
            .unwrap_err()
            .contains("missing the account seed"));

        let duplicate_name =
            make_share(r#"{"name":"Alice","name":"Bob","seed":"JBSWY3DPEHPK3PXP"}"#);
        assert!(import(&duplicate_name, &[])
            .unwrap_err()
            .contains("duplicate"));
        let duplicate_seed =
            make_share(r#"{"name":"Alice","seed":"JBSWY3DPEHPK3PXP","seed":"MZXW6YTBOI"}"#);
        assert!(import(&duplicate_seed, &[])
            .unwrap_err()
            .contains("duplicate"));

        for json in [
            r#"{"name":"","seed":"JBSWY3DPEHPK3PXP"}"#,
            r#"{"name":"   ","seed":"JBSWY3DPEHPK3PXP"}"#,
            r#"{"name":"Alice","seed":""}"#,
            r#"{"name":"Alice","seed":"not base32"}"#,
            r#"{"name":123,"seed":"JBSWY3DPEHPK3PXP"}"#,
            r#"{"name":"Alice","seed":["JBSWY3DPEHPK3PXP"]}"#,
            r#"["Alice","JBSWY3DPEHPK3PXP"]"#,
            r#"["Alice","JBSWY3DPEHPK3PXP",null]"#,
            "[]",
            "null",
            r#""Alice""#,
        ] {
            assert!(import(&make_share(json), &[]).is_err(), "accepted {json}");
        }

        let array_payload = make_share(r#"["Alice","JBSWY3DPEHPK3PXP"]"#);
        assert_eq!(import(&array_payload, &[]).unwrap_err(), corrupted_share());
        let trailing_json = make_share(r#"{"name":"Alice","seed":"JBSWY3DPEHPK3PXP"} trailing"#);
        assert_eq!(import(&trailing_json, &[]).unwrap_err(), corrupted_share());
        let trailing_object = make_share(
            r#"{"name":"Alice","seed":"JBSWY3DPEHPK3PXP"}{"name":"Bob","seed":"MZXW6YTBOI"}"#,
        );
        assert_eq!(
            import(&trailing_object, &[]).unwrap_err(),
            corrupted_share()
        );

        let existing = vec![account("Other", SEED)];
        let dup = make_share(r#"{"name":"Alice","seed":"JBSWY3DPEHPK3PXP"}"#);
        let err = import(&dup, &existing).unwrap_err();
        assert!(err.contains("already"), "{err}");
    }

    #[test]
    fn import_rejects_corrupt_and_oversized_share_codes() {
        assert!(import("hello", &[])
            .unwrap_err()
            .contains("doesn't look like"));
        assert!(import("RIOT2FA1-", &[]).is_err());
        assert!(import("RIOT2FA1-!!!!", &[]).is_err());

        let not_zlib = format!("{SHARE_PREFIX}{}", B64.encode(b"not zlib"));
        assert!(import(&not_zlib, &[]).is_err());

        assert!(import(&make_share("not json"), &[]).is_err());
        assert!(import(&make_share(r#"{"name":"Alice","seed":}"#), &[]).is_err());

        let mut trailing_compressed = compress(br#"{"name":"Alice","seed":"JBSWY3DPEHPK3PXP"}"#);
        trailing_compressed.extend_from_slice(b"trailing");
        let trailing = format!("{SHARE_PREFIX}{}", B64.encode(trailing_compressed));
        assert_eq!(import(&trailing, &[]).unwrap_err(), corrupted_share());

        let mut double_stream = compress(br#"{"name":"Alice","seed":"JBSWY3DPEHPK3PXP"}"#);
        double_stream.extend_from_slice(&compress(br#"{"name":"Bob","seed":"MZXW6YTBOI"}"#));
        let double_stream = format!("{SHARE_PREFIX}{}", B64.encode(double_stream));
        assert_eq!(import(&double_stream, &[]).unwrap_err(), corrupted_share());

        let mut truncated = compress(br#"{"name":"Alice","seed":"JBSWY3DPEHPK3PXP"}"#);
        truncated.pop();
        let truncated = format!("{SHARE_PREFIX}{}", B64.encode(truncated));
        assert_eq!(import(&truncated, &[]).unwrap_err(), corrupted_share());

        let huge_name = "A".repeat(1_000_000);
        let bomb = make_share(&format!(
            r#"{{"name":"{huge_name}","seed":"JBSWY3DPEHPK3PXP"}}"#
        ));
        assert!(
            bomb.len() < MAX_SHARE_TEXT_BYTES,
            "bomb should be compressed"
        );
        let err = import(&bomb, &[]).unwrap_err();
        assert!(err.contains("too much data"), "{err}");

        let oversized = format!("{SHARE_PREFIX}{}", "A".repeat(MAX_SHARE_TEXT_BYTES));
        let err = import(&oversized, &[]).unwrap_err();
        assert!(err.contains("too large"), "{err}");
    }

    #[test]
    fn accounts_path_is_in_separate_rune_directory() {
        let base = Path::new("/tmp/example-config");
        let path = accounts_path_in(base);
        assert_eq!(path, base.join("Riot2FA-Rune").join("accounts.json"));
        assert_ne!(path, base.join("Riot2FA").join("accounts.json"));

        if let Some(config_dir) = dirs::config_dir() {
            assert_eq!(
                accounts_path().unwrap(),
                config_dir.join("Riot2FA-Rune").join("accounts.json")
            );
        }
    }

    #[test]
    fn load_missing_file_is_empty_and_reports_errors() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Riot2FA-Rune").join("accounts.json");
        assert_eq!(load_from_path(&path).unwrap(), Vec::<Account>::new());

        let app_dir = path.parent().unwrap();
        fs::create_dir_all(app_dir).unwrap();

        fs::write(&path, "{not json").unwrap();
        let err = load_from_path(&path).unwrap_err();
        assert!(err.contains("parse"), "{err}");

        let bad_documents = [
            r#"[{"name":"Alice","seed":"JBSWY3DPEHPK3PXP","sso":{"ssid":"x"}}]"#,
            r#"[{"name":"Alice","seed":"JBSWY3DPEHPK3PXP","access_token":"tok"}]"#,
            r#"[["Alice","JBSWY3DPEHPK3PXP"]]"#,
            r#"[{"name":"Alice","name":"Bob","seed":"JBSWY3DPEHPK3PXP"}]"#,
            r#"[{"name":"Alice","seed":"JBSWY3DPEHPK3PXP","seed":"MZXW6YTBOI"}]"#,
            r#"[{"name":"Alice","seed":"JBSWY3DPEHPK3PXP"}] trailing"#,
            r#"{"name":"Alice","seed":"JBSWY3DPEHPK3PXP"}"#,
            r#"[{"name":"","seed":"JBSWY3DPEHPK3PXP"}]"#,
            r#"[{"name":"Alice","seed":"jbswy3dpehpk3pxp"}]"#,
            r#"[{"name":"Alice","seed":"not base32"}]"#,
            r#"[{"name":"A","seed":"JBSWY3DPEHPK3PXP"},{"name":"B","seed":"JBSWY3DPEHPK3PXP"}]"#,
        ];
        for document in bad_documents {
            fs::write(&path, document).unwrap();
            assert!(load_from_path(&path).is_err(), "accepted {document}");
        }

        fs::write(&path, [0xff, 0xfe, 0xfd]).unwrap();
        assert!(load_from_path(&path).is_err());

        fs::write(&path, "[]").unwrap();
        assert_eq!(load_from_path(&path).unwrap(), Vec::<Account>::new());

        fs::remove_file(&path).unwrap();
        fs::create_dir(&path).unwrap();
        let err = load_from_path(&path).unwrap_err();
        assert!(err.contains("read"), "{err}");
    }

    #[test]
    fn save_is_atomic_owner_only_and_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let app_dir = dir.path().join("Riot2FA-Rune");
        let path = app_dir.join("accounts.json");
        let accounts = vec![account("Alice", SEED), account("Bob", SEED_2)];

        save_to_path(&path, &accounts).unwrap();
        assert_eq!(load_from_path(&path).unwrap(), accounts);

        let text = fs::read_to_string(&path).unwrap();
        assert!(text.ends_with('\n'));
        let value: Value = serde_json::from_str(&text).unwrap();
        let array = value.as_array().unwrap();
        assert_eq!(array.len(), 2);
        for item in array {
            let object = item.as_object().unwrap();
            let keys: BTreeSet<_> = object.keys().map(String::as_str).collect();
            assert_eq!(keys, BTreeSet::from(["name", "seed"]));
        }

        let mut entries: Vec<_> = fs::read_dir(&app_dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        entries.sort();
        assert_eq!(entries, vec![std::ffi::OsString::from("accounts.json")]);

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&app_dir).unwrap().permissions().mode() & 0o777,
                0o700
            );
            assert_eq!(
                fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }

        let replacement = vec![account("Carol", SEED_2)];
        save_to_path(&path, &replacement).unwrap();
        assert_eq!(load_from_path(&path).unwrap(), replacement);

        save_to_path(&path, &[]).unwrap();
        assert_eq!(load_from_path(&path).unwrap(), Vec::<Account>::new());
    }

    #[cfg(unix)]
    #[test]
    fn save_tightens_existing_permissions() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let app_dir = dir.path().join("Riot2FA-Rune");
        let path = app_dir.join("accounts.json");
        fs::create_dir_all(&app_dir).unwrap();
        fs::set_permissions(&app_dir, fs::Permissions::from_mode(0o755)).unwrap();
        fs::write(&path, "[]").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();

        save_to_path(&path, &[account("Alice", SEED)]).unwrap();
        assert_eq!(
            fs::metadata(&app_dir).unwrap().permissions().mode() & 0o777,
            0o700
        );
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }

    #[test]
    fn save_rejects_invalid_accounts_without_writing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Riot2FA-Rune").join("accounts.json");
        save_to_path(&path, &[account("Alice", SEED)]).unwrap();
        let before = fs::read(&path).unwrap();

        let bad_batches = [
            vec![account("", SEED)],
            vec![account("   ", SEED)],
            vec![account("Alice", "not base32")],
            vec![account("Alice", "jbswy3dpehpk3pxp")],
            vec![account("Alice", SEED), account("Bob", SEED)],
        ];
        for batch in bad_batches {
            assert!(save_to_path(&path, &batch).is_err());
            assert_eq!(fs::read(&path).unwrap(), before);
        }

        let new_path = dir.path().join("Riot2FA-Rune").join("other.json");
        assert!(save_to_path(&new_path, &[account("Alice", "bad")]).is_err());
        assert!(!new_path.exists());
    }
}
