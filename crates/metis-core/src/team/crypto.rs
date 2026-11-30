//! Small cryptographic helpers shared by the Teams modules (`docs/TEAMS.md`).
//!
//! - [`hash`]: domain-separated SHA-256. Every part is length-prefixed, so two
//!   different lists of parts never hash the same way.
//! - [`seal`] / [`open`]: XChaCha20-Poly1305 with a random 24-byte nonce.
//! - [`random32`] / [`random24`]: the OS random generator.

use anyhow::{Result, anyhow};
use chacha20poly1305::aead::{Aead as _, KeyInit as _, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use sha2::{Digest as _, Sha256};

/// Prefix of every Teams hash domain.
pub const DOMAIN_PREFIX: &str = "metis:team:v1:";

/// SHA-256 over `DOMAIN_PREFIX ‖ domain` and the parts, each preceded by its
/// length as 4 big-endian bytes.
pub fn hash(domain: &str, parts: &[&[u8]]) -> [u8; 32] {
    let mut h = Sha256::new();
    let full = format!("{DOMAIN_PREFIX}{domain}");
    h.update((full.len() as u32).to_be_bytes());
    h.update(full.as_bytes());
    for part in parts {
        h.update((part.len() as u32).to_be_bytes());
        h.update(part);
    }
    h.finalize().into()
}

pub fn random32() -> Result<[u8; 32]> {
    let mut b = [0u8; 32];
    getrandom::fill(&mut b).map_err(|e| anyhow!("the OS random generator failed: {e}"))?;
    Ok(b)
}

pub fn random24() -> Result<[u8; 24]> {
    let mut b = [0u8; 24];
    getrandom::fill(&mut b).map_err(|e| anyhow!("the OS random generator failed: {e}"))?;
    Ok(b)
}

/// Encrypt `plain` under `key`, binding `aad`. Returns the nonce used.
pub fn seal(key: &[u8; 32], aad: &[u8], plain: &[u8]) -> Result<([u8; 24], Vec<u8>)> {
    let nonce = random24()?;
    let ct = seal_with_nonce(key, &nonce, aad, plain)?;
    Ok((nonce, ct))
}

pub fn seal_with_nonce(
    key: &[u8; 32],
    nonce: &[u8; 24],
    aad: &[u8],
    plain: &[u8],
) -> Result<Vec<u8>> {
    XChaCha20Poly1305::new(key.into())
        .encrypt(XNonce::from_slice(nonce), Payload { msg: plain, aad })
        .map_err(|_| anyhow!("encryption failed"))
}

/// Decrypt; `None` when the key, nonce, AAD or ciphertext don't match.
pub fn open(key: &[u8; 32], nonce: &[u8; 24], aad: &[u8], ct: &[u8]) -> Option<Vec<u8>> {
    XChaCha20Poly1305::new(key.into())
        .decrypt(XNonce::from_slice(nonce), Payload { msg: ct, aad })
        .ok()
}

pub fn to_hex(b: &[u8]) -> String {
    crate::notary::to_hex(b)
}

pub fn from_hex(s: &str) -> Result<Vec<u8>> {
    crate::notary::from_hex(s)
}

pub fn from_hex_n<const N: usize>(s: &str) -> Result<[u8; N]> {
    let v = from_hex(s)?;
    v.as_slice()
        .try_into()
        .map_err(|_| anyhow!("expected {N} bytes of hex, got {}", v.len()))
}

pub fn to_b64(b: &[u8]) -> String {
    crate::notary::to_base64(b)
}

pub fn from_b64(s: &str) -> Result<Vec<u8>> {
    crate::notary::from_base64(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_is_length_prefixed() {
        assert_ne!(hash("x", &[b"ab", b"c"]), hash("x", &[b"a", b"bc"]));
        assert_ne!(hash("x", &[b"a"]), hash("y", &[b"a"]));
        // Golden vector: pins the construction.
        assert_eq!(
            to_hex(&hash("test", &[b"metis"])),
            to_hex(&{
                let mut h = Sha256::new();
                h.update(18u32.to_be_bytes());
                h.update(b"metis:team:v1:test");
                h.update(5u32.to_be_bytes());
                h.update(b"metis");
                <[u8; 32]>::from(h.finalize())
            })
        );
    }

    #[test]
    fn seal_open_round_trip_and_tamper() {
        let key = [7u8; 32];
        let (nonce, ct) = seal(&key, b"aad", b"hello").unwrap();
        assert_eq!(open(&key, &nonce, b"aad", &ct).unwrap(), b"hello");
        assert!(open(&key, &nonce, b"other", &ct).is_none());
        assert!(open(&[8u8; 32], &nonce, b"aad", &ct).is_none());
        let mut bad = ct.clone();
        bad[0] ^= 1;
        assert!(open(&key, &nonce, b"aad", &bad).is_none());
    }
}
