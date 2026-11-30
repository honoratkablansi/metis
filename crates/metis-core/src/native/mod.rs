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
//! Since B2 it also follows the wallet's NIGHT ([`night`], from the indexer's
//! `unshieldedTransactions` subscription), registers that NIGHT for DUST
//! ([`register_synced`]) and sends NIGHT ([`transfer_synced`]). Those are
//! signed with the wallet's NIGHT key, after their fee is paid.
//!
//! The app's backend (`src/notarize_native.rs`) and the development command
//! `metis notarize --native` both use it. Errors that a user can act on carry
//! a [`Failure`] (see [`failure`]).

pub mod chain;
pub mod keys;
pub mod night;
pub mod persist;
pub mod prover;
// The team wallet's fee payer (`docs/TEAMS.md` §3.5): only the devnet test
// uses it until the team UI does.
#[cfg_attr(not(test), allow(dead_code))]
pub mod sponsor;
pub mod stake;
pub mod team_keys;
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
    /// No NIGHT to register for DUST.
    NoNight,
    /// Every NIGHT output generates DUST already.
    AlreadyRegistered { utxos: usize },
    /// A first registration pays its fee from the DUST its NIGHT would have
    /// generated so far, and that isn't enough yet.
    DustNotYet {
        need: u128,
        available: u128,
        wait_secs: u64,
    },
    /// The NIGHT output can never generate enough DUST for the fee.
    NightTooSmall { need: u128, cap: u128 },
    /// Not enough NIGHT for a transfer.
    NotEnoughNight { need: u128, balance: u128 },
    /// The node's runtime isn't the one Metis encodes transactions for.
    NodeChanged(String),
    /// The chain's DUST history can't be replayed (older ledger events).
    DustHistory(String),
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
            Failure::NoNight => f.write_str("the wallet has no NIGHT to register for DUST"),
            Failure::AlreadyRegistered { utxos } => write!(
                f,
                "already registered: all {utxos} NIGHT output(s) of the wallet generate DUST"
            ),
            Failure::DustNotYet {
                need,
                available,
                wait_secs,
            } => write!(
                f,
                "the NIGHT has generated {available} SPECK of DUST so far, and its registration \
                 fee needs about {need}: try again in about {} minute(s)",
                wait_secs.div_ceil(60).max(1)
            ),
            Failure::NightTooSmall { need, cap } => write!(
                f,
                "the NIGHT output can back at most {cap} SPECK of DUST, less than the \
                 registration fee of about {need}"
            ),
            Failure::NotEnoughNight { need, balance } => write!(
                f,
                "not enough NIGHT: need {need} STAR, the wallet has {balance}"
            ),
            Failure::NodeChanged(why) | Failure::DustHistory(why) => f.write_str(why),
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
    /// `None`: not given (enough for `--wallet`, `--deploy`…).
    pub contract: Option<[u8; 32]>,
    /// Where the wallet's state is kept between runs (`None`: in memory).
    pub state_dir: Option<std::path::PathBuf>,
    pub seed: [u8; 32],
}

impl std::fmt::Debug for Config {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Config")
            .field("network_id", &self.endpoints.network_id)
            .field("node_url", &self.endpoints.node_url)
            .field("indexer_url", &self.endpoints.indexer_url)
            .field("contract", &self.contract.map(|c| to_hex(&c)))
            .finish_non_exhaustive()
    }
}

impl Config {
    /// Read the dev config JSON (the same file as `--dev-sidecar`'s:
    /// `networkId`, `nodeUrl`, `indexerUrl`, `contractAddress` (optional
    /// since B4: a deploy doesn't need one), `seed`).
    pub fn from_json(config: &serde_json::Value) -> Result<Self> {
        let field = |key: &str| {
            config
                .get(key)
                .and_then(serde_json::Value::as_str)
                .with_context(|| format!("the dev config has no {key}"))
        };
        let contract = match config
            .get("contractAddress")
            .and_then(serde_json::Value::as_str)
        {
            Some(c) if !c.trim().is_empty() => Some(
                from_hex32(c.trim().trim_start_matches("0x"))
                    .context("contractAddress is not 32 bytes of hex")?,
            ),
            // The network's shared notary, if Metis has one built in.
            _ => crate::notarize::default_contract_for(field("networkId")?)
                .map(|c| from_hex32(c).context("the built-in contract address"))
                .transpose()?,
        };
        Ok(Self {
            endpoints: Endpoints {
                network_id: field("networkId")?.to_string(),
                node_url: field("nodeUrl")?.to_string(),
                indexer_url: field("indexerUrl")?.to_string(),
                indexer_ws_url: None,
            },
            contract,
            state_dir: None,
            seed: keys::parse_seed(field("seed")?)?,
        })
    }
}

/// What `--native --transfer` sends.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TransferRequest {
    /// The recipient's `mn_addr_<network>1…` address.
    pub to: String,
    /// STAR (10⁻⁶ NIGHT).
    pub amount: u128,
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

/// A transaction that made it into a block.
#[derive(Clone, Debug)]
pub struct Landed {
    pub tx_hash: String,
    pub block_height: i64,
    pub block_time_ms: i64,
    /// Fee paid for, in SPECK (with margin).
    pub fee: u128,
    pub fee_reported: Option<String>,
    pub timings: Timings,
    /// `SUCCESS`, `PARTIAL_SUCCESS` or `FAILURE`, as the indexer says.
    pub status: String,
}

impl Landed {
    /// This, if it fully succeeded; else [`Failure::TxFailed`].
    pub fn succeeded(self) -> Result<Self> {
        if self.status == "SUCCESS" {
            return Ok(self);
        }
        bail!(Failure::TxFailed(format!(
            "transaction {} is in block {} but its result is {}",
            self.tx_hash, self.block_height, self.status
        )))
    }
}

/// What a transaction reports while it runs: progress, and the moment the
/// node took it (see [`Submission`]).
pub struct Hooks<'a> {
    pub report: &'a mut dyn FnMut(Progress<'_>),
    pub on_submit: &'a mut dyn FnMut(&Submission<'_>) -> Result<()>,
}

/// A DUST registration that landed.
#[derive(Clone, Debug)]
pub struct Registered {
    /// NIGHT outputs registered.
    pub utxos: usize,
    /// DUST claimed from the paying output for the fee.
    pub allow_fee_payment: u128,
    /// Whether DUST the wallet had paid part of the fee.
    pub paid_with_dust: bool,
    pub landed: Landed,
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
    /// The same commitment landed first, from another transaction, after
    /// the membership check: the notarization exists (in `winner_*`). Ours
    /// failed on-chain (its fee was paid) or was refused by the node.
    LostRace {
        winner_tx: String,
        block_height: i64,
        block_time_ms: i64,
        ours: Option<String>,
        /// Our fee as the indexer reports it, if ours landed.
        our_fee_reported: Option<String>,
    },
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
    /// STAR in unspent NIGHT outputs.
    pub night_balance: u128,
    pub night_utxos: usize,
    /// NIGHT outputs that don't generate DUST yet.
    pub night_unregistered: usize,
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
    night: night::NightUtxos,
    /// Transactions in flight and the DUST they spend.
    bookings: Vec<persist::Booking>,
    /// Where the state is kept between runs (`None`: in memory only).
    file: Option<persist::WalletFile>,
}

