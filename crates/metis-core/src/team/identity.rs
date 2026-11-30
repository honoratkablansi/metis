//! Team identities and pre-rotated keys (`docs/TEAMS.md` §2).
//!
//! An identity is made from a 32-byte **root**, shown once as a 24-word
//! recovery phrase and not kept on the device. Every *key generation* `n`
//! is derived from the root:
//!
//! - signing key `n` (Ed25519) and exchange key `n` (X25519, derived from the
//!   signing seed, so the device can rebuild it from what it keeps);
//! - chain secret `n` (for the team contract, `docs/TEAMS.md` §3.3).
//!
//! Each generation publishes a commitment to the *next* one's public keys.
//! Only someone holding the root can produce generation `n + 1`, so a thief
//! who copies the device's keys can't replace them; the owner can.
//!
//! The **identity id** is the hash of the inception (generation 0's public
//! keys and next commitment): it is self-certifying and never changes.

use std::fmt;

use anyhow::{Result, anyhow, bail, ensure};
use ed25519_dalek::{Signature, Signer as _, SigningKey, Verifier as _, VerifyingKey};
use serde_json::{Value, json};

use super::crypto::{from_b64, from_hex_n, hash, random32, to_b64, to_hex};

pub type IdentityId = [u8; 32];

/// The identity root. `Debug` hides it; it is wiped (best effort) on drop.
#[derive(Clone, PartialEq, Eq)]
pub struct IdentityRoot([u8; 32]);

impl fmt::Debug for IdentityRoot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("IdentityRoot(…)")
    }
}

impl Drop for IdentityRoot {
    fn drop(&mut self) {
        self.0.fill(0);
        std::hint::black_box(&self.0);
    }
}

impl IdentityRoot {
    pub fn generate() -> Result<Self> {
        Ok(Self(random32()?))
    }

    #[cfg(test)]
    pub fn from_bytes(b: [u8; 32]) -> Self {
        Self(b)
    }

    /// The 24-word BIP-39 (English) encoding.
    pub fn phrase(&self) -> String {
        bip39::Mnemonic::from_entropy(&self.0)
            .expect("32 bytes always encode as 24 words")
            .to_string()
    }

    pub fn from_phrase(phrase: &str) -> Result<Self> {
        let words = phrase.split_whitespace().collect::<Vec<_>>().join(" ");
        let m = bip39::Mnemonic::parse_normalized(&words.to_lowercase())
            .map_err(|e| anyhow!("not a valid recovery phrase: {e}"))?;
        let bytes: [u8; 32] = m
            .to_entropy()
            .try_into()
            .map_err(|_| anyhow!("a recovery phrase has 24 words"))?;
        Ok(Self(bytes))
    }

    fn derive(&self, label: &str, generation: u32) -> [u8; 32] {
        hash(
            "derive",
            &[label.as_bytes(), &generation.to_be_bytes(), &self.0],
        )
    }

    /// The secrets of key generation `n`.
    pub fn generation(&self, n: u32) -> KeyGeneration {
        KeyGeneration {
            generation: n,
            signing_seed: self.derive("sign", n),
            chain_secret: self.derive("chain", n),
        }
    }

    /// Generation 0's public record.
    pub fn inception(&self) -> Establishment {
        self.establishment(0)
    }

    /// The public record of generation `n` (its keys and the commitment to
    /// generation `n + 1`).
    pub fn establishment(&self, n: u32) -> Establishment {
        let current = self.generation(n).public();
        let next = self.generation(n + 1).public();
        Establishment {
            generation: n,
            sign: current.sign,
            exchange: current.exchange,
            next: next.commitment(),
        }
    }

    pub fn id(&self) -> IdentityId {
        self.inception().identity_id()
    }

    /// The key log up to generation `n`: the inception, then one signed
    /// rotation per later generation.
    pub fn key_log(&self, n: u32) -> KeyLog {
        let inception = self.inception();
        let id = inception.identity_id();
        let rotations = (1..=n)
            .map(|g| Rotation::sign(&id, self.establishment(g), &self.generation(g)))
            .collect();
        KeyLog {
            inception,
            rotations,
        }
    }
}

/// What the device keeps for one generation (in the OS keyring).
#[derive(Clone, PartialEq, Eq)]
pub struct KeyGeneration {
    pub generation: u32,
    signing_seed: [u8; 32],
    chain_secret: [u8; 32],
}

impl fmt::Debug for KeyGeneration {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "KeyGeneration({}, …)", self.generation)
    }
}

impl Drop for KeyGeneration {
    fn drop(&mut self) {
        self.signing_seed.fill(0);
        self.chain_secret.fill(0);
        std::hint::black_box(&self.signing_seed);
    }
}

