use data_encoding::BASE32;
use hmac::{Hmac, Mac};
use sha2::Sha256;

type HmacSha256 = Hmac<Sha256>;

pub const PERIOD: u64 = 30;
pub const DIGITS: u32 = 6;

#[derive(Debug, PartialEq, Eq)]
pub enum TotpError {
    InvalidSeed,
}

fn normalise_b32(seed: &str) -> String {
    let mut s: String = seed.chars().filter(|c| !c.is_whitespace()).collect();
    s.make_ascii_uppercase();
    while s.len() % 8 != 0 {
        s.push('=');
    }
    s
}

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

#[cfg(test)]
mod tests {
    use super::*;

    const SEED: &str = "JBSWY3DPEHPK3PXP";

    #[test]
    fn code_is_six_digits_and_stable_within_period() {
        let base = 1_700_000_000u64;
        let a = totp_sha256_at(SEED, base).unwrap();
        let b = totp_sha256_at(SEED, base + 5).unwrap();
        assert_eq!(a.len(), 6);
        assert!(a.chars().all(|c| c.is_ascii_digit()));
        assert_eq!(a, b, "codes within the same period must match");
    }

    #[test]
    fn code_changes_across_period_boundary() {
        let a = totp_sha256_at(SEED, 1_700_000_000).unwrap();
        let b = totp_sha256_at(SEED, 1_700_000_015).unwrap();
        assert_ne!(a, b);
    }

    #[test]
    fn known_vector_matches_reference() {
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
        assert_eq!(
            totp_sha256_at("not base32 !!!", 0),
            Err(TotpError::InvalidSeed)
        );
    }
}
