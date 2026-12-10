//! TOTP codes (RFC 6238): HMAC-SHA1, 6 digits, 30-second steps (docs/riarscast-1c.md).

use data_encoding::BASE32_NOPAD;
use hmac::{Hmac, Mac};
use sha1::Sha1;

/// Seconds per step.
pub const STEP: u64 = 30;
const DIGITS: u32 = 6;
/// Steps accepted on each side of the current one, for clock drift.
const DRIFT: u64 = 1;
/// Bytes of a new secret (160 bits, as RFC 4226 recommends).
const SECRET_BYTES: usize = 20;

/// A new random secret, Base32 without padding.
pub fn new_secret() -> Result<String, String> {
    let mut key = [0u8; SECRET_BYTES];
    getrandom::getrandom(&mut key).map_err(|e| format!("No random numbers from the system: {e}"))?;
    Ok(BASE32_NOPAD.encode(&key))
}

/// Whether `secret` looks like one `new_secret` makes: Base32 without padding, of
/// exactly that length.
pub fn valid_secret(secret: &str) -> bool {
    secret.len() == BASE32_NOPAD.encode_len(SECRET_BYTES) && BASE32_NOPAD.decode(secret.as_bytes()).is_ok()
}

/// The code for `step`, or `None` when the secret is not valid Base32.
pub fn code_at(secret: &str, step: u64) -> Option<u32> {
    let key = BASE32_NOPAD.decode(secret.as_bytes()).ok()?;
    Some(code_from_key(&key, step, DIGITS))
}

fn code_from_key(key: &[u8], step: u64, digits: u32) -> u32 {
    // HMAC takes a key of any length, so this cannot fail.
    let mut mac = Hmac::<Sha1>::new_from_slice(key).expect("HMAC accepts any key length");
    mac.update(&step.to_be_bytes());
    let hash = mac.finalize().into_bytes();
    let offset = usize::from(hash[19] & 0x0f);
    let binary = u32::from_be_bytes([hash[offset] & 0x7f, hash[offset + 1], hash[offset + 2], hash[offset + 3]]);
    binary % 10u32.pow(digits)
}

/// The step a correct `code` belongs to, if it is within the drift window and later
/// than `last_step` (a step already used never counts again). `code` must be exactly
/// six digits.
pub fn check(secret: &str, code: &str, now_secs: u64, last_step: u64) -> Option<u64> {
    if code.len() != DIGITS as usize || !code.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let wanted: u32 = code.parse().ok()?;
    let key = BASE32_NOPAD.decode(secret.as_bytes()).ok()?;
    let now = now_secs / STEP;
    let mut found = None;
    // Check every step in the window, so the time does not show which one matched.
    for step in now.saturating_sub(DRIFT)..=now + DRIFT {
        if step > last_step && code_from_key(&key, step, DIGITS) == wanted && found.is_none() {
            found = Some(step);
        }
    }
    found
}

/// The URI an authenticator app reads (usually as a QR code).
pub fn uri(username: &str, secret: &str) -> String {
    format!("otpauth://totp/RIARSCast:{username}?secret={secret}&issuer=RIARSCast&algorithm=SHA1&digits=6&period=30")
}

#[cfg(test)]
mod tests {
    use super::*;

    const RFC_KEY: &[u8] = b"12345678901234567890";

    #[test]
    fn rfc_6238_sha1_vectors() {
        // Appendix B, SHA-1, 8 digits.
        for (time, code) in [
            (59u64, 94287082u32),
            (1111111109, 7081804),
            (1111111111, 14050471),
            (1234567890, 89005924),
            (2000000000, 69279037),
            (20000000000, 65353130),
        ] {
            assert_eq!(code_from_key(RFC_KEY, time / STEP, 8), code, "{time}");
            assert_eq!(code_from_key(RFC_KEY, time / STEP, 6), code % 1_000_000, "{time}");
        }
    }

    #[test]
    fn a_code_is_accepted_once_within_the_window() {
        let secret = BASE32_NOPAD.encode(RFC_KEY);
        let now = 1111111111u64;
        let step = now / STEP;
        let code = |s: u64| format!("{:06}", code_at(&secret, s).unwrap());
        assert_eq!(check(&secret, &code(step), now, 0), Some(step));
        assert_eq!(check(&secret, &code(step - 1), now, 0), Some(step - 1));
        assert_eq!(check(&secret, &code(step + 1), now, 0), Some(step + 1));
        assert_eq!(check(&secret, &code(step - 2), now, 0), None);
        assert_eq!(check(&secret, &code(step + 2), now, 0), None);
        // Used or older steps do not count again.
        assert_eq!(check(&secret, &code(step), now, step), None);
        assert_eq!(check(&secret, &code(step - 1), now, step), None);
        assert_eq!(check(&secret, &code(step + 1), now, step), Some(step + 1));
    }

    #[test]
    fn malformed_codes_and_secrets_are_refused() {
        let secret = new_secret().unwrap();
        assert_eq!(secret.len(), 32);
        for bad in ["", "12345", "1234567", "12345a", " 123456", "+12345", "１２３４５６"] {
            assert_eq!(check(&secret, bad, 1_000_000, 0), None, "{bad}");
        }
        assert_eq!(check("not base32!", "123456", 1_000_000, 0), None);
        assert!(code_at("not base32!", 1).is_none());
        assert_ne!(new_secret().unwrap(), secret);
    }

    #[test]
    fn the_uri_names_the_user_and_issuer() {
        let uri = uri("admin", "ABC");
        assert!(uri.starts_with("otpauth://totp/RIARSCast:admin?secret=ABC&issuer=RIARSCast"));
    }
}
