//! TOTP generation for Riot accounts.
//!
//! Riot's 2FA uses HMAC-SHA256 TOTP with a 30-second period and 6 digits.
//! This is a direct port of the original app's `app/core/auth_totp.py`.

use std::time::{SystemTime, UNIX_EPOCH};

use data_encoding::BASE32;
use hmac::{Hmac, Mac};
use sha2::Sha256;

type HmacSha256 = Hmac<Sha256>;

pub const PERIOD: u64 = 30;
pub const DIGITS: u32 = 6;

#[derive(Debug, PartialEq, Eq)]
pub enum TotpError {
    /// The seed is not valid base32.
    InvalidSeed,
}

/// Current unix time in seconds.
pub fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Normalise a user-supplied base32 secret: strip whitespace, uppercase, and pad
/// to a multiple of 8 characters so it decodes the same way Python's
/// `base64.b32decode(s.upper())` does.
fn normalise_b32(seed: &str) -> String {
    let mut s: String = seed.chars().filter(|c| !c.is_whitespace()).collect();
    s.make_ascii_uppercase();
    while s.len() % 8 != 0 {
        s.push('=');
    }
    s
}

/// Generate the SHA-256 TOTP code for `seed` at unix time `t`.
pub fn totp_sha256_at(seed: &str, t: u64) -> Result<String, TotpError> {
    let key = BASE32
        .decode(normalise_b32(seed).as_bytes())
        .map_err(|_| TotpError::InvalidSeed)?;

    let counter = t / PERIOD;
    let msg = counter.to_be_bytes();

    let mut mac = HmacSha256::new_from_slice(&key).map_err(|_| TotpError::InvalidSeed)?;
    mac.update(&msg);
    let h = mac.finalize().into_bytes();

    let offset = (h[h.len() - 1] & 0x0f) as usize;
    let code_int = ((u32::from(h[offset]) & 0x7f) << 24)
        | (u32::from(h[offset + 1]) << 16)
        | (u32::from(h[offset + 2]) << 8)
        | u32::from(h[offset + 3]);
    let code = code_int % 10u32.pow(DIGITS);
    Ok(format!("{code:0width$}", width = DIGITS as usize))
}

/// Generate the current SHA-256 TOTP code for `seed`.
pub fn get_code(seed: &str) -> Result<String, TotpError> {
    totp_sha256_at(seed, now_unix())
}

/// Extract a bare base32 seed from a raw string that may be an
/// `otpauth://`/`http(s)://` URI carrying a `seed=`/`secret=` parameter.
///
/// Port of `extract_seed` in the original app.
pub fn extract_seed(s: &str) -> Option<String> {
    let s = s.trim();
    if s.is_empty() {
        return None;
    }
    let is_uri = s.starts_with("http://") || s.starts_with("https://") || s.starts_with("otpauth://");
    if !is_uri {
        return Some(s.to_string());
    }
    let query = s.split_once('?').map(|(_, q)| q).unwrap_or("");
    for pair in query.split('&') {
        if let Some(v) = pair.strip_prefix("seed=").or_else(|| pair.strip_prefix("secret=")) {
            if !v.is_empty() {
                return Some(url_decode(v));
            }
        }
    }
    None
}

/// Minimal percent-decoding for query parameter values.
fn url_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' if i + 2 < bytes.len() => {
                let hi = (bytes[i + 1] as char).to_digit(16);
                let lo = (bytes[i + 2] as char).to_digit(16);
                if let (Some(hi), Some(lo)) = (hi, lo) {
                    out.push((hi * 16 + lo) as u8);
                    i += 3;
                    continue;
                }
                out.push(bytes[i]);
                i += 1;
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    // A valid base32 secret (RFC 4648). "JBSWY3DPEHPK3PXP" = "Hello!\xDE\xAD\xBE\xEF".
    const SEED: &str = "JBSWY3DPEHPK3PXP";

    #[test]
    fn code_is_six_digits_and_stable_within_period() {
        // t and t+? inside the same 30s window give the same code.
        let base = 1_700_000_000u64; // 1_700_000_000 / 30 == 56_666_666 r 20
        let a = totp_sha256_at(SEED, base).unwrap();
        let b = totp_sha256_at(SEED, base + 5).unwrap();
        assert_eq!(a.len(), 6);
        assert!(a.chars().all(|c| c.is_ascii_digit()));
        assert_eq!(a, b, "codes within the same period must match");
    }

    #[test]
    fn code_changes_across_period_boundary() {
        // 1_700_000_000 is 20s into a window; +15 crosses into the next window.
        let a = totp_sha256_at(SEED, 1_700_000_000).unwrap();
        let b = totp_sha256_at(SEED, 1_700_000_015).unwrap();
        assert_ne!(a, b);
    }

    #[test]
    fn known_vector_matches_reference() {
        // Independently computed with the original Python implementation
        // (base64.b32decode + hmac-sha256, 30s, 6 digits) at t=1_700_000_000.
        let code = totp_sha256_at(SEED, 1_700_000_000).unwrap();
        assert_eq!(code, "049486");
    }

    #[test]
    fn lowercase_and_spaces_are_accepted() {
        let a = totp_sha256_at("JBSWY3DPEHPK3PXP", 1_700_000_000).unwrap();
        let b = totp_sha256_at("jbswy3dp ehpk3pxp", 1_700_000_000).unwrap();
        assert_eq!(a, b);
    }

    #[test]
    fn invalid_seed_errors() {
        assert_eq!(totp_sha256_at("not base32 !!!", 0), Err(TotpError::InvalidSeed));
    }

    #[test]
    fn extract_seed_variants() {
        assert_eq!(extract_seed("  ABCDEF  ").as_deref(), Some("ABCDEF"));
        assert_eq!(
            extract_seed("otpauth://totp/Riot?secret=JBSWY3DP&issuer=Riot").as_deref(),
            Some("JBSWY3DP")
        );
        assert_eq!(
            extract_seed("https://x.y/?foo=1&seed=MYSEED123").as_deref(),
            Some("MYSEED123")
        );
        assert_eq!(extract_seed("https://x.y/?foo=1"), None);
        assert_eq!(extract_seed(""), None);
    }
}
