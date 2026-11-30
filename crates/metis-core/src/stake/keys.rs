//! The stake contract's prover keys. Verifier keys and circuits are built
//! into Metis ([`super::contract::Circuit`]); the prover keys (12.6 MB for
//! the three circuits) are not. For now they are read from a directory and
//! only ever used if their SHA-256 is the one pinned at compile time
//! (`managed/<build>/keys/provers.sha256`, written by
//! `midnight/stake/build.sh`):
//!
//! 1. `$METIS_STAKE_KEYS_DIR/<build>/<circuit>.prover`, if the variable is
//!    set (only there);
//! 2. else the compile-time source tree,
//!    `midnight/stake/managed/<build>/keys/<circuit>.prover` (git-ignored,
//!    made by `./build.sh` / `./build.sh --dev`): a developer build only.
//!
//! TODO(H7 release): fetch them on first use into a cache, checked against
//! the same pins, as the team contract's keys are (`native::team_keys`).

use std::path::PathBuf;

use anyhow::{Context as _, Result, anyhow, bail};
use sha2::{Digest as _, Sha256};

use super::contract::{Circuit, Variant};
use crate::native::Failure;

pub const KEYS_DIR_VAR: &str = "METIS_STAKE_KEYS_DIR";

/// The pinned SHA-256 of `circuit`'s prover key in build `v`.
pub fn pinned_hash(v: Variant, circuit: Circuit) -> Result<[u8; 32]> {
    let file = format!("{}.prover", circuit.name());
    let line = v
        .pinned_provers()
        .lines()
        .find(|l| l.split_whitespace().nth(1) == Some(file.as_str()))
        .ok_or_else(|| anyhow!("no pinned hash for {}/{}", v.name(), circuit.name()))?;
    crate::team::crypto::from_hex_n(line.split_whitespace().next().unwrap_or_default())
}

/// Where build `v`'s prover keys are read from.
pub fn dir(v: Variant) -> PathBuf {
    match std::env::var_os(KEYS_DIR_VAR).filter(|d| !d.is_empty()) {
        Some(d) => PathBuf::from(d).join(v.name()),
        None => PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../midnight/stake/managed")
            .join(v.name())
            .join("keys"),
    }
}

/// `bytes` must be the compiled prover key of `circuit` in build `v`.
pub fn check(v: Variant, circuit: Circuit, bytes: &[u8], from: &str) -> Result<()> {
    let want = pinned_hash(v, circuit)?;
    let got: [u8; 32] = Sha256::digest(bytes).into();
    if got != want {
        bail!(Failure::Params(format!(
            "the {}/{} prover key from {from} is not the one this Metis was built with \
             (SHA-256 {}, expected {}); refusing to use it",
            v.name(),
            circuit.name(),
            crate::team::crypto::to_hex(&got),
            crate::team::crypto::to_hex(&want),
        )));
    }
    Ok(())
}

/// The checked prover key of `circuit` in build `v`.
pub fn load(v: Variant, circuit: Circuit) -> Result<Vec<u8>> {
    let path = dir(v).join(format!("{}.prover", circuit.name()));
    let bytes = std::fs::read(&path).with_context(|| {
        format!(
            "reading the stake prover key {} (build it with midnight/stake/build.sh, or set \
             {KEYS_DIR_VAR})",
            path.display()
        )
    })?;
    check(v, circuit, &bytes, &path.display().to_string())?;
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_circuit_has_a_pin_and_the_builds_differ() {
        for c in Circuit::ALL {
            let p = pinned_hash(Variant::Production, c).unwrap();
            let d = pinned_hash(Variant::DevnetShortWeek, c).unwrap();
            assert_ne!(p, d, "{}", c.name());
        }
    }

    #[test]
    fn a_wrong_key_is_refused() {
        let err = check(Variant::Production, Circuit::Stake, b"not a key", "test").unwrap_err();
        assert!(err.to_string().contains("refusing to use it"));
    }

    /// The local keys, when present (they are git-ignored), match their pins.
    #[test]
    fn local_keys_match_their_pins_when_present() {
        for v in Variant::ALL {
            for c in Circuit::ALL {
                if dir(v).join(format!("{}.prover", c.name())).is_file() {
                    load(v, c).unwrap();
                }
            }
        }
    }
}
