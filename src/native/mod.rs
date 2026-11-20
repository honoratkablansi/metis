//! Notarize option B (`docs/NOTARIZE.md` §12): the whole notarization
//! in-process, in Rust, with Midnight's crates (`midnight-ledger-v9` with
//! `proving`, `midnight-zkir` 2 and 3, …). No Node, no proof server, no
//! Docker:
//!
//! 1. derive the wallet's keys from its seed as the TS wallet SDK does;
//! 2. rebuild its DUST from the indexer's DUST events ([`Wallet::sync`],
//!    incremental after the first time);
//! 3. build the notary's `notarize(c)` call against the contract's current
//!    state, pay its fee with DUST, prove everything locally, seal;
//! 4. submit to the node and wait for the indexer to show it in a block.
//!
//! The app's backend (`src/notarize_native.rs`) and the development command
//! `metis notarize --native` both use it. Errors that a user can act on carry
//! a [`Failure`] (see [`failure`]).

pub mod chain;
pub mod keys;
pub mod prover;
pub mod tx;

use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, anyhow, bail};
use midnight_base_crypto::hash::HashOutput;
use midnight_base_crypto::time::Timestamp;
use midnight_coin_structure::contract::ContractAddress;
use midnight_ledger_v9::structure::LedgerParameters;
use midnight_serialize::tagged_deserialize;
use rand::SeedableRng as _;
use rand::rngs::StdRng;

use crate::notary::{from_hex32, to_hex};

/// Why a native operation failed, when it's something the user can act on.
/// Attached to `anyhow` errors as their root cause.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Failure {
    /// Not enough DUST for the fee.
    NoDust { need: u128, balance: u128 },
    /// The indexer knows no contract at this address.
    NoContract { address: String },
    /// A contract without a `notarize` entry point.
    NotANotary,
    /// A notary whose `notarize` verifier key isn't the one compiled in.
    WrongVerifierKey,
    /// The indexer or the node can't be reached (or answered garbage).
    Network(String),
    /// The ZK parameters or keys can't be fetched or are damaged.
    Params(String),
    /// The node refused the transaction.
    Rejected(String),
    /// The transaction is in a block but didn't succeed.
    TxFailed(String),
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Failure::NoDust { need, balance } => write!(
                f,
                "not enough DUST: need {need} SPECK, the wallet has {balance}"
            ),
            Failure::NoContract { address } => write!(f, "the indexer knows no contract {address}"),
            Failure::NotANotary => {
                f.write_str("the contract has no `notarize` entry point: not a Metis notary")
            }
            Failure::WrongVerifierKey => f.write_str(
                "the contract's `notarize` verifier key differs from the one compiled into Metis \
                 (a different build of notary.compact?)",
            ),
            Failure::Network(why) | Failure::Params(why) => f.write_str(why),
            Failure::Rejected(why) => write!(f, "the node rejected the transaction: {why}"),
            Failure::TxFailed(why) => f.write_str(why),
        }
    }
}

impl std::error::Error for Failure {}

/// The [`Failure`] behind `e`, if any. Proving errors from a parameter
/// download (the ledger crates report them as text) count as
/// [`Failure::Params`].
pub fn failure(e: &anyhow::Error) -> Option<Failure> {
    if let Some(f) = e.chain().find_map(|c| c.downcast_ref::<Failure>()) {
        return Some(f.clone());
    }
    let text = format!("{e:#}");
    let params = [
        "Failed to fetch data",
        "Hash mismatch in data stored",
        "Could not determine $HOME",
        "Midnight parameter cache",
    ];
    params
        .iter()
        .any(|p| text.contains(p))
        .then_some(Failure::Params(text))
}

/// Where a network is reached.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Endpoints {
    pub network_id: String,
    pub node_url: String,
    /// GraphQL over HTTP(S). May hold a secret query (Blockfrost): not shown.
    pub indexer_url: String,
    /// `None`: derived from `indexer_url` (`ws(s)://…/ws`).
    pub indexer_ws_url: Option<String>,
}

impl Endpoints {
    pub fn indexer(&self) -> Result<chain::Indexer> {
        match &self.indexer_ws_url {
            Some(ws) => Ok(chain::Indexer::with_ws(&self.indexer_url, ws)),
            None => chain::Indexer::new(&self.indexer_url),
        }
    }
}

/// What `--native` needs, from the dev config file.
pub struct Config {
    pub endpoints: Endpoints,
    pub contract: [u8; 32],
    pub seed: [u8; 32],
}

impl std::fmt::Debug for Config {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Config")
            .field("network_id", &self.endpoints.network_id)
            .field("node_url", &self.endpoints.node_url)
            .field("indexer_url", &self.endpoints.indexer_url)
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
            endpoints: Endpoints {
                network_id: field("networkId")?.to_string(),
                node_url: field("nodeUrl")?.to_string(),
                indexer_url: field("indexerUrl")?.to_string(),
                indexer_ws_url: None,
            },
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

/// Where a notarization is, after the sync. `Submitted` comes as soon as the
/// node took the transaction, before inclusion: record its hash then, so a
/// crash while waiting for the block can be resumed through the indexer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    Proving,
    Submitted { tx_hash: String },
    Included,
}

