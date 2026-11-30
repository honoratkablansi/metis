//! Encrypted attachments (`docs/TEAMS.md` §6.4). Metis never hands a
//! carrier a file it hasn't encrypted.
//!
//! ```text
//! "MTB1" ‖ team key id (8) ‖ epoch (4, BE) ‖ chunk count (4, BE)
//!   then per chunk: length (4, BE) ‖ XChaCha20-Poly1305 ciphertext
//! ```
//!
//! Chunks hold 64 KiB of plaintext. Each chunk's nonce is derived from the
//! blob id and its index, and its associated data binds the blob id, the
//! index and the chunk count, so chunks can't be reordered, swapped between
//! blobs, dropped or added. The plaintext's SHA-256 travels in the
//! `attachment` event, and is checked after decryption.

use anyhow::{Result, anyhow, bail, ensure};
use sha2::{Digest as _, Sha256};

use super::crypto::{self, hash};
use super::event::TeamKey;

const MAGIC: &[u8; 4] = b"MTB1";
pub const CHUNK: usize = 64 * 1024;
/// Default size limit (the policy can lower it).
pub const MAX_PLAINTEXT: usize = 25 * 1024 * 1024;

fn nonce(blob: &[u8; 32], index: u32) -> [u8; 24] {
    hash("blob-nonce", &[blob, &index.to_be_bytes()])[..24]
        .try_into()
        .expect("24 bytes")
}

fn aad(blob: &[u8; 32], index: u32, count: u32) -> Vec<u8> {
    let mut a = blob.to_vec();
    a.extend_from_slice(&index.to_be_bytes());
    a.extend_from_slice(&count.to_be_bytes());
    a
}

pub fn sha256(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

/// Encrypt `plain` as blob `id` under `key`.
pub fn seal(key: &TeamKey, id: &[u8; 32], plain: &[u8]) -> Result<Vec<u8>> {
    ensure!(
        plain.len() <= MAX_PLAINTEXT,
        "files up to {} MB can be attached",
        MAX_PLAINTEXT / (1024 * 1024)
    );
    let chunks: Vec<&[u8]> = if plain.is_empty() {
        vec![&[][..]]
    } else {
        plain.chunks(CHUNK).collect()
    };
    let count = u32::try_from(chunks.len())?;
    let mut out = Vec::with_capacity(plain.len() + chunks.len() * 20 + 20);
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&key.id());
    out.extend_from_slice(&key.epoch.to_be_bytes());
    out.extend_from_slice(&count.to_be_bytes());
    for (i, chunk) in chunks.into_iter().enumerate() {
        let i = i as u32;
        let ct = crypto::seal_with_nonce(&key.key, &nonce(id, i), &aad(id, i, count), chunk)?;
        out.extend_from_slice(&u32::try_from(ct.len())?.to_be_bytes());
        out.extend_from_slice(&ct);
    }
    Ok(out)
}

/// The team key id a blob was sealed with.
pub fn key_id(blob: &[u8]) -> Result<[u8; 8]> {
    ensure!(
        blob.len() >= 20 && &blob[..4] == MAGIC,
        "not a Metis attachment"
    );
    Ok(blob[4..12].try_into().expect("8 bytes"))
}

/// Decrypt and check against the plaintext hash from the event.
pub fn open(
    keys: &[TeamKey],
    id: &[u8; 32],
    blob: &[u8],
    expected_sha256: &[u8; 32],
) -> Result<Vec<u8>> {
    let kid = key_id(blob)?;
    let key = keys
        .iter()
        .find(|k| k.id() == kid)
        .ok_or_else(|| anyhow!("you don't have the key this file was encrypted with"))?;
    let count = u32::from_be_bytes(blob[16..20].try_into().expect("4 bytes"));
    let mut pos = 20;
    let mut out = vec![];
    for i in 0..count {
        let len = blob
            .get(pos..pos + 4)
            .map(|b| u32::from_be_bytes(b.try_into().expect("4 bytes")) as usize)
            .ok_or_else(|| anyhow!("the file is cut short"))?;
        pos += 4;
        let ct = blob
            .get(pos..pos + len)
            .ok_or_else(|| anyhow!("the file is cut short"))?;
        pos += len;
        let plain = crypto::open(&key.key, &nonce(id, i), &aad(id, i, count), ct)
            .ok_or_else(|| anyhow!("the file was changed or damaged"))?;
        out.extend_from_slice(&plain);
        if out.len() > MAX_PLAINTEXT {
            bail!("the file is larger than allowed");
        }
    }
    ensure!(pos == blob.len(), "the file has extra data");
    ensure!(
        &sha256(&out) == expected_sha256,
        "the file doesn't match what was attached"
    );
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_tampering() {
        let key = TeamKey::generate(3).unwrap();
        let id = [9u8; 32];
        let plain: Vec<u8> = (0..(CHUNK * 2 + 123)).map(|i| (i % 251) as u8).collect();
        let blob = seal(&key, &id, &plain).unwrap();
        let h = sha256(&plain);
        assert_eq!(open(std::slice::from_ref(&key), &id, &blob, &h).unwrap(), plain);
        // Plaintext doesn't appear in the ciphertext.
        assert!(!blob.windows(64).any(|w| w == &plain[1000..1064]));
        // Wrong key, wrong blob id, wrong hash.
        assert!(open(&[TeamKey::generate(3).unwrap()], &id, &blob, &h).is_err());
        assert!(open(std::slice::from_ref(&key), &[8u8; 32], &blob, &h).is_err());
        assert!(open(std::slice::from_ref(&key), &id, &blob, &[0; 32]).is_err());
        // A flipped byte, a dropped last chunk, extra bytes.
        let mut bad = blob.clone();
        bad[100] ^= 1;
        assert!(open(std::slice::from_ref(&key), &id, &bad, &h).is_err());
        let first_len = u32::from_be_bytes(blob[20..24].try_into().unwrap()) as usize;
        let second_end = 24
            + first_len
            + 4
            + u32::from_be_bytes(blob[24 + first_len..28 + first_len].try_into().unwrap()) as usize;
        let mut cut = blob[..second_end].to_vec();
        cut[16..20].copy_from_slice(&2u32.to_be_bytes()); // claim only 2 chunks
        assert!(
            open(std::slice::from_ref(&key), &id, &cut, &h).is_err(),
            "dropping the last chunk is detected"
        );
        let mut extra = blob.clone();
        extra.push(0);
        assert!(open(std::slice::from_ref(&key), &id, &extra, &h).is_err());
        // Empty files work too.
        let empty = seal(&key, &id, b"").unwrap();
        assert_eq!(open(&[key], &id, &empty, &sha256(b"")).unwrap(), b"");
    }

    #[test]
    fn size_limit() {
        let key = TeamKey::generate(0).unwrap();
        assert!(seal(&key, &[0; 32], &vec![0u8; MAX_PLAINTEXT + 1]).is_err());
    }
}
