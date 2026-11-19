//! In-process proving: the key material resolver and a proving provider that
//! picks the ZKIR version from the circuit's IR, as midnight-ledger's proof
//! server does (`proof-server/src/versioned_ir.rs`). The DUST spend circuit is
//! ZKIR v2 (`ir-source[v2]`, `verifier-key[v6]`); the notary contract,
//! compiled with Compact 0.36.1, is ZKIR v3 (`verifier-key[v7]`).

use std::io::Cursor;

use anyhow::{Result, anyhow};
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

/// The circuit the notary contract's `notarize` entry point is proven with,
/// as compiled into `midnight/contract/managed/notary` (and embedded here).
pub const NOTARIZE_KEY: &str = "notarize";
pub const NOTARIZE_PROVER: &[u8] =
    include_bytes!("../../midnight/contract/managed/notary/keys/notarize.prover");
pub const NOTARIZE_VERIFIER: &[u8] =
    include_bytes!("../../midnight/contract/managed/notary/keys/notarize.verifier");
pub const NOTARIZE_IR: &[u8] =
    include_bytes!("../../midnight/contract/managed/notary/zkir/notarize.bzkir");

/// Built-in Zswap and DUST keys and the public parameters come from
/// Midnight's parameter cache (`$MIDNIGHT_PP`, else `~/.cache/midnight/zk-params`),
/// fetched from <https://srs.midnight.network/> when missing and checked
/// against the SHA-256 hashes pinned in the ledger crates. The contract's
/// keys are compiled in.
pub struct Keys {
    zswap: ZswapResolver,
    dust: DustResolver,
}

impl Keys {
    pub fn new() -> Result<Self> {
        let provider = |files: &[(&'static str, [u8; 32], &'static str)]| {
            MidnightDataProvider::new(FetchMode::OnDemand, OutputMode::Log, files.to_owned())
                .map_err(|e| anyhow!("Midnight parameter cache: {e}"))
        };
        Ok(Self {
            zswap: ZswapResolver(provider(ZSWAP_EXPECTED_FILES)?),
            dust: DustResolver(provider(DUST_EXPECTED_FILES)?),
        })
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