impl std::fmt::Debug for Wallet {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Wallet")
            .field("network_id", &self.network_id)
            .field("last_event", &self.last_event)
            .field("last_unshielded_tx", &self.night.last_tx)
            .finish_non_exhaustive()
    }
}

/// The wallet at a block, ready to pay a fee.
pub struct Snapshot {
    pub address: String,
    pub dust: tx::Dust,
    /// Unspent NIGHT.
    pub night: night::NightUtxos,
    /// Signs NIGHT spends and DUST registrations. Not shown by `Debug`
    /// (there is none).
    night_key: midnight_ledger_v9::structure::SigningKey,
    night_verifying: midnight_ledger_v9::structure::SignatureVerifyingKey,
    dust_public: midnight_ledger_v9::dust::DustPublicKey,
    pub params: LedgerParameters,
    pub now: Timestamp,
    pub tip_height: u64,
    /// DUST events applied in all.
    pub events: usize,
    /// Why the DUST couldn't be rebuilt, if it couldn't (the DUST is then
    /// empty): a transaction that needs DUST fails with this; one that pays
    /// for itself (a first DUST registration) still works.
    pub dust_unavailable: Option<String>,
}

impl Snapshot {
    /// Spendable DUST, in SPECK.
    pub fn dust_balance(&self) -> u128 {
        self.dust.balance(self.now)
    }
}

/// Where wallets of `network_id` keep their state under Metis's data dir.
pub fn state_dir(data_dir: &std::path::Path, network_id: &str) -> std::path::PathBuf {
    data_dir.join("midnight").join(network_id)
}

/// What `send` hands back right after the node took a transaction, so its
/// DUST can be marked as spent before the wallet's lock is released.
pub struct Submission<'a> {
    pub tx_hash: &'a str,
    pub ttl: Timestamp,
    pub spent: &'a [tx::Spent],
    /// The ledger's `pending_until` for those outputs.
    pub pending_until: Timestamp,
}

impl Wallet {
    /// A wallet kept in memory only.
    pub fn new(seed: &[u8; 32], network_id: &str) -> Result<Self> {
        Ok(Self {
            keys: keys::Keys::derive(seed)?,
            network_id: network_id.to_string(),
            dust: None,
            last_event: None,
            events: 0,
            night: night::NightUtxos::default(),
            bookings: vec![],
            file: None,
        })
    }

    /// A wallet whose state is kept in `dir` between runs (see [`persist`]).
    pub fn with_state_dir(
        seed: &[u8; 32],
        network_id: &str,
        dir: &std::path::Path,
    ) -> Result<Self> {
        let mut w = Self::new(seed, network_id)?;
        w.file = Some(persist::WalletFile::new(dir, &w.address()?));
        Ok(w)
    }

    /// The state file, if kept.
    pub fn file(&self) -> Option<&persist::WalletFile> {
        self.file.as_ref()
    }

    /// The bech32m NIGHT address.
    pub fn address(&self) -> Result<String> {
        self.keys.night_address(&self.network_id)
    }

    fn identity(&self) -> Result<persist::Identity> {
        let mut dust_public = Vec::new();
        midnight_serialize::Serializable::serialize(&self.keys.dust_public(), &mut dust_public)?;
        Ok(persist::Identity {
            network_id: self.network_id.clone(),
            address: self.address()?,
            dust_public: to_hex(&dust_public),
        })
    }

    /// Take the saved state (another process may have changed it). A file
    /// that's missing or unusable leaves the state in memory as it is.
    fn reload(&mut self) -> Result<()> {
        let Some(file) = &self.file else {
            return Ok(());
        };
        if let Some(saved) = file.load(&self.identity()?) {
            self.dust = saved.dust.map(|state| tx::Dust {
                secret: self.keys.dust_secret.clone(),
                state,
            });
            self.last_event = saved.last_event;
            self.events = saved.events;
            self.night = saved.night;
            self.bookings = saved.bookings;
        }
        Ok(())
    }

    fn save(&self) -> Result<()> {
        let Some(file) = &self.file else {
            return Ok(());
        };
        file.save(
            &self.identity()?,
            &persist::Saved {
                dust: self.dust.as_ref().map(|d| d.state.clone()),
                last_event: self.last_event,
                events: self.events,
                night: self.night.clone(),
                bookings: self.bookings.clone(),
            },
        )
    }

    /// Wait for the wallet's lock (no-op in memory). Hold it across
    /// [`Wallet::sync_locked`] and, for a transaction, until
    /// [`Wallet::record_submission`].
    pub fn lock(&self) -> Result<Option<persist::Held>> {
        self.file.as_ref().map(|f| f.lock()).transpose()
    }

    /// Catch up with the chain under the wallet's lock: see [`Wallet::sync_locked`].
    pub fn sync(&mut self, indexer: &chain::Indexer) -> Result<Snapshot> {
        let _held = self.lock()?;
        self.sync_locked(indexer)
    }

