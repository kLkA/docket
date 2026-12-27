//! Hashes, texts in base64, and texts by chance.

use ring::digest::{digest, SHA256};
use ring::rand::{SecureRandom, SystemRandom};

/// The SHA-256 of some bytes, in hexadecimal digits.
pub fn sha256(data: &[u8]) -> String {
    hex(digest(&SHA256, data).as_ref())
}

/// The first twelve digits of [`sha256`], for a text that a person sees.
pub fn brief(data: &[u8]) -> String {
    hex(&digest(&SHA256, data).as_ref()[..6])
}

fn hex(raw: &[u8]) -> String {
    raw.iter().map(|b| format!("{b:02x}")).collect()
}

/// A text by chance with 26 capital letters and digits. Nobody can guess it.
pub fn random_text() -> String {
    let mut raw = [0u8; 26];
    SystemRandom::new().fill(&mut raw).expect("the system gives no random numbers");
    raw.iter().map(|b| b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567"[usize::from(b % 32)] as char).collect()
}

const SIGNS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn to_base64(raw: &[u8]) -> String {
    let mut out = String::with_capacity(raw.len().div_ceil(3) * 4);
    for part in raw.chunks(3) {
        let n = part.iter().fold(0u32, |n, b| n << 8 | u32::from(*b)) << (8 * (3 - part.len()));
        for i in 0..4 {
            out.push(if i <= part.len() { SIGNS[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    out
}

/// Reads base64 with its signs `=` at the end. New lines in it are left out.
pub fn from_base64(text: &str) -> Option<Vec<u8>> {
    let text: Vec<u8> = text.bytes().filter(|b| !matches!(b, b'\n' | b'\r')).collect();
    if text.len() % 4 != 0 {
        return None;
    }
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    for (at, part) in text.chunks(4).enumerate() {
        let pad = part.iter().rev().take_while(|b| **b == b'=').count();
        if pad > 2 || pad > 0 && (at + 1) * 4 != text.len() {
            return None;
        }
        let mut n = 0;
        for b in &part[..4 - pad] {
            n = n << 6 | SIGNS.iter().position(|s| s == b)? as u32;
        }
        n <<= 6 * pad;
        out.extend_from_slice(&n.to_be_bytes()[1..4 - pad]);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_values() {
        assert_eq!(sha256(b"a,b\n1,2\n"), "492d5ea496056f1a6a6592241032fab764c321596317930b4fa0e1e8bc3b7470");
        assert_eq!(brief(b"a,b\n1,2\n"), "492d5ea49605");
        for (raw, text) in [("", ""), ("a", "YQ=="), ("ab", "YWI="), ("abc", "YWJj"), ("abcd?>", "YWJjZD8+")] {
            assert_eq!(to_base64(raw.as_bytes()), text);
            assert_eq!(from_base64(text).as_deref(), Some(raw.as_bytes()));
        }
        for bad in ["YQ", "YQ=", "Y===", "YQ==YQ==", "Y Q="] {
            assert_eq!(from_base64(bad), None, "{bad}");
        }
        assert!(random_text().len() == 26 && random_text() != random_text());
    }
}
