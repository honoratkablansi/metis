//! Notarize option B (`docs/NOTARIZE.md`): the whole notarization in-process,
//! in Rust, with Midnight's crates (`midnight-ledger-v9` with `proving`,
//! `midnight-zkir` 2 and 3, …). No Node, no proof server, no Docker:
//!
//! 1. derive the wallet's keys from its seed as the TS wallet SDK does;
//! 2. rebuild its DUST from the indexer's DUST events;
//! 3. build the notary's `notarize(c)` call against the contract's current
//!    state, pay its fee with DUST, prove everything locally, seal;
//! 4. submit to the node and wait for the indexer to show it in a block.
//!
//! Development spike, behind the `native` feature and the
//! `metis notarize --native` command (local devnet only).

pub mod chain;
pub mod keys;
pub mod prover;
pub mod tx;

use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, bail};
use midnight_base_crypto::hash::HashOutput;
use midnight_base_crypto::time::Timestamp;
use midnight_coin_structure::contract::ContractAddress;
use midnight_ledger_v9::structure::LedgerParameters;
use midnight_serialize::tagged_deserialize;
use rand::SeedableRng as _;
use rand::rngs::StdRng;

use crate::notary::{from_hex32, to_hex};

/// What `--native` needs, from the dev config file.
pub struct Config {
    pub network_id: String,
    pub node_url: String,
    pub indexer_url: String,
    pub contract: [u8; 32],
    pub seed: [u8; 32],
}

impl std::fmt::Debug for Config {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Config")
            .field("network_id", &self.network_id)
            .field("node_url", &self.node_url)
            .field("indexer_url", &self.indexer_url)
            .field("contract", &to_hex(&self.contract))
            .finish_non_exhaustive()
    }
}

impl Config {
    /// Read the dev config JSON (the same file as `--dev-sidecar`'s:
    /// `networkId`, `nodeUrl`, `indexerUrl`, `contractAddress`, `seed`).
    pub fn from_json(config: &serde_json::Value) -> Result<Self> {
        let field = |key: &str| {
            config
                .get(key)
                .and_then(serde_json::Value::as_str)
                .with_context(|| format!("the dev config has no {key}"))
        };
        let contract = field("contractAddress")?.trim_start_matches("0x");
        Ok(Self {
            network_id: field("networkId")?.to_string(),
            node_url: field("nodeUrl")?.to_string(),
            indexer_url: field("indexerUrl")?.to_string(),
            contract: from_hex32(contract).context("contractAddress is not 32 bytes of hex")?,
            seed: keys::parse_seed(field("seed")?)?,
        })
    }
}

/// Wall-clock milliseconds per phase.
#[derive(Clone, Debug, Default)]
pub struct Timings {
    pub sync_ms: u128,
    pub build_ms: u128,
    pub prove_ms: u128,
    pub submit_ms: u128,
    pub inclusion_ms: u128,
}

#[derive(Clone, Debug)]
pub enum Outcome {
    Included {
        tx_hash: String,
        block_height: i64,
        block_time_ms: i64,
        fee: u128,
        fee_reported: Option<String>,
        timings: Timings,
    },
    AlreadyNotarized,
}

/// The wallet as the chain sees it right now.
pub struct WalletView {
    pub address: String,
    pub dust_public: String,
    pub dust_balance: u128,
    pub dust_utxos: usize,
    pub dust_events: usize,
    pub tip_height: u64,
}

struct Synced {
    keys: keys::Keys,
    dust: tx::Dust,
    params: LedgerParameters,
    now: Timestamp,
    tip_height: u64,
    events: usize,
}

fn sync(config: &Config, indexer: &chain::Indexer) -> Result<Synced> {
    let keys = keys::Keys::derive(&config.seed)?;
    let tip = indexer.tip()?;
    let params: LedgerParameters = tagged_deserialize(&tip.ledger_parameters[..])
        .map_err(|e| anyhow::anyhow!("can't decode the ledger parameters: {e}"))?;
    let now = Timestamp::from_secs(tip.timestamp_ms / 1000);
    let events = indexer.dust_events(Duration::from_secs(5))?;
    let dust = tx::Dust::replay(keys.dust_secret.clone(), &params, &events, now)?;
    Ok(Synced {
        keys,
        dust,
        params,
        now,
        tip_height: tip.height,
        events: events.len(),
    })
}

/// Milestones 1 and 2: the address and the DUST balance, from the chain.
pub fn wallet(config: &Config) -> Result<WalletView> {
    let indexer = chain::Indexer::new(&config.indexer_url)?;
    let s = sync(config, &indexer)?;
    let mut dust_public = Vec::new();
    midnight_serialize::Serializable::serialize(&s.keys.dust_public(), &mut dust_public)?;
    Ok(WalletView {
        address: s.keys.night_address(&config.network_id)?,
        dust_public: to_hex(&dust_public),
        dust_balance: s.dust.balance(s.now),
        dust_utxos: s.dust.state.utxos().count(),
        dust_events: s.events,
        tip_height: s.tip_height,
    })
}

