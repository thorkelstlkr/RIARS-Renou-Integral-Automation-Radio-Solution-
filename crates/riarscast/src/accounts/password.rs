//! Passwords: Argon2id hashes and the policy for new ones (docs/riarscast-1c.md).

use std::sync::OnceLock;

use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use argon2::{Algorithm, Argon2, Params, Version};
use unicode_normalization::UnicodeNormalization;

pub const MIN_CHARS: usize = 12;
pub const MAX_CHARS: usize = 128;
/// OWASP's Argon2id settings: 19 MiB, 2 passes, 1 lane.
const MEMORY_KIB: u32 = 19_456;
const PASSES: u32 = 2;
const LANES: u32 = 1;

/// NFC, so a password typed with accents on any system is the same password. Callers
/// apply it before `check_policy`, `hash` and `verify`.
pub fn normalize(password: &str) -> String {
    password.nfc().collect()
}

fn argon2() -> Argon2<'static> {
    let params = Params::new(MEMORY_KIB, PASSES, LANES, None).expect("fixed Argon2 parameters are valid");
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
}

/// The PHC string to store for `password`.
pub fn hash(password: &str) -> Result<String, String> {
    let mut salt = [0u8; 16];
    getrandom::getrandom(&mut salt).map_err(|e| format!("No random numbers from the system: {e}"))?;
    let salt = SaltString::encode_b64(&salt).map_err(|e| format!("Cannot encode the salt: {e}"))?;
    argon2()
        .hash_password(password.as_bytes(), &salt)
        .map(|h| h.to_string())
        .map_err(|e| format!("Cannot hash the password: {e}"))
}

/// Whether `password` matches the stored PHC string. The parameters come from the
/// string, so hashes made with other settings keep working.
pub fn verify(password: &str, phc: &str) -> bool {
    match PasswordHash::new(phc) {
        Ok(parsed) => Argon2::default().verify_password(password.as_bytes(), &parsed).is_ok(),
        Err(_) => false,
    }
}

/// A hash with the same parameters as real ones, made once from a fixed salt (no
/// randomness, so it cannot fail).
fn dummy_phc() -> &'static str {
    static DUMMY: OnceLock<String> = OnceLock::new();
    DUMMY.get_or_init(|| {
        let salt = SaltString::from_b64("cmlhcnNjYXN0ZHVtbXlzYWx0").expect("fixed salt is valid Base64");
        argon2()
            .hash_password(b"riarscast dummy password, never used", &salt)
            .expect("fixed Argon2 input is valid")
            .to_string()
    })
}

/// Build the dummy hash ahead of time, so the first `dummy_verify` is not slower.
pub fn warm_up() {
    let _ = dummy_phc();
}

/// Spend the time of exactly one verification, for a user that does not exist, so the
/// answer takes as long as for one that does.
pub fn dummy_verify(password: &str) {
    let _ = verify(password, dummy_phc());
}

/// Refuse passwords that are short, too long, have control characters, or are easy to
/// guess (zxcvbn score below 3, with the user name and "riarscast" as known words).
pub fn check_policy(username: &str, password: &str) -> Result<(), String> {
    let chars = password.chars().count();
    if chars < MIN_CHARS {
        return Err(format!("The password needs at least {MIN_CHARS} characters"));
    }
    if chars > MAX_CHARS {
        return Err(format!("The password can have at most {MAX_CHARS} characters"));
    }
    if password.chars().any(char::is_control) {
        return Err("The password cannot have control characters".to_string());
    }
    let score = zxcvbn::zxcvbn(password, &[username, "riarscast", "radio"]).score();
    if (score as u8) < 3 {
        return Err("The password is too easy to guess; a few unrelated words work well".to_string());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hash_verifies_only_its_password() {
        let phc = hash("correct horse battery staple").unwrap();
        assert!(phc.starts_with("$argon2id$v=19$m=19456,t=2,p=1$"), "{phc}");
        assert!(verify("correct horse battery staple", &phc));
        assert!(!verify("correct horse battery stapl", &phc));
        assert!(!verify("correct horse battery staple", "not a phc string"));
        assert_ne!(hash("correct horse battery staple").unwrap(), phc);
        warm_up();
        assert!(dummy_phc().starts_with("$argon2id$v=19$m=19456,t=2,p=1$"));
        dummy_verify("anything");
    }

    #[test]
    fn the_policy_refuses_weak_passwords() {
        for bad in [
            "password1234",
            "riarscastriarscast",
            "adminadminadmin",
            "abcdefghijk",
            "qwertyuiop123",
            "tab\tin the middle of it",
        ] {
            assert!(check_policy("admin", bad).is_err(), "{bad}");
        }
        assert!(check_policy("admin", &"x".repeat(129)).is_err());
        assert!(check_policy("admin", "violeta pez trompeta lunes").is_ok());
        assert!(check_policy("admin", "Gv7#pLq2!zR9w").is_ok());
    }

    #[test]
    fn composed_and_decomposed_accents_are_the_same_password() {
        let composed = normalize("caf\u{e9} con le\u{f1}a y m\u{fa}sica");
        let decomposed = normalize("cafe\u{301} con len\u{303}a y mu\u{301}sica");
        assert_eq!(composed, decomposed);
        let phc = hash(&composed).unwrap();
        assert!(verify(&decomposed, &phc));
    }
}
