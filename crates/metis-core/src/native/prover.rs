//! In-process proving: the key material resolver and a proving provider that
//! picks the ZKIR version from the circuit's IR, as midnight-ledger's proof
//! server does (`proof-server/src/versioned_ir.rs`). The DUST spend circuit is
//! ZKIR v2 (`ir-source[v2]`, `verifier-key[v6]`); the notary contract,
//! compiled with Compact 0.36.1, is ZKIR v3 (`verifier-key[v7]`).

use std::io::Cursor;
use std::path::PathBuf;

use anyhow::{Context as _, Result, anyhow};
use midnight_base_crypto::data_provider::{FetchMode, MidnightDataProvider, OutputMode};
use midnight_base_crypto::rng::SplittableRng as _;
use midnight_ledger_v9::dust::{DUST_EXPECTED_FILES, DustResolver};
use midnight_serialize::tagged_deserialize;
use midnight_transient_crypto::curve::Fr;
use midnight_transient_crypto::proofs::{
    KeyLocation, ParamsProver, ParamsProverProvider, Proof, ProofPreimage, ProvingKeyMaterial,
    ProvingProvider, Resolver, Zkir as _,
};
use midnight_zswap::ZSWAP_EXPECTED_FILES;
use midnight_zswap::prove::ZswapResolver;
use rand::rngs::StdRng;

use super::Failure;
use crate::team::program::Circuit;

/// The circuit the notary contract's `notarize` entry point is proven with,
/// as compiled into `midnight/contract/managed/notary` (and embedded here).
pub const NOTARIZE_KEY: &str = "notarize";
pub const NOTARIZE_PROVER: &[u8] =
    include_bytes!("../../../../midnight/contract/managed/notary/keys/notarize.prover");
pub const NOTARIZE_VERIFIER: &[u8] =
    include_bytes!("../../../../midnight/contract/managed/notary/keys/notarize.verifier");
pub const NOTARIZE_IR: &[u8] =
    include_bytes!("../../../../midnight/contract/managed/notary/zkir/notarize.bzkir");

/// Built-in Zswap and DUST keys and the public parameters come from
/// Midnight's parameter cache (`$MIDNIGHT_PP`, else `~/.cache/midnight/zk-params`),
/// fetched from <https://srs.midnight.network/> when missing and checked
/// against the SHA-256 hashes pinned in the ledger crates. The notary's keys
/// are compiled in; the team contract's prover keys come from
/// [`super::team_keys`].
pub struct Keys {
    zswap: ZswapResolver,
    dust: DustResolver,
}

/// The parameter cache, resolved as `MidnightDataProvider` does: `$MIDNIGHT_PP`,
/// else `$XDG_CACHE_HOME/midnight/zk-params`, else `~/.cache/midnight/zk-params`.
pub fn cache_dir() -> Option<PathBuf> {
    let var = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty());
    var("MIDNIGHT_PP").map(PathBuf::from).or_else(|| {
        crate::paths::cache()
            .or_else(|| var("XDG_CACHE_HOME").map(PathBuf::from))
            .or_else(|| var("HOME").map(|h| PathBuf::from(h).join(".cache")))
            .map(|c| c.join("midnight").join("zk-params"))
    })
}

impl Keys {
    pub fn new() -> Result<Self> {
        let provider = |files: &[(&'static str, [u8; 32], &'static str)]| {
            MidnightDataProvider::new(FetchMode::OnDemand, OutputMode::Log, files.to_owned())
                .map_err(|e| anyhow!(Failure::Params(format!("Midnight parameter cache: {e}"))))
        };
        Ok(Self {
            zswap: ZswapResolver(provider(ZSWAP_EXPECTED_FILES)?),
            dust: DustResolver(provider(DUST_EXPECTED_FILES)?),
        })
    }

    /// Whether the DUST spend keys aren't in the cache yet (a first run).
    pub fn missing(&self) -> bool {
        cache_dir().is_none_or(|dir| {
            DUST_EXPECTED_FILES
                .iter()
                .any(|(name, ..)| !dir.join(name).is_file())
        })
    }

    /// Fetch (or check) the DUST spend keys now, so a download problem is
    /// reported as such before proving starts. The public parameters each
    /// circuit needs are fetched while proving.
    pub fn prefetch(&self) -> Result<()> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .context("starting the download runtime")?;
        for (name, ..) in DUST_EXPECTED_FILES {
            runtime
                .block_on(self.dust.0.fetch(name))
                .map_err(|e| anyhow!(Failure::Params(format!("{name}: {e}"))))?;
        }
        Ok(())
    }
}