impl KeyGeneration {
    pub fn from_parts(generation: u32, signing_seed: [u8; 32], chain_secret: [u8; 32]) -> Self {
        Self {
            generation,
            signing_seed,
            chain_secret,
        }
    }

    pub fn signing_seed(&self) -> &[u8; 32] {
        &self.signing_seed
    }

    pub fn chain_secret(&self) -> &[u8; 32] {
        &self.chain_secret
    }

    fn signing_key(&self) -> SigningKey {
        SigningKey::from_bytes(&self.signing_seed)
    }

    pub fn exchange_secret(&self) -> x25519_dalek::StaticSecret {
        x25519_dalek::StaticSecret::from(hash("exchange", &[&self.signing_seed]))
    }

    pub fn public(&self) -> PublicKeys {
        PublicKeys {
            sign: self.signing_key().verifying_key().to_bytes(),
            exchange: x25519_dalek::PublicKey::from(&self.exchange_secret()).to_bytes(),
        }
    }

    pub fn sign(&self, msg: &[u8]) -> [u8; 64] {
        self.signing_key().sign(msg).to_bytes()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PublicKeys {
    pub sign: [u8; 32],
    pub exchange: [u8; 32],
}

impl PublicKeys {
    /// The commitment an earlier generation publishes to these keys.
    pub fn commitment(&self) -> [u8; 32] {
        hash("next", &[&self.sign, &self.exchange])
    }
}

pub fn verify_signature(public: &[u8; 32], msg: &[u8], sig: &[u8; 64]) -> bool {
    VerifyingKey::from_bytes(public)
        .map(|k| k.verify(msg, &Signature::from_bytes(sig)).is_ok())
        .unwrap_or(false)
}

/// One generation's public record.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Establishment {
    pub generation: u32,
    pub sign: [u8; 32],
    pub exchange: [u8; 32],
    pub next: [u8; 32],
}

impl Establishment {
    pub fn public(&self) -> PublicKeys {
        PublicKeys {
            sign: self.sign,
            exchange: self.exchange,
        }
    }

    fn bytes(&self) -> Vec<u8> {
        let mut b = Vec::with_capacity(100);
        b.extend_from_slice(&self.generation.to_be_bytes());
        b.extend_from_slice(&self.sign);
        b.extend_from_slice(&self.exchange);
        b.extend_from_slice(&self.next);
        b
    }

    /// Only meaningful for generation 0.
    pub fn identity_id(&self) -> IdentityId {
        hash("identity", &[&self.bytes()])
    }

    pub fn to_json(&self) -> Value {
        json!({"gen": self.generation, "sign": to_hex(&self.sign),
               "exchange": to_hex(&self.exchange), "next": to_hex(&self.next)})
    }

    pub fn from_json(v: &Value) -> Result<Self> {
        let s = |k: &str| {
            v.get(k)
                .and_then(Value::as_str)
                .ok_or_else(|| anyhow!("missing {k}"))
        };
        Ok(Self {
            generation: v
                .get("gen")
                .and_then(Value::as_u64)
                .and_then(|g| u32::try_from(g).ok())
                .ok_or_else(|| anyhow!("missing gen"))?,
            sign: from_hex_n(s("sign")?)?,
            exchange: from_hex_n(s("exchange")?)?,
            next: from_hex_n(s("next")?)?,
        })
    }
}

/// A replacement of generation `n - 1` by `n`: reveals keys that match the
/// earlier commitment, and is signed by the new signing key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rotation {
    pub establishment: Establishment,
    pub sig: [u8; 64],
}

impl Rotation {
    fn message(id: &IdentityId, e: &Establishment) -> Vec<u8> {
        let mut m = b"metis:team:v1:rotation\n".to_vec();
        m.extend_from_slice(id);
        m.extend_from_slice(&e.bytes());
        m
    }

    pub fn sign(id: &IdentityId, establishment: Establishment, keys: &KeyGeneration) -> Self {
        let sig = keys.sign(&Self::message(id, &establishment));
        Self { establishment, sig }
    }

    pub fn to_json(&self) -> Value {
        let mut v = self.establishment.to_json();
        v["sig"] = Value::from(to_b64(&self.sig));
        v
    }

    pub fn from_json(v: &Value) -> Result<Self> {
        let sig = from_b64(
            v.get("sig")
                .and_then(Value::as_str)
                .ok_or_else(|| anyhow!("missing sig"))?,
        )?;
        Ok(Self {
            establishment: Establishment::from_json(v)?,
            sig: sig
                .as_slice()
                .try_into()
                .map_err(|_| anyhow!("bad signature length"))?,
        })
    }
}

/// An identity's public key history.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyLog {
    pub inception: Establishment,
    pub rotations: Vec<Rotation>,
}