/// One progress report: the step (if it starts one) and a line for logs and
/// the command line.
pub struct Progress<'a> {
    pub step: Option<Step>,
    pub line: &'a str,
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

/// The wallet's keys and its DUST as of the last [`Wallet::sync`]. Keep it
/// between syncs: the next one only reads the DUST events since.
pub struct Wallet {
    keys: keys::Keys,
    network_id: String,
    dust: Option<tx::Dust>,
    /// Id of the last DUST event applied.
    last_event: Option<u64>,
    events: usize,
}

impl std::fmt::Debug for Wallet {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Wallet")
            .field("network_id", &self.network_id)
            .field("last_event", &self.last_event)
            .finish_non_exhaustive()
    }
}

/// The wallet at a block, ready to pay a fee.
pub struct Snapshot {
    pub address: String,
    pub dust: tx::Dust,
    pub params: LedgerParameters,
    pub now: Timestamp,
    pub tip_height: u64,
    /// DUST events applied in all.
    pub events: usize,
}

impl Snapshot {
    /// Spendable DUST, in SPECK.
    pub fn dust_balance(&self) -> u128 {
        self.dust.balance(self.now)
    }
}

impl Wallet {
    pub fn new(seed: &[u8; 32], network_id: &str) -> Result<Self> {
        Ok(Self {
            keys: keys::Keys::derive(seed)?,
            network_id: network_id.to_string(),
            dust: None,
            last_event: None,
            events: 0,
        })
    }

    /// The bech32m NIGHT address.
    pub fn address(&self) -> Result<String> {
        self.keys.night_address(&self.network_id)
    }

    /// Catch up with the chain: the tip, its ledger parameters, and the DUST
    /// events since the last sync.
    pub fn sync(&mut self, indexer: &chain::Indexer) -> Result<Snapshot> {
        let tip = indexer.tip()?;
        let params: LedgerParameters =
            tagged_deserialize(&tip.ledger_parameters[..]).map_err(|e| {
                anyhow!(Failure::Network(format!(
                    "can't decode the ledger parameters: {e}"
                )))
            })?;
        let now = Timestamp::from_secs(tip.timestamp_ms / 1000);
        let from = self.last_event.unwrap_or(0);
        let mut events = indexer.dust_events(from, Duration::from_secs(5))?;
        // The subscription starts at `from` itself, which was applied already.
        events.retain(|(id, _)| self.last_event.is_none_or(|last| *id > last));
        let dust = match &self.dust {
            Some(d) => d.apply(&events, now)?,
            None => tx::Dust::replay(self.keys.dust_secret.clone(), &params, &events, now)?,
        };
        if let Some((id, _)) = events.last() {
            self.last_event = Some(*id);
        }
        self.events += events.len();
        self.dust = Some(dust.clone());
        Ok(Snapshot {
            address: self.address()?,
            dust,
            params,
            now,
            tip_height: tip.height,
            events: self.events,
        })
    }
}

/// Milestones 1 and 2: the address and the DUST balance, from the chain.
pub fn wallet(config: &Config) -> Result<WalletView> {
    let indexer = config.endpoints.indexer()?;
    let mut wallet = Wallet::new(&config.seed, &config.endpoints.network_id)?;
    let s = wallet.sync(&indexer)?;
    let mut dust_public = Vec::new();
    midnight_serialize::Serializable::serialize(&wallet.keys.dust_public(), &mut dust_public)?;
    Ok(WalletView {
        address: s.address.clone(),
        dust_public: to_hex(&dust_public),
        dust_balance: s.dust_balance(),
        dust_utxos: s.dust.state.utxos().count(),
        dust_events: s.events,
        tip_height: s.tip_height,
    })
}

/// The whole notarization for `--native`: sync, then [`notarize_synced`].
pub fn notarize(
    config: &Config,
    commitment: [u8; 32],
    mut say: impl FnMut(&str),
) -> Result<Outcome> {
    let t = Instant::now();
    let indexer = config.endpoints.indexer()?;
    let mut wallet = Wallet::new(&config.seed, &config.endpoints.network_id)?;
    let s = wallet.sync(&indexer)?;
    let sync_ms = t.elapsed().as_millis();
    notarize_synced(
        &s,
        &config.endpoints,
        config.contract,
        commitment,
        sync_ms,
        |p| say(p.line),
    )
}