impl Resolver for Keys {
    async fn resolve_key(&self, key: KeyLocation) -> std::io::Result<Option<ProvingKeyMaterial>> {
        if key.0 == NOTARIZE_KEY {
            return Ok(Some(ProvingKeyMaterial {
                prover_key: NOTARIZE_PROVER.to_vec(),
                verifier_key: NOTARIZE_VERIFIER.to_vec(),
                ir_source: NOTARIZE_IR.to_vec(),
            }));
        }
        // The team contract's circuits: verifier key and IR built in, the
        // prover key fetched on first use and checked against its pin.
        if let Some(circuit) = Circuit::from_name(&key.0) {
            let prover_key =
                super::team_keys::load(circuit.name()).map_err(std::io::Error::other)?;
            return Ok(Some(ProvingKeyMaterial {
                prover_key,
                verifier_key: circuit.verifier().to_vec(),
                ir_source: circuit.ir().to_vec(),
            }));
        }
        // The stake contract's circuits (either build): likewise, the
        // prover key read from disk and checked against its pin.
        if let Some((variant, circuit)) = crate::stake::contract::Circuit::from_key_name(&key.0) {
            let prover_key =
                crate::stake::keys::load(variant, circuit).map_err(std::io::Error::other)?;
            return Ok(Some(ProvingKeyMaterial {
                prover_key,
                verifier_key: circuit.verifier(variant).to_vec(),
                ir_source: circuit.ir(variant).to_vec(),
            }));
        }
        if let Some(found) = self.zswap.resolve_key(key.clone()).await? {
            return Ok(Some(found));
        }
        self.dust.resolve_key(key).await
    }
}

impl ParamsProverProvider for Keys {
    async fn get_params(&self, k: u8) -> std::io::Result<ParamsProver> {
        self.zswap.get_params(k).await
    }
}

/// A local prover over [`Keys`].
pub struct Prover<'a> {
    pub rng: StdRng,
    pub keys: &'a Keys,
}

enum Ir {
    V2(zkir_v2::IrSource),
    V3(zkir_v3::IrSource),
}

impl Prover<'_> {
    async fn ir(&self, key: &KeyLocation) -> Result<Ir> {
        // Built in: no need to load the team circuit's prover key for it.
        if let Some(circuit) = Circuit::from_name(&key.0) {
            return tagged_deserialize::<zkir_v3::IrSource>(circuit.ir())
                .map(Ir::V3)
                .map_err(|e| anyhow!("the built-in '{}' circuit doesn't decode: {e}", key.0));
        }
        if let Some((variant, circuit)) = crate::stake::contract::Circuit::from_key_name(&key.0) {
            return tagged_deserialize::<zkir_v3::IrSource>(circuit.ir(variant))
                .map(Ir::V3)
                .map_err(|e| anyhow!("the built-in '{}' circuit doesn't decode: {e}", key.0));
        }
        let material = self
            .keys
            .resolve_key(key.clone())
            .await?
            .ok_or_else(|| anyhow!("no circuit keys for '{}'", key.0))?;
        if let Ok(ir) = zkir_v2::IrSource::load_from_tagged(Cursor::new(&material.ir_source)) {
            return Ok(Ir::V2(ir));
        }
        tagged_deserialize::<zkir_v3::IrSource>(&material.ir_source[..])
            .map(Ir::V3)
            .map_err(|e| anyhow!("circuit '{}' has an unsupported ZKIR version: {e}", key.0))
    }

    fn v2(&mut self) -> zkir_v2::LocalProvingProvider<'_, StdRng, Keys, Keys> {
        zkir_v2::LocalProvingProvider {
            rng: self.rng.split(),
            resolver: self.keys,
            params: self.keys,
        }
    }
}

impl ProvingProvider for Prover<'_> {
    async fn check(&self, preimage: &ProofPreimage) -> Result<Vec<Option<usize>>> {
        match self.ir(&preimage.key_location).await? {
            Ir::V2(ir) => Ok(ir.check(preimage)?),
            Ir::V3(ir) => Ok(ir.check(preimage)?),
        }
    }

    async fn prove(
        mut self,
        preimage: &ProofPreimage,
        overwrite_binding_input: Option<Fr>,
    ) -> Result<Proof> {
        match self.ir(&preimage.key_location).await? {
            Ir::V2(_) => self.v2().prove(preimage, overwrite_binding_input).await,
            Ir::V3(_) => {
                let mut preimage = preimage.clone();
                if let Some(binding_input) = overwrite_binding_input {
                    preimage.binding_input = binding_input;
                }
                let (proof, _) = preimage
                    .prove::<zkir_v3::IrSource>(self.rng, self.keys, self.keys)
                    .await?;
                Ok(proof)
            }
        }
    }

    fn split(&mut self) -> Self {
        Prover {
            rng: self.rng.split(),
            keys: self.keys,
        }
    }

    fn resolver(&self) -> &impl Resolver {
        self.keys
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use midnight_serialize::peek_tag;

    #[test]
    fn embedded_notarize_keys_are_zkir_v3() {
        assert_eq!(
            peek_tag(&mut Cursor::new(NOTARIZE_VERIFIER)).unwrap(),
            "verifier-key[v7]"
        );
        assert!(tagged_deserialize::<zkir_v3::IrSource>(NOTARIZE_IR).is_ok());
        assert!(zkir_v2::IrSource::load_from_tagged(Cursor::new(NOTARIZE_IR)).is_err());
    }
}