/// The whole notarization. `say` gets one line per phase.
pub fn notarize(
    config: &Config,
    commitment: [u8; 32],
    mut say: impl FnMut(&str),
) -> Result<Outcome> {
    let mut timings = Timings::default();
    let indexer = chain::Indexer::new(&config.indexer_url)?;
    let address = to_hex(&config.contract);

    let t = Instant::now();
    let s = sync(config, &indexer)?;
    let state_bytes = indexer
        .contract_state(&address)?
        .with_context(|| format!("the indexer knows no contract {address}"))?;
    timings.sync_ms = t.elapsed().as_millis();
    say(&format!(
        "synced in {} ms: wallet {}, {} DUST events, DUST {} SPECK at block {}",
        timings.sync_ms,
        s.keys.night_address(&config.network_id)?,
        s.events,
        s.dust.balance(s.now),
        s.tip_height
    ));
    if crate::indexer::commitment_in_state(&state_bytes, &commitment)
        .map_err(|e| anyhow::anyhow!("{e}"))?
    {
        return Ok(Outcome::AlreadyNotarized);
    }

    let t = Instant::now();
    let state = tx::decode_contract_state(&state_bytes)?;
    let mut rng = StdRng::from_entropy();
    let ttl = s.now + s.params.global_ttl;
    let call = tx::notarize_call(
        &mut rng,
        &config.network_id,
        &s.params,
        ContractAddress(HashOutput(config.contract)),
        &state,
        commitment,
        ttl,
    )?;
    let (mut unproven, mut fee) = tx::pay_fees(&call, &s.dust, &s.params, s.now, 0)?;
    timings.build_ms = t.elapsed().as_millis();
    say(&format!(
        "built the call and its DUST payment in {} ms (fee estimate {fee} SPECK)",
        timings.build_ms
    ));

    let t = Instant::now();
    let mut sealed = tx::prove(&unproven, &s.params, &mut rng)?;
    // The estimate is made before proving; check the real thing, and pay
    // more if it falls short (rare: the ledger's size estimate is generous).
    for attempt in 0.. {
        let (real_fee, missing) = tx::check_sealed(&sealed, &s.params)?;
        fee = real_fee;
        if missing == 0 {
            break;
        }
        if attempt == 3 {
            bail!("the proven transaction still owes {missing} SPECK of fees after 3 retries");
        }
        say(&format!(
            "proven fee is {missing} SPECK short; paying more and proving again"
        ));
        (unproven, _) = tx::pay_fees(&call, &s.dust, &s.params, s.now, missing + fee)?;
        sealed = tx::prove(&unproven, &s.params, &mut rng)?;
    }
    timings.prove_ms = t.elapsed().as_millis();
    let bytes = tx::serialize_tx(&sealed)?;
    let hash = sealed.transaction_hash().0.0;
    say(&format!(
        "proven and sealed in {} ms: {} bytes, transaction {}",
        timings.prove_ms,
        bytes.len(),
        to_hex(&hash)
    ));

    let t = Instant::now();
    let extrinsic = chain::submit(&config.node_url, &bytes)?;
    timings.submit_ms = t.elapsed().as_millis();
    say(&format!("submitted to the node (extrinsic {extrinsic})"));

    let t = Instant::now();
    let deadline = Instant::now() + Duration::from_secs(180);
    let included = loop {
        if let Some(found) = indexer.transaction(&hash)? {
            break found;
        }
        if Instant::now() > deadline {
            bail!(
                "transaction {} not in a block after 3 minutes",
                to_hex(&hash)
            );
        }
        std::thread::sleep(Duration::from_millis(500));
    };
    timings.inclusion_ms = t.elapsed().as_millis();
    if included.status != "SUCCESS" {
        bail!(
            "transaction {} is in block {} but its result is {}",
            to_hex(&hash),
            included.block_height,
            included.status
        );
    }
    Ok(Outcome::Included {
        tx_hash: to_hex(&hash),
        block_height: included.block_height,
        block_time_ms: included.block_time_ms,
        fee,
        fee_reported: included.fee,
        timings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn config() -> serde_json::Value {
        json!({
            "networkId": "undeployed",
            "nodeUrl": "ws://127.0.0.1:19944",
            "indexerUrl": "http://127.0.0.1:18088/api/v4/graphql",
            "contractAddress": format!("0x{}", "AB".repeat(32)),
            "seed": "5e".repeat(32),
        })
    }

    #[test]
    fn reads_the_dev_config_and_never_shows_the_seed() {
        let c = Config::from_json(&config()).unwrap();
        assert_eq!(c.contract, [0xab; 32]);
        assert_eq!(c.seed, [0x5e; 32]);
        let shown = format!("{c:?}");
        assert!(!shown.contains(&"5e".repeat(32)));
        assert!(shown.contains(&"ab".repeat(32)));
    }

    #[test]
    fn rejects_incomplete_or_malformed_configs() {
        for key in [
            "networkId",
            "nodeUrl",
            "indexerUrl",
            "contractAddress",
            "seed",
        ] {
            let mut c = config();
            c.as_object_mut().unwrap().remove(key);
            let err = Config::from_json(&c).unwrap_err().to_string();
            assert!(err.contains(key), "{err}");
        }
        let mut c = config();
        c["seed"] = json!("abcd");
        let err = format!("{:#}", Config::from_json(&c).unwrap_err());
        assert!(err.contains("seed") && !err.contains("abcd"), "{err}");
        let mut c = config();
        c["contractAddress"] = json!("xyz");
        assert!(Config::from_json(&c).is_err());
    }
}
