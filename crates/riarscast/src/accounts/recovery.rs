//! One-time recovery codes for when the TOTP device is lost (docs/riarscast-1c.md).
//! Each is 16 Base32 characters (80 random bits), shown as `xxxx-xxxx-xxxx-xxxx`; with
//! 80 bits a plain SHA-256 is enough to store it.

use sha2::{Digest, Sha256};

pub const COUNT: usize = 10;
const LENGTH: usize = 16;
const ALPHABET: &[u8; 32] = b"abcdefghijklmnopqrstuvwxyz234567";

/// `COUNT` new codes, all different, as shown to the user.
pub fn new_codes() -> Result<Vec<String>, String> {
    let mut codes: Vec<String> = Vec::with_capacity(COUNT);
    while codes.len() < COUNT {
        let mut bytes = [0u8; LENGTH];
        getrandom::getrandom(&mut bytes).map_err(|e| format!("No random numbers from the system: {e}"))?;
        // 32 symbols: the low five bits of each byte are uniform.
        let chars: String = bytes.iter().map(|b| char::from(ALPHABET[usize::from(b & 31)])).collect();
        let code = format!("{}-{}-{}-{}", &chars[..4], &chars[4..8], &chars[8..12], &chars[12..]);
        if !codes.contains(&code) {
            codes.push(code);
        }
    }
    Ok(codes)
}

/// New codes as shown to the user, and their stored hashes.
pub fn new_codes_hashed() -> Result<(Vec<String>, Vec<String>), String> {
    let codes = new_codes()?;
    let hashes = codes
        .iter()
        .map(|c| normalize(c).map(|n| hash_code(&n)).ok_or_else(|| "Bad recovery code".to_string()))
        .collect::<Result<_, _>>()?;
    Ok((codes, hashes))
}

/// The code without its dash and in lower case, or `None` when it cannot be one.
pub fn normalize(code: &str) -> Option<String> {
    let code: String = code.trim().chars().filter(|c| *c != '-').collect::<String>().to_ascii_lowercase();
    (code.len() == LENGTH && code.bytes().all(|b| ALPHABET.contains(&b))).then_some(code)
}

/// The stored form: hex SHA-256 of the normalized code.
pub fn hash_code(normalized: &str) -> String {
    Sha256::digest(normalized.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_are_distinct_and_well_formed() {
        let codes = new_codes().unwrap();
        assert_eq!(codes.len(), COUNT);
        for code in &codes {
            assert_eq!(code.len(), 19);
            assert_eq!(code.matches('-').count(), 3);
            assert_eq!(normalize(code).unwrap().len(), 16);
        }
        let mut unique = codes.clone();
        unique.sort();
        unique.dedup();
        assert_eq!(unique.len(), COUNT);
    }

    #[test]
    fn normalizing_accepts_dash_and_case_only() {
        assert_eq!(normalize("ABCD-EFGH-2345-67AB").as_deref(), Some("abcdefgh234567ab"));
        assert_eq!(normalize(" abcdefgh234567ab ").as_deref(), Some("abcdefgh234567ab"));
        for bad in ["abcd-efgh-2345-67a", "abcd-efgh-2345-67abc", "abcd-efgh-2345-67a1", "abcd efgh 2345 67ab", ""] {
            assert!(normalize(bad).is_none(), "{bad}");
        }
        assert_eq!(hash_code("abcdefgh234567ab").len(), 64);
        assert_ne!(hash_code("abcdefgh234567ab"), hash_code("abcdefgh234567ac"));
    }
}