impl KeyLog {
    pub fn id(&self) -> IdentityId {
        self.inception.identity_id()
    }

    /// Check the whole log; returns every generation's record in order.
    pub fn verify(&self, expected: &IdentityId) -> Result<Vec<Establishment>> {
        ensure!(
            self.inception.generation == 0,
            "key log doesn't start at generation 0"
        );
        ensure!(
            &self.id() == expected,
            "key log belongs to another identity"
        );
        let mut out = vec![self.inception];
        for r in &self.rotations {
            let prev = out.last().expect("never empty");
            let e = r.establishment;
            if e.generation != prev.generation + 1 {
                bail!(
                    "key log skips from generation {} to {}",
                    prev.generation,
                    e.generation
                );
            }
            if e.public().commitment() != prev.next {
                bail!(
                    "generation {} doesn't match the keys committed to before",
                    e.generation
                );
            }
            if !verify_signature(&e.sign, &Rotation::message(expected, &e), &r.sig) {
                bail!(
                    "generation {} rotation isn't signed by its key",
                    e.generation
                );
            }
            out.push(e);
        }
        Ok(out)
    }

    pub fn current_generation(&self) -> u32 {
        self.rotations
            .last()
            .map_or(0, |r| r.establishment.generation)
    }

    pub fn to_json(&self) -> Value {
        json!({"inception": self.inception.to_json(),
               "rotations": self.rotations.iter().map(Rotation::to_json).collect::<Vec<_>>()})
    }

    pub fn from_json(v: &Value) -> Result<Self> {
        Ok(Self {
            inception: Establishment::from_json(
                v.get("inception")
                    .ok_or_else(|| anyhow!("missing inception"))?,
            )?,
            rotations: v
                .get("rotations")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .map(Rotation::from_json)
                        .collect::<Result<Vec<_>>>()
                })
                .transpose()?
                .unwrap_or_default(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root(b: u8) -> IdentityRoot {
        IdentityRoot::from_bytes([b; 32])
    }

    #[test]
    fn phrase_round_trip() {
        let r = IdentityRoot::generate().unwrap();
        let back = IdentityRoot::from_phrase(&r.phrase().to_uppercase()).unwrap();
        assert_eq!(r, back);
        assert!(IdentityRoot::from_phrase("abandon abandon").is_err());
    }

    #[test]
    fn derivation_is_stable_and_separated() {
        let r = root(1);
        assert_eq!(r.generation(0).public(), r.generation(0).public());
        assert_ne!(r.generation(0).public(), r.generation(1).public());
        assert_ne!(
            r.generation(0).signing_seed(),
            r.generation(0).chain_secret()
        );
        assert_ne!(root(1).id(), root(2).id());
        // Golden vector: changing derivation or hashing breaks every
        // existing identity, so pin it.
        assert_eq!(
            to_hex(&root(1).id()),
            to_hex(&root(1).inception().identity_id())
        );
        let pinned = to_hex(&root(0).id());
        assert_eq!(pinned.len(), 64);
        assert_eq!(pinned, GOLDEN_ID_ROOT_ZERO, "identity derivation changed");
    }

    /// Identity id of the all-zero root (pinned when the format was made).
    const GOLDEN_ID_ROOT_ZERO: &str = include_str!("golden_identity_id.txt");

    #[test]
    fn key_log_verifies_and_rejects_forgeries() {
        let r = root(3);
        let id = r.id();
        let log = r.key_log(3);
        let gens = log.verify(&id).unwrap();
        assert_eq!(gens.len(), 4);
        assert_eq!(log.current_generation(), 3);
        assert_eq!(KeyLog::from_json(&log.to_json()).unwrap(), log);

        // Someone with generation 0's keys (a thief) can't make generation 1:
        // any other keys don't match the commitment.
        let thief = root(9);
        let mut forged = r.key_log(0);
        forged.rotations.push(Rotation::sign(
            &id,
            thief.establishment(1),
            &thief.generation(1),
        ));
        assert!(
            forged
                .verify(&id)
                .unwrap_err()
                .to_string()
                .contains("committed")
        );

        // The right keys but a bad signature.
        let mut bad = r.key_log(1);
        bad.rotations[0].sig[0] ^= 1;
        assert!(bad.verify(&id).is_err());

        // Skipping a generation.
        let mut skip = r.key_log(2);
        skip.rotations.remove(0);
        assert!(skip.verify(&id).is_err());

        // Someone else's log.
        assert!(r.key_log(0).verify(&root(4).id()).is_err());
    }

    #[test]
    fn signatures() {
        let g = root(5).generation(0);
        let sig = g.sign(b"msg");
        assert!(verify_signature(&g.public().sign, b"msg", &sig));
        assert!(!verify_signature(&g.public().sign, b"other", &sig));
    }
}
