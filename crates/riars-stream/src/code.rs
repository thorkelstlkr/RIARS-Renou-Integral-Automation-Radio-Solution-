//! The connection code a riars-server gives its DJ (docs/dj-direct.md): where to connect,
//! the password, and the fingerprint of the server's own certificate. Whoever has it can
//! go on air, so it is treated as a password: never logged, never saved as it is.

use data_encoding::{BASE64URL_NOPAD, HEXLOWER_PERMISSIVE};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// The kind and the version of the code.
const PREFIX: &str = "riarsdj1.";
/// Far more than a host name of 255 bytes needs.
const MAX_LEN: usize = 1024;

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Code {
    pub host: String,
    pub port: u16,
    pub password: String,
    /// SHA-256 of the certificate, in hexadecimal.
    pub fingerprint: String,
}

// Without the password, so it cannot end up in a log or a panic message.
impl std::fmt::Debug for Code {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Code").field("host", &self.host).field("port", &self.port).finish_non_exhaustive()
    }
}

impl Code {
    pub fn to_text(&self) -> Result<String, String> {
        let json = serde_json::to_vec(self).map_err(|e| e.to_string())?;
        Ok(format!("{PREFIX}{}", BASE64URL_NOPAD.encode(&json)))
    }

    /// Read what the DJ pasted. Line breaks and spaces that a mail program put inside are
    /// ignored.
    pub fn parse(text: &str) -> Result<Self, String> {
        let wrong = || "The connection code is not complete: copy it again from the station".to_string();
        let text: String = text.chars().filter(|c| !c.is_whitespace()).take(MAX_LEN + 1).collect();
        if text.len() > MAX_LEN {
            return Err(wrong());
        }
        let Some(data) = text.strip_prefix(PREFIX) else {
            return Err(match text.strip_prefix("riarsdj").and_then(|rest| rest.split_once('.')) {
                Some(_) => "This connection code is from another version of RIARS: update the app".to_string(),
                None => wrong(),
            });
        };
        let json = BASE64URL_NOPAD.decode(data.as_bytes()).map_err(|_| wrong())?;
        let code: Code = serde_json::from_slice(&json).map_err(|_| wrong())?;
        let clean = |text: &str| !text.is_empty() && text.chars().all(|c| c.is_ascii_graphic());
        let host_fits = clean(&code.host) && code.host.len() <= 255 && !code.host.contains(['/', '@']);
        if !host_fits || code.port == 0 || !clean(&code.password) || fingerprint_bytes(&code.fingerprint).is_none() {
            return Err(wrong());
        }
        Ok(code)
    }
}

pub(crate) fn sha256(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

/// The 32 bytes of a fingerprint in hexadecimal.
pub(crate) fn fingerprint_bytes(text: &str) -> Option<[u8; 32]> {
    HEXLOWER_PERMISSIVE.decode(text.as_bytes()).ok()?.try_into().ok()
}

/// Compare without telling by the time it takes how much of it matches.
pub(crate) fn same(a: &[u8; 32], b: &[u8; 32]) -> bool {
    std::hint::black_box(a.iter().zip(b).fold(0, |diff, (a, b)| diff | (a ^ b))) == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn code() -> Code {
        Code { host: "100.64.0.7".into(), port: 3102, password: "secret".into(), fingerprint: "ab".repeat(32) }
    }

    #[test]
    fn a_code_comes_back_whole_even_broken_into_lines() {
        let text = code().to_text().unwrap();
        assert!(text.starts_with(PREFIX));
        assert_eq!(Code::parse(&text).unwrap(), code());
        let (a, b) = text.split_at(20);
        assert_eq!(Code::parse(&format!("  {a}\r\n {b}\n")).unwrap(), code());
        assert!(!format!("{:?}", code()).contains("secret"));
    }

    #[test]
    fn damaged_codes_and_other_versions_are_refused() {
        let text = code().to_text().unwrap();
        for cut in 0..text.len() {
            assert!(Code::parse(&text[..cut]).is_err(), "{cut}");
        }
        assert!(Code::parse(&text.replace("riarsdj1.", "riarsdj2.")).unwrap_err().contains("another version"));
        assert!(Code::parse(&format!("{text}ñ")).is_err());
        assert!(Code::parse(&"a".repeat(1_000_000)).is_err());
        for wrong in [
            Code { host: String::new(), ..code() },
            Code { host: "a\r\nX: y".into(), ..code() },
            Code { host: "me@radio".into(), ..code() },
            Code { port: 0, ..code() },
            Code { password: String::new(), ..code() },
            Code { fingerprint: "ab".repeat(31), ..code() },
            Code { fingerprint: "xy".repeat(32), ..code() },
        ] {
            assert!(Code::parse(&wrong.to_text().unwrap()).is_err(), "{wrong:?}");
        }
    }

    #[test]
    fn only_equal_hashes_are_the_same() {
        let a = sha256(b"a");
        let mut b = a;
        assert!(same(&a, &b));
        b[31] ^= 1;
        assert!(!same(&a, &b));
    }
}