    /// Catch up with the chain: the saved state, then the tip, its ledger
    /// parameters, the NIGHT transactions and the DUST events since, and the
    /// transactions in flight (a failed or expired one gives its DUST back).
    /// Saves the result. The caller holds the lock.
    pub fn sync_locked(&mut self, indexer: &chain::Indexer) -> Result<Snapshot> {
        self.reload()?;
        let address = self.address()?;
        let mut night = self.night.clone();
        for event in indexer.unshielded_transactions(
            &address,
            night.resume_from(),
            Duration::from_secs(5),
        )? {
            night.apply(&event, &address)?;
        }
        // The DUST state must be the chain's at the end of the block whose
        // time becomes the spends' `ctime`: the ledger checks a spend's
        // proof against the DUST tree roots it recorded at that time. So
        // read the tip, then the events, and accept the pair only if no
        // block came in meanwhile (else read the new events and check
        // again). Preview makes DUST events in most blocks; without this,
        // a spend could be proven on a tree one block ahead of its `ctime`
        // and be refused ("Custom error: 170", invalid DUST spend proof).
        let mut tip = indexer.tip()?;
        let from = self.last_event.unwrap_or(0);
        let mut events = indexer.dust_events(from, Duration::from_secs(5))?;
        // The subscription starts at `from` itself, which was applied already.
        events.retain(|(id, _)| self.last_event.is_none_or(|last| *id > last));
        for _ in 0..10 {
            let again = indexer.tip()?;
            if again.height == tip.height {
                break;
            }
            tip = again;
            let seen = events.last().map(|(id, _)| *id).or(self.last_event);
            let mut more = indexer.dust_events(seen.unwrap_or(0), Duration::from_secs(2))?;
            more.retain(|(id, _)| seen.is_none_or(|last| *id > last));
            events.extend(more);
        }
        let params: LedgerParameters =
            tagged_deserialize(&tip.ledger_parameters[..]).map_err(|e| {
                anyhow!(Failure::Network(format!(
                    "can't decode the ledger parameters: {e}"
                )))
            })?;
        let now = Timestamp::from_secs(tip.timestamp_ms / 1000);
        let last_id = events.last().map(|(id, _)| *id);
        // A chain that forked from ledger 8 lists ledger 8's DUST events
        // first, then replays the whole history as ledger-9 events: skip
        // the first part when starting from nothing (`tx::is_ledger8_event`).
        if self.dust.is_none() {
            let skip = events
                .iter()
                .take_while(|(_, raw)| tx::is_ledger8_event(raw))
                .count();
            if skip > 0 {
                log::info!(
                    "skipped {skip} DUST events from before the chain's ledger-9 fork (replayed after it)"
                );
                events.drain(..skip);
            }
        }
        let replayed = match &self.dust {
            Some(d) => d.apply(&events, now),
            None => tx::Dust::replay(self.keys.dust_secret.clone(), &params, &events, now),
        };
        let (mut dust, dust_unavailable) = match replayed {
            Ok(d) => (d, None),
            Err(e) if matches!(failure(&e), Some(Failure::DustHistory(_))) => {
                log::warn!("{e:#}");
                // Nothing applied: keep no DUST state, so the next sync tries
                // again from the start.
                events.clear();
                self.dust = None;
                self.last_event = None;
                self.events = 0;
                let empty = tx::Dust::replay(self.keys.dust_secret.clone(), &params, &[], now)?;
                (empty, Some(format!("{e:#}")))
            }
            Err(e) => return Err(e),
        };
        let mut kept = Vec::new();
        for booking in std::mem::take(&mut self.bookings) {
            let hash =
                crate::notary::from_hex32(&booking.tx_hash).context("a booked transaction hash")?;
            match indexer.transaction(&hash)? {
                Some(found) if found.status == "FAILURE" => {
                    let n = dust.put_back(&booking.spent)?;
                    log::info!(
                        "transaction {} failed: {n} DUST output(s) are spendable again",
                        booking.tx_hash
                    );
                }
                // Its DUST spends were applied: the replay removes them.
                Some(_) => {}
                None if now > booking.ttl => {
                    let n = dust.put_back(&booking.spent)?;
                    log::info!(
                        "transaction {} expired unseen: {n} DUST output(s) are spendable again",
                        booking.tx_hash
                    );
                }
                None => kept.push(booking),
            }
        }
        self.bookings = kept;
        if dust_unavailable.is_none()
            && let Some(id) = last_id
        {
            self.last_event = Some(id);
        }
        self.events += events.len();
        if dust_unavailable.is_none() {
            self.dust = Some(dust.clone());
        }
        self.night = night.clone();
        self.save()?;
        Ok(Snapshot {
            address,
            dust,
            night,
            night_key: self.keys.ledger_signing(),
            night_verifying: self.keys.night_verifying(),
            dust_public: self.keys.dust_public(),
            params,
            now,
            tip_height: tip.height,
            events: self.events,
            dust_unavailable,
        })
    }

    /// The node took a transaction: mark its DUST as spent and book it, then
    /// save. The caller still holds the lock taken for the sync.
    pub fn record_submission(&mut self, sub: &Submission<'_>) -> Result<()> {
        self.reload()?;
        if sub.spent.is_empty() {
            return Ok(());
        }
        if let Some(dust) = &mut self.dust {
            dust.mark_pending(sub.spent, sub.pending_until)?;
        }
        self.bookings.push(persist::Booking {
            tx_hash: sub.tx_hash.to_string(),
            ttl: sub.ttl,
            spent: sub.spent.to_vec(),
        });
        self.save()
    }
}

/// Run a transaction under the wallet's lock: sync, then `op` with the
/// snapshot and a hook to call as soon as the node took the transaction
/// (it books the DUST spent and releases the lock). If `op` lacks DUST
/// while some of the wallet's DUST is booked by a transaction in flight
/// (another process's, say), wait for that one and try again, for up to
/// three minutes. If the node refused a call built on a contract state
/// that changed meanwhile (no fee), build it again, twice at most.
pub fn locked<R>(
    wallet: &std::sync::Mutex<Wallet>,
    indexer: &chain::Indexer,
    mut op: impl FnMut(&Snapshot, &mut dyn FnMut(&Submission<'_>) -> Result<()>) -> Result<R>,
) -> Result<R> {
    fn guard(w: &std::sync::Mutex<Wallet>) -> std::sync::MutexGuard<'_, Wallet> {
        w.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }
    let file = guard(wallet).file().cloned();
    let deadline = Instant::now() + Duration::from_secs(180);
    let mut rebuilt = 0;
    loop {
        let mut held = file.as_ref().map(|f| f.lock()).transpose()?;
        let snapshot = guard(wallet).sync_locked(indexer)?;
        let mut on_submit = |sub: &Submission<'_>| {
            let result = guard(wallet).record_submission(sub);
            held = None;
            result
        };
        let result = op(&snapshot, &mut on_submit);
        let short = matches!(&result, Err(e) if matches!(failure(e), Some(Failure::NoDust { .. })))
            && snapshot.dust.has_pending();
        let stale = matches!(&result, Err(e) if stale_transcript(e));
        if !(short || stale) || Instant::now() >= deadline || (stale && rebuilt == 2) {
            return result;
        }
        drop(result);
        if stale {
            // Refused before landing, so no fee: build it again on the
            // contract's new state.
            rebuilt += 1;
            log::info!("the contract changed while the call was built; building it again");
        } else {
            log::info!(
                "the wallet's free DUST is short while a transaction of it is in flight; waiting for it"
            );
        }
        std::thread::sleep(Duration::from_secs(if stale { 1 } else { 5 }));
    }
}

/// The dev config's wallet, with its state kept if `state_dir` is set.
fn config_wallet(config: &Config) -> Result<std::sync::Mutex<Wallet>> {
    let w = match &config.state_dir {
        Some(dir) => Wallet::with_state_dir(&config.seed, &config.endpoints.network_id, dir)?,
        None => Wallet::new(&config.seed, &config.endpoints.network_id)?,
    };
    Ok(std::sync::Mutex::new(w))
}