/// The notarization from a synced wallet: check the contract, build the
/// call and its DUST payment, prove, submit, wait for the block.
/// `sync_ms` is reported in the timings.
pub fn notarize_synced(
    s: &Snapshot,
    endpoints: &Endpoints,
    contract: [u8; 32],
    commitment: [u8; 32],
    sync_ms: u128,
    mut report: impl FnMut(Progress<'_>),
) -> Result<Outcome> {
    let mut say = |step: Option<Step>, line: &str| report(Progress { step, line });
    let mut timings = Timings {
        sync_ms,
        ..Timings::default()
    };
    let indexer = endpoints.indexer()?;
    let address = to_hex(&contract);

    let t = Instant::now();
    let state_bytes = indexer.contract_state(&address)?.ok_or_else(|| {
        anyhow!(Failure::NoContract {
            address: address.clone()
        })
    })?;
    timings.sync_ms += t.elapsed().as_millis();
    say(
        None,
        &format!(
            "synced in {} ms: wallet {}, {} DUST events, DUST {} SPECK at block {}",
            timings.sync_ms,
            s.address,
            s.events,
            s.dust_balance(),
            s.tip_height
        ),
    );
    if crate::indexer::commitment_in_state(&state_bytes, &commitment).map_err(|e| {
        anyhow!(Failure::Network(format!(
            "can't read the contract state: {e}"
        )))
    })? {
        return Ok(Outcome::AlreadyNotarized);
    }

    let t = Instant::now();
    let state = tx::decode_contract_state(&state_bytes)?;
    let mut rng = StdRng::from_entropy();
    let ttl = s.now + s.params.global_ttl;
    let call = tx::notarize_call(
        &mut rng,
        &endpoints.network_id,
        &s.params,
        ContractAddress(HashOutput(contract)),
        &state,
        commitment,
        ttl,
    )?;
    let (mut unproven, mut fee) = tx::pay_fees(&call, &s.dust, &s.params, s.now, 0)?;
    timings.build_ms = t.elapsed().as_millis();
    say(
        Some(Step::Proving),
        &format!(
            "built the call and its DUST payment in {} ms (fee estimate {fee} SPECK); proving",
            timings.build_ms
        ),
    );

    let t = Instant::now();
    let keys = prover::Keys::new()?;
    if keys.missing() {
        say(
            None,
            &format!(
                "first run: downloading the proving keys and parameters into {}",
                prover::cache_dir().map_or_else(|| "?".into(), |d| d.display().to_string())
            ),
        );
    }
    keys.prefetch()?;
    let mut sealed = tx::prove(&unproven, &keys, &s.params, &mut rng)?;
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
        say(
            None,
            &format!("proven fee is {missing} SPECK short; paying more and proving again"),
        );
        (unproven, _) = tx::pay_fees(&call, &s.dust, &s.params, s.now, missing + fee)?;
        sealed = tx::prove(&unproven, &keys, &s.params, &mut rng)?;
    }
    timings.prove_ms = t.elapsed().as_millis();
    let bytes = tx::serialize_tx(&sealed)?;
    let hash = sealed.transaction_hash().0.0;
    let tx_hash = to_hex(&hash);
    say(
        None,
        &format!(
            "proven and sealed in {} ms: {} bytes, transaction {tx_hash}",
            timings.prove_ms,
            bytes.len(),
        ),
    );

    let t = Instant::now();
    let extrinsic = chain::submit(&endpoints.node_url, &bytes)?;
    timings.submit_ms = t.elapsed().as_millis();
    say(
        Some(Step::Submitted {
            tx_hash: tx_hash.clone(),
        }),
        &format!("submitted to the node (extrinsic {extrinsic})"),
    );

    let t = Instant::now();
    let deadline = Instant::now() + Duration::from_secs(180);
    let included = loop {
        if let Some(found) = indexer.transaction(&hash)? {
            break found;
        }
        if Instant::now() > deadline {
            bail!("transaction {tx_hash} not in a block after 3 minutes");
        }
        std::thread::sleep(Duration::from_millis(500));
    };
    timings.inclusion_ms = t.elapsed().as_millis();
    if included.status != "SUCCESS" {
        bail!(Failure::TxFailed(format!(
            "transaction {tx_hash} is in block {} but its result is {}",
            included.block_height, included.status
        )));
    }
    say(
        Some(Step::Included),
        &format!(
            "in block {} after {} ms",
            included.block_height, timings.inclusion_ms
        ),
    );
    Ok(Outcome::Included {
        tx_hash,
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
        assert_eq!(c.endpoints.network_id, "undeployed");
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

    #[test]
    fn failures_are_found_behind_context() {
        let e = anyhow!(Failure::NoDust {
            need: 5,
            balance: 1
        })
        .context("paying the fee")
        .context("notarize");
        assert_eq!(
            failure(&e),
            Some(Failure::NoDust {
                need: 5,
                balance: 1
            })
        );
        let e = anyhow!("proving: Failed to fetch data from https://srs.midnight.network/x");
        assert!(matches!(failure(&e), Some(Failure::Params(_))));
        assert_eq!(failure(&anyhow!("something else")), None);
    }
}