/// Run `op` like [`locked`] for a dev-config command, with progress lines.
fn config_send<R>(
    config: &Config,
    mut say: impl FnMut(&str),
    mut op: impl FnMut(&Snapshot, &mut Hooks<'_>) -> Result<R>,
) -> Result<R> {
    let indexer = config.endpoints.indexer()?;
    let wallet = config_wallet(config)?;
    locked(&wallet, &indexer, |s, on_submit| {
        let mut report = |p: Progress<'_>| say(p.line);
        op(
            s,
            &mut Hooks {
                report: &mut report,
                on_submit,
            },
        )
    })
}

/// Milestones 1 and 2: the address and the DUST balance, from the chain.
pub fn wallet(config: &Config) -> Result<WalletView> {
    let indexer = config.endpoints.indexer()?;
    let wallet = config_wallet(config)?;
    let mut wallet = wallet
        .into_inner()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let s = wallet.sync(&indexer)?;
    let mut dust_public = Vec::new();
    midnight_serialize::Serializable::serialize(&wallet.keys.dust_public(), &mut dust_public)?;
    Ok(WalletView {
        address: s.address.clone(),
        dust_public: to_hex(&dust_public),
        dust_balance: s.dust_balance(),
        dust_utxos: s.dust.state.utxos().count(),
        dust_events: s.events,
        night_balance: s.night.balance(),
        night_utxos: s.night.len(),
        night_unregistered: s.night.unregistered().count(),
        tip_height: s.tip_height,
    })
}

/// Register the wallet's NIGHT for DUST, for `--native --register-dust`.
pub fn register(config: &Config, say: impl FnMut(&str)) -> Result<Registered> {
    config_send(config, say, |s, hooks| {
        register_synced(s, &config.endpoints, hooks)
    })
}

/// Deploy a notary contract, for `--native --deploy`.
pub fn deploy(config: &Config, say: impl FnMut(&str)) -> Result<Deployed> {
    config_send(config, say, |s, hooks| {
        deploy_synced(s, &config.endpoints, hooks)
    })
}

/// A notary contract that landed.
#[derive(Clone, Debug)]
pub struct Deployed {
    /// Hex, as the settings and the indexer write it.
    pub address: String,
    pub landed: Landed,
}

/// Deploy a fresh notary contract (`tx::notary_contract`: immutable, the
/// compiled-in `notarize` circuit), its fee paid with DUST. The address is
/// known before submitting; after the block, the indexer must know a
/// contract there that passes the same check as any notary Metis uses.
pub fn deploy_synced(
    s: &Snapshot,
    endpoints: &Endpoints,
    hooks: &mut Hooks<'_>,
) -> Result<Deployed> {
    let t = Instant::now();
    let mut rng = StdRng::from_entropy();
    let ttl = s.now + s.params.global_ttl;
    let (stx, address) = tx::deploy(&mut rng, &endpoints.network_id, ttl)?;
    let address = to_hex(&address.0.0);
    (hooks.report)(Progress {
        step: None,
        line: &format!(
            "deploying a notary contract at {address} (immutable: no maintenance authority)"
        ),
    });
    let timings = Timings {
        build_ms: t.elapsed().as_millis(),
        ..Timings::default()
    };
    // Nothing is signed: no NIGHT is spent, and the deploy needs no proof.
    // The ledger's size estimate for an unproven deploy comes out slightly
    // low (by about 0.1% of the fee on the devnet), which cost a second
    // proof every time: pay 0.5% more up front.
    let landed = send(&stx, s, endpoints, &mut tx::unsigned, timings, 5, hooks)?.succeeded()?;
    let indexer = endpoints.indexer()?;
    let deadline = Instant::now() + Duration::from_secs(30);
    let state = loop {
        if let Some(state) = indexer.contract_state(&address)? {
            break state;
        }
        if Instant::now() > deadline {
            bail!(Failure::NoContract {
                address: address.clone()
            });
        }
        std::thread::sleep(Duration::from_millis(500));
    };
    tx::notarize_operation(&tx::decode_contract_state(&state)?)?;
    (hooks.report)(Progress {
        step: None,
        line: &format!("the indexer knows the notary contract {address}"),
    });
    Ok(Deployed { address, landed })
}

/// A team contract whose staged deploy finished: final, with every
/// compiled operation.
#[derive(Clone, Debug)]
pub struct TeamDeployed {
    /// Hex, as the settings and the indexer write it.
    pub address: String,
    /// The transactions this run sent, in order: the deploy first (unless
    /// it resumed a deploy), then the maintenance updates.
    pub stages: Vec<Landed>,
}

/// What one step of a staged team deploy did.
#[derive(Clone, Debug)]
pub enum TeamStage {
    /// A stage landed and the contract isn't final yet.
    More { address: String, landed: Landed },
    /// The contract is final; `landed` is the stage that finished it, if
    /// this step sent one.
    Done {
        address: String,
        landed: Option<Landed>,
    },
}

/// Most transactions a staged team deploy may take (it takes about three).
pub const MAX_TEAM_DEPLOY_STAGES: usize = 16;

impl Snapshot {
    /// What the team maintenance keys are derived from: the wallet's NIGHT
    /// signing key, serialized.
    fn maintenance_secret(&self) -> Result<Vec<u8>> {
        let mut out = Vec::new();
        midnight_serialize::Serializable::serialize(&self.night_key, &mut out)
            .context("serializing the wallet key")?;
        Ok(out)
    }
}

/// One transaction of a staged team deploy (`docs/TEAMS.md` §3,
/// `team::program::first_stage`), from a synced wallet that pays its fee,
/// waiting for its block and for the indexer to show its effect. `address`
/// is `None` to start a new contract, or the contract to go on with: its
/// state on the chain says what's left, so an interrupted deploy resumes
/// here (only from the wallet that started it). A final contract needs
/// nothing more: [`TeamStage::Done`] without a transaction.
pub fn team_deploy_synced(
    s: &Snapshot,
    endpoints: &Endpoints,
    genesis: &crate::team::program::TeamGenesis,
    address: Option<&str>,
    hooks: &mut Hooks<'_>,
) -> Result<TeamStage> {
    use crate::team::program::{self, TeamContractStatus};
    let key = program::maintenance_key(&s.maintenance_secret()?, genesis)?;
    let mut rng = StdRng::from_entropy();
    let ttl = s.now + s.params.global_ttl;
    let (stage, hex, counter) = match address {
        None => {
            let (stage, address) = program::first_stage(
                &mut rng,
                &endpoints.network_id,
                &s.params,
                genesis,
                &key,
                ttl,
            )?;
            let hex = to_hex(&address.0.0);
            (hooks.report)(Progress {
                step: None,
                line: &format!(
                    "deploying a team contract at {hex} with {} of its {} operations{}",
                    stage.circuits.len(),
                    crate::team::program::Circuit::ALL.len(),
                    if stage.finishes {
                        " (final)"
                    } else {
                        "; the rest follow in maintenance updates"
                    }
                ),
            });
            (stage, hex, None)
        }
        Some(hex) => {
            let addr = crate::notary::from_hex32(hex)?;
            let state = tx::decode_contract_state(&wait_for_contract(endpoints, hex)?)?;
            crate::team::contract::TeamState::from_data(state.data.get_ref())?;
            let counter = match program::team_contract_status(&state)
                .with_context(|| format!("team contract {hex}"))?
            {
                TeamContractStatus::Final => {
                    return Ok(TeamStage::Done {
                        address: hex.to_string(),
                        landed: None,
                    });
                }
                TeamContractStatus::Staging { counter, .. } => counter,
            };
            let stage = program::next_stage(
                &mut rng,
                &endpoints.network_id,
                &s.params,
                ContractAddress(HashOutput(addr)),
                &state,
                &key,
                ttl,
            )
            .with_context(|| format!("team contract {hex}"))?;
            (hooks.report)(Progress {
                step: None,
                line: &format!(
                    "team contract {hex}: maintenance update {counter} adds {}{}",
                    if stage.circuits.is_empty() {
                        "no operation".to_string()
                    } else {
                        stage
                            .circuits
                            .iter()
                            .map(|c| c.name())
                            .collect::<Vec<_>>()
                            .join(", ")
                    },
                    if stage.finishes {
                        " and empties the maintenance committee (final)"
                    } else {
                        ""
                    }
                ),
            });
            (stage, hex.to_string(), Some(counter))
        }
    };
    // The deploy's size estimate before proving comes out slightly low
    // (see `deploy_synced`); maintenance updates are alike: pay 0.5% more.
    let landed = send(
        &stage.stx,
        s,
        endpoints,
        &mut tx::unsigned,
        Timings::default(),
        5,
        hooks,
    )
    .and_then(Landed::succeeded)
    .with_context(|| format!("team contract {hex}"))?;
    // The indexer trails the block: wait until it shows this stage.
    let state = wait_for_team_stage(endpoints, &hex, counter)?;
    crate::team::contract::TeamState::from_data(state.data.get_ref())
        .context("the deployed contract isn't a team contract")?;
    match crate::team::program::team_contract_status(&state)
        .with_context(|| format!("team contract {hex}"))?
    {
        TeamContractStatus::Final => {
            (hooks.report)(Progress {
                step: None,
                line: &format!("team contract {hex} is final"),
            });
            Ok(TeamStage::Done {
                address: hex,
                landed: Some(landed),
            })
        }
        TeamContractStatus::Staging { .. } if stage.finishes => {
            bail!("team contract {hex}: the last stage landed but the contract isn't final")
        }
        TeamContractStatus::Staging { .. } => Ok(TeamStage::More {
            address: hex,
            landed,
        }),
    }
}

/// The contract at `address` once the indexer shows a stage: the deploy
/// (`after: None`), or the maintenance update made at counter `after`.
fn wait_for_team_stage(
    endpoints: &Endpoints,
    address: &str,
    after: Option<u32>,
) -> Result<midnight_onchain_runtime::state::ContractState<tx::Db>> {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let state = tx::decode_contract_state(&wait_for_contract(endpoints, address)?)?;
        if after.is_none_or(|c| state.maintenance_authority.counter > c) {
            return Ok(state);
        }
        if Instant::now() > deadline {
            bail!("the indexer doesn't show the maintenance update of team contract {address}");
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

/// Run a staged team deploy to its end: `step` sends one stage (a
/// [`team_deploy_synced`] under the wallet's lock, on a fresh sync) for the
/// contract so far (`None` before the deploy). `address` resumes a deploy.
pub fn team_deploy_stages<E>(
    mut address: Option<String>,
    mut step: impl FnMut(Option<&str>) -> std::result::Result<TeamStage, E>,
    too_long: impl FnOnce() -> E,
) -> std::result::Result<TeamDeployed, E> {
    let mut stages = Vec::new();
    for _ in 0..MAX_TEAM_DEPLOY_STAGES {
        match step(address.as_deref())? {
            TeamStage::More {
                address: at,
                landed,
            } => {
                stages.push(landed);
                address = Some(at);
            }
            TeamStage::Done { address, landed } => {
                stages.extend(landed);
                return Ok(TeamDeployed { address, stages });
            }
        }
    }
    Err(too_long())
}

fn too_many_stages() -> anyhow::Error {
    anyhow!("the team deploy took more than {MAX_TEAM_DEPLOY_STAGES} transactions")
}

/// A team contract's current state from the indexer.
pub fn wait_for_contract(endpoints: &Endpoints, address: &str) -> Result<Vec<u8>> {
    let indexer = endpoints.indexer()?;
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if let Some(state) = indexer.contract_state(address)? {
            return Ok(state);
        }
        if Instant::now() > deadline {
            bail!(Failure::NoContract {
                address: address.to_string()
            });
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

/// Call the team contract at `address` from a synced wallet. `build` makes
/// the action from the chain's current time (seconds, the tip's) and the
/// contract's current state, so `now` arguments and branch choices match
/// what the chain will see.
pub fn team_call_synced(
    s: &Snapshot,
    endpoints: &Endpoints,
    address: [u8; 32],
    build: &dyn Fn(u64, &crate::team::contract::TeamState) -> Result<crate::team::program::Action>,
    hooks: &mut Hooks<'_>,
) -> Result<Landed> {
    let indexer = endpoints.indexer()?;
    let hex = to_hex(&address);
    let bytes = indexer.contract_state(&hex)?.ok_or_else(|| {
        anyhow!(Failure::NoContract {
            address: hex.clone()
        })
    })?;
    let state = tx::decode_contract_state(&bytes)?;
    let team = crate::team::contract::TeamState::from_data(state.data.get_ref())?;
    let now = s.now.to_secs();
    let action = build(now, &team)?;
    (hooks.report)(Progress {
        step: None,
        line: &format!("team contract {hex}: {}", action.circuit().name()),
    });
    let call = crate::team::program::team_call(&team, &action, now)?;
    let mut rng = StdRng::from_entropy();
    let ttl = s.now + s.params.global_ttl;
    let stx = crate::team::program::call_tx(
        &mut rng,
        &endpoints.network_id,
        &s.params,
        ContractAddress(HashOutput(address)),
        &state,
        call,
        ttl,
    )?;
    // The size estimate before proving comes out about 2.7% low for team
    // calls (devnet, 2026-11-21), which cost a second proof every time:
    // pay 3% more up front.
    send(
        &stx,
        s,
        endpoints,
        &mut tx::unsigned,
        Timings::default(),
        30,
        hooks,
    )?
    .succeeded()
}

/// A whole staged team deploy ([`team_deploy_stages`]) from a dev config.
#[cfg_attr(not(test), allow(dead_code))]
pub fn team_deploy(
    config: &Config,
    genesis: &crate::team::program::TeamGenesis,
    say: impl FnMut(&str),
) -> Result<TeamDeployed> {
    team_deploy_resume(config, genesis, None, say)
}

/// [`team_deploy`] going on with the unfinished deploy at `address`, if any.
#[cfg_attr(not(test), allow(dead_code))]
pub fn team_deploy_resume(
    config: &Config,
    genesis: &crate::team::program::TeamGenesis,
    address: Option<&str>,
    mut say: impl FnMut(&str),
) -> Result<TeamDeployed> {
    team_deploy_stages(
        address.map(str::to_string),
        |at| {
            config_send(config, &mut say, |s, hooks| {
                team_deploy_synced(s, &config.endpoints, genesis, at, hooks)
            })
        },
        too_many_stages,
    )
}

/// For the devnet tests: try to take a finished team contract back, as its
/// deployer could if anything were left of its maintenance authority: a
/// maintenance update, signed with the deploy's maintenance key (committee
/// member 0 during the deploy), putting that key back in the committee.
/// The fee is paid as for any stage. The node must refuse it.
#[cfg(test)]
pub fn team_maintenance_after_end(
    config: &Config,
    genesis: &crate::team::program::TeamGenesis,
    address: &str,
    say: impl FnMut(&str),
) -> Result<Landed> {
    use crate::team::program;
    use midnight_ledger_v9::structure::SingleUpdate;
    use midnight_onchain_runtime::state::{
        ContractMaintenanceAuthority, ContractMaintenanceVerifyingKey,
    };
    config_send(config, say, |s, hooks| {
        let key = program::maintenance_key(&s.maintenance_secret()?, genesis)?;
        let state = tx::decode_contract_state(&wait_for_contract(&config.endpoints, address)?)?;
        let counter = state.maintenance_authority.counter;
        let take_back = SingleUpdate::ReplaceAuthority(ContractMaintenanceAuthority {
            committee: vec![ContractMaintenanceVerifyingKey::Schnorr(
                key.verifying_key(),
            )],
            threshold: 1,
            counter: counter.saturating_add(1),
        });
        let mut rng = StdRng::from_entropy();
        let addr = ContractAddress(HashOutput(from_hex32(address)?));
        let update = program::maintenance_update(&mut rng, addr, counter, vec![take_back], &key);
        let stx = tx::maintenance(
            &mut rng,
            &config.endpoints.network_id,
            update,
            s.now + s.params.global_ttl,
        );
        (hooks.report)(Progress {
            step: None,
            line: &format!("team contract {address}: maintenance update {counter} after the end"),
        });
        send(
            &stx,
            s,
            &config.endpoints,
            &mut tx::unsigned,
            Timings::default(),
            5,
            hooks,
        )?
        .succeeded()
    })
}

/// [`team_call_synced`] from a dev config.
#[cfg_attr(not(test), allow(dead_code))]
pub fn team_call(
    config: &Config,
    address: [u8; 32],
    build: &dyn Fn(u64, &crate::team::contract::TeamState) -> Result<crate::team::program::Action>,
    say: impl FnMut(&str),
) -> Result<Landed> {
    config_send(config, say, |s, hooks| {
        team_call_synced(s, &config.endpoints, address, build, hooks)
    })
}

/// Send NIGHT, for `--native --transfer`.
pub fn transfer(
    config: &Config,
    request: &TransferRequest,
    say: impl FnMut(&str),
) -> Result<Landed> {
    config_send(config, say, |s, hooks| {
        transfer_synced(s, &config.endpoints, request, hooks)
    })
}

/// Register every unregistered NIGHT output of the wallet for DUST, to the
/// wallet's own DUST key. The fee comes from the DUST the paying output
/// would have generated so far (`allow_fee_payment`), topped up from the
/// wallet's DUST if it has some. Too little of either: [`Failure::DustNotYet`]
/// with the wait. Nothing to register: [`Failure::NoNight`] or
/// [`Failure::AlreadyRegistered`]. Signed after the fee is paid (and again
/// after each fee retry), then proven, submitted and waited for.
pub fn register_synced(
    s: &Snapshot,
    endpoints: &Endpoints,
    hooks: &mut Hooks<'_>,
) -> Result<Registered> {
    let t = Instant::now();
    let dust_params = &s.params.dust;
    let plan = night::plan_registration(&s.night, s.now, dust_params)?;
    let utxos = 1 + plan.fallible.len();
    let mut rng = StdRng::from_entropy();
    let ttl = s.now + s.params.global_ttl;
    let stx = tx::registration(
        &mut rng,
        &endpoints.network_id,
        s.night_verifying.clone(),
        s.dust_public,
        &plan,
        s.now,
        ttl,
    );
    let mut sign_rng = StdRng::from_entropy();
    let key = s.night_key.clone();
    let mut sign = |t: tx::Unproven| tx::sign(t, &key, &mut sign_rng);
    let short = tx::fee_shortfall(&stx, &s.params, s.now, &mut sign)?;
    let wallet_dust = s.dust_balance();
    if short > wallet_dust {
        let need = plan.allow_fee_payment + short;
        return Err(
            match night::wait_for_dust(&plan.guaranteed, need, s.now, dust_params) {
                Some(wait_secs) => anyhow!(Failure::DustNotYet {
                    need,
                    available: plan.allow_fee_payment,
                    wait_secs,
                }),
                None => anyhow!(Failure::NightTooSmall {
                    need,
                    cap: plan.guaranteed.dust_cap(dust_params),
                }),
            },
        );
    }
    (hooks.report)(Progress {
        step: None,
        line: &format!(
            "registering {utxos} NIGHT output(s) ({} STAR) for DUST; the fee may use {} SPECK of \
             the DUST they generated so far{}",
            plan.guaranteed.value + plan.fallible.iter().map(|u| u.value).sum::<u128>(),
            plan.allow_fee_payment,
            if short > 0 {
                format!(", plus {short} SPECK of the wallet's DUST")
            } else {
                String::new()
            }
        ),
    });
    let timings = Timings {
        build_ms: t.elapsed().as_millis(),
        ..Timings::default()
    };
    let landed = send(&stx, s, endpoints, &mut sign, timings, 0, hooks)?.succeeded()?;
    Ok(Registered {
        utxos,
        allow_fee_payment: plan.allow_fee_payment,
        paid_with_dust: short > 0,
        landed,
    })
}

/// Send `request.amount` STAR to `request.to`, the change back to the
/// wallet, the fee paid with DUST. Signed after the fee is paid.
pub fn transfer_synced(
    s: &Snapshot,
    endpoints: &Endpoints,
    request: &TransferRequest,
    hooks: &mut Hooks<'_>,
) -> Result<Landed> {
    let t = Instant::now();
    let to = keys::parse_address(&request.to, &endpoints.network_id)?;
    let inputs = night::select(&s.night, request.amount)?;
    let mut rng = StdRng::from_entropy();
    let ttl = s.now + s.params.global_ttl;
    let stx = tx::transfer(
        &mut rng,
        &endpoints.network_id,
        s.night_verifying.clone(),
        &inputs,
        to,
        request.amount,
        ttl,
    )?;
    let key = s.night_key.clone();
    let mut sign = |t: tx::Unproven| tx::sign(t, &key, &mut rng);
    (hooks.report)(Progress {
        step: None,
        line: &format!(
            "sending {} STAR to {} from {} NIGHT output(s)",
            request.amount,
            request.to,
            inputs.len()
        ),
    });
    let timings = Timings {
        build_ms: t.elapsed().as_millis(),
        ..Timings::default()
    };
    send(&stx, s, endpoints, &mut sign, timings, 0, hooks)?.succeeded()
}

/// Pay `stx`'s fee with DUST, sign it (`sign`, on every candidate), prove,
/// seal, check the node's runtime, submit, book the DUST spent
/// (`hooks.on_submit`), and wait for its block. `timings` has the time spent
/// so far. `pad_permille` pays that much more DUST than the estimate, for
/// transactions whose estimate is known to come out short. A transaction
/// that lands without succeeding is returned too ([`Landed::status`]).
fn send(
    stx: &tx::Stx,
    s: &Snapshot,
    endpoints: &Endpoints,
    sign: tx::Signer<'_>,
    mut timings: Timings,
    pad_permille: u128,
    hooks: &mut Hooks<'_>,
) -> Result<Landed> {
    let report = &mut *hooks.report;
    let mut say = |step: Option<Step>, line: &str| report(Progress { step, line });
    let mut rng = StdRng::from_entropy();

    let t = Instant::now();
    let mut paid = tx::pay_fees(stx, &s.dust, &s.params, s.now, 0, sign).map_err(|e| {
        match (&s.dust_unavailable, failure(&e)) {
            (Some(why), Some(Failure::NoDust { .. })) => anyhow!(Failure::DustHistory(format!(
                "this transaction needs DUST, and the wallet's DUST can't be rebuilt: {why}"
            ))),
            _ => e,
        }
    })?;
    if pad_permille > 0 && paid.dust_spends > 0 {
        let extra = paid.dust_paid + paid.fee * pad_permille / 1000;
        paid = tx::pay_fees(stx, &s.dust, &s.params, s.now, extra, sign)?;
    }
    timings.build_ms += t.elapsed().as_millis();
    say(
        Some(Step::Proving),
        &format!(
            "built the transaction and its fee payment in {} ms (fee estimate {} SPECK, {} DUST \
             spend(s)); proving",
            timings.build_ms, paid.fee, paid.dust_spends
        ),
    );

    let t = Instant::now();
    let keys = prover::Keys::new()?;
    if paid.dust_spends > 0 {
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
    }
    let mut sealed = tx::prove(&paid.tx, &keys, &s.params, &mut rng)?;
    let mut fee = paid.fee;
    // The estimate is made before proving; check the real thing, and pay
    // more if it falls short (rare: the ledger's size estimate is generous).
    // The new candidate is signed again by `pay_fees`.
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
        // What was paid plus what's missing (with its own margin).
        paid = tx::pay_fees(
            stx,
            &s.dust,
            &s.params,
            s.now,
            paid.dust_paid + missing * 2,
            sign,
        )?;
        if paid.dust_spends > 0 {
            keys.prefetch()?;
        }
        sealed = tx::prove(&paid.tx, &keys, &s.params, &mut rng)?;
    }
    timings.prove_ms = t.elapsed().as_millis();
    submit_and_wait(&sealed, &paid.spent, fee, s, endpoints, timings, hooks)
}

/// Check the node's runtime, submit `sealed`, book the DUST it spends
/// (`spent`, through `hooks.on_submit`), and wait for its block. `fee` is
/// what it was paid for; `timings` has the time spent so far.
fn submit_and_wait(
    sealed: &tx::Sealed,
    spent: &[tx::Spent],
    fee: u128,
    s: &Snapshot,
    endpoints: &Endpoints,
    mut timings: Timings,
    hooks: &mut Hooks<'_>,
) -> Result<Landed> {
    let report = &mut *hooks.report;
    let mut say = |step: Option<Step>, line: &str| report(Progress { step, line });
    let indexer = endpoints.indexer()?;
    let bytes = tx::serialize_tx(sealed)?;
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
    chain::check_runtime(&endpoints.node_url)?;
    let extrinsic = chain::submit(&endpoints.node_url, &bytes)?;
    timings.submit_ms = t.elapsed().as_millis();
    // Book the DUST this spends before anything else can pick it (another
    // process waits for the wallet's lock until this returns).
    if let Err(e) = (hooks.on_submit)(&Submission {
        tx_hash: &tx_hash,
        ttl: s.now + s.params.global_ttl,
        spent,
        pending_until: s.now + s.params.dust.dust_grace_period,
    }) {
        log::warn!("couldn't save the DUST spent by {tx_hash}: {e:#}");
    }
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
    if included.status == "SUCCESS" {
        say(
            Some(Step::Included),
            &format!(
                "in block {} after {} ms",
                included.block_height, timings.inclusion_ms
            ),
        );
    } else {
        say(
            None,
            &format!(
                "in block {} after {} ms, but its result is {}",
                included.block_height, timings.inclusion_ms, included.status
            ),
        );
    }
    Ok(Landed {
        tx_hash,
        block_height: included.block_height,
        block_time_ms: included.block_time_ms,
        fee,
        fee_reported: included.fee,
        timings,
        status: included.status,
    })
}

/// The whole notarization for `--native`: sync, then [`notarize_synced`].
pub fn notarize(
    config: &Config,
    commitment: [u8; 32],
    mut say: impl FnMut(&str),
) -> Result<Outcome> {
    let contract = config
        .contract
        .context("the dev config has no contractAddress")?;
    let t = Instant::now();
    config_send(config, &mut say, |s, hooks| {
        let sync_ms = t.elapsed().as_millis();
        notarize_synced(s, &config.endpoints, contract, commitment, sync_ms, hooks)
    })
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
    hooks: &mut Hooks<'_>,
) -> Result<Outcome> {
    let report = &mut *hooks.report;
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
    timings.build_ms = t.elapsed().as_millis();
    // No NIGHT is spent and nothing is registered: nothing to sign.
    let sent = send(&call, s, endpoints, &mut tx::unsigned, timings, 0, hooks);
    if let Err(e) = &sent
        && stale_transcript(e)
    {
        // Built on a state another call changes (it may still be waiting
        // for its block): wait until the contract's state moves on, so the
        // race check below and a rebuild (by `locked`) see it.
        let deadline = Instant::now() + Duration::from_secs(90);
        while Instant::now() < deadline
            && indexer.contract_state(&address)?.as_deref() == Some(&state_bytes[..])
        {
            std::thread::sleep(Duration::from_secs(1));
        }
    }
    // Lost a race? The same commitment may have landed from another
    // transaction after the membership check above: ours then fails
    // on-chain (fee paid) or is refused by the node (no fee).
    let (ours, our_fee, upto) = match &sent {
        Ok(l) if l.status == "SUCCESS" => (None, None, 0),
        Ok(l) => (
            Some(l.tx_hash.clone()),
            l.fee_reported.clone(),
            l.block_height,
        ),
        Err(e) if matches!(failure(e), Some(Failure::Rejected(_))) => {
            (None, None, indexer.tip()?.height as i64)
        }
        Err(_) => (None, None, 0),
    };
    if upto > 0
        && let Some((winner_tx, block_height, block_time_ms)) = race_winner(
            &indexer,
            &address,
            &commitment,
            s.tip_height as i64 + 1,
            upto,
        )?
    {
        (hooks.report)(Progress {
            step: None,
            line: &format!(
                "the same commitment landed first, in transaction {winner_tx} (block \
                 {block_height}){}",
                match (&ours, &our_fee) {
                    (Some(tx), fee) => format!(
                        "; ours ({tx}) failed on-chain and its fee was still paid ({} SPECK by \
                         the indexer)",
                        fee.as_deref().unwrap_or("?")
                    ),
                    (None, _) => "; the node refused ours, so no fee was paid".into(),
                }
            ),
        });
        return Ok(Outcome::LostRace {
            winner_tx,
            block_height,
            block_time_ms,
            ours,
            our_fee_reported: our_fee,
        });
    }
    let landed = sent?.succeeded()?;
    Ok(Outcome::Included {
        tx_hash: landed.tx_hash,
        block_height: landed.block_height,
        block_time_ms: landed.block_time_ms,
        fee: landed.fee,
        fee_reported: landed.fee_reported,
        timings: landed.timings,
    })
}

/// The node refused a call because its transcript no longer fits the
/// contract's state (`Custom error: 104`): built on a state another call
/// changed before ours was applied (see `tx::concurrent_budget`).
fn stale_transcript(e: &anyhow::Error) -> bool {
    matches!(failure(e), Some(Failure::Rejected(why)) if why.contains("Custom error: 104"))
}

/// The transaction that put `commitment` into the contract's state, found
/// among its actions in blocks `from..=to`: the first one whose state (at
/// the end of its block) holds it.
fn race_winner(
    indexer: &chain::Indexer,
    address: &str,
    commitment: &[u8; 32],
    from: i64,
    to: i64,
) -> Result<Option<(String, i64, i64)>> {
    // Keep it bounded: a race is a matter of a few blocks.
    for height in from.max(to - 50)..=to {
        let Some(action) = indexer.contract_action_at(address, height)? else {
            continue;
        };
        let holds = crate::indexer::commitment_in_state(&action.state, commitment)
            .map_err(|e| anyhow!("can't read the contract state: {e}"))?;
        if holds {
            return Ok(Some((
                action.tx_hash,
                action.block_height,
                action.block_time_ms,
            )));
        }
    }
    Ok(None)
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

    /// Live, read-only (B3 groundwork): a full DUST sync of a Preview
    /// wallet, the size of its saved state, then a resumed sync as a new
    /// process would do it, and the node's runtime guard. Nothing is sent.
    /// `METIS_PREVIEW_WALLET=<wallets file with key P> cargo test --release
    /// -- --ignored preview_sync_timing --nocapture`. The seed isn't printed.
    #[test]
    #[ignore = "needs the internet and METIS_PREVIEW_WALLET"]
    fn preview_sync_timing() {
        let path = std::env::var("METIS_PREVIEW_WALLET").expect("METIS_PREVIEW_WALLET");
        let file: serde_json::Value =
            serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        let seed = keys::parse_seed(file["P"]["seed"].as_str().unwrap()).unwrap();
        let dir = std::env::temp_dir().join(format!("metis-preview-sync-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let indexer =
            chain::Indexer::new("https://indexer.preview.midnight.network/api/v4/graphql").unwrap();

        let t = Instant::now();
        chain::check_runtime("wss://rpc.preview.midnight.network").unwrap();
        eprintln!("runtime guard: ok in {} ms", t.elapsed().as_millis());

        let t = Instant::now();
        let mut fresh = Wallet::with_state_dir(&seed, "preview", &dir).unwrap();
        let s = match fresh.sync(&indexer) {
            Ok(s) => s,
            Err(e) => {
                // Seen on 2026-11-20: Preview's DUST history starts with
                // ledger 8 events, which ledger 9's crate can't decode.
                eprintln!(
                    "fresh sync stopped after {} ms: {e:#}",
                    t.elapsed().as_millis()
                );
                let _ = std::fs::remove_dir_all(&dir);
                return;
            }
        };
        let fresh_ms = t.elapsed().as_millis();
        let state = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .find(|e| e.file_name().to_string_lossy().ends_with(".json"))
            .unwrap();
        let size = state.metadata().unwrap().len();
        eprintln!(
            "fresh sync: {fresh_ms} ms, {} DUST events, tip {}, wallet {}, NIGHT {} STAR, DUST {} SPECK; \
             saved state {size} bytes",
            s.events,
            s.tip_height,
            s.address,
            s.night.balance(),
            s.dust_balance()
        );

        let t = Instant::now();
        let mut resumed = Wallet::with_state_dir(&seed, "preview", &dir).unwrap();
        let r = resumed.sync(&indexer).unwrap();
        eprintln!(
            "resumed sync (new wallet from the file): {} ms, {} DUST events in all, tip {}",
            t.elapsed().as_millis(),
            r.events,
            r.tip_height
        );
        assert!(r.events >= s.events);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn reads_the_dev_config_and_never_shows_the_seed() {
        let c = Config::from_json(&config()).unwrap();
        assert_eq!(c.contract, Some([0xab; 32]));
        assert_eq!(c.endpoints.network_id, "undeployed");
        assert_eq!(c.seed, [0x5e; 32]);
        let shown = format!("{c:?}");
        assert!(!shown.contains(&"5e".repeat(32)));
        assert!(shown.contains(&"ab".repeat(32)));
    }

    #[test]
    fn rejects_incomplete_or_malformed_configs() {
        for key in ["networkId", "nodeUrl", "indexerUrl", "seed"] {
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
        // No contract: fine for a deploy.
        let mut c = config();
        c.as_object_mut().unwrap().remove("contractAddress");
        assert_eq!(Config::from_json(&c).unwrap().contract, None);
        // On Preview the built-in shared notary is the default.
        c["networkId"] = json!("preview");
        assert_eq!(
            Config::from_json(&c).unwrap().contract.map(|c| to_hex(&c)),
            Some(crate::notarize::PREVIEW_NOTARY.to_string())
        );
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
