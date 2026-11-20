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
            _ => None,
        };
        Ok(Self {
            endpoints: Endpoints {
                network_id: field("networkId")?.to_string(),
                node_url: field("nodeUrl")?.to_string(),
                indexer_url: field("indexerUrl")?.to_string(),
                indexer_ws_url: None,
            },
            contract,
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
            night: night::NightUtxos::default(),
        })
    }

    /// The bech32m NIGHT address.
    pub fn address(&self) -> Result<String> {
        self.keys.night_address(&self.network_id)
    }

    /// Catch up with the chain: the tip, its ledger parameters, the NIGHT
    /// transactions and the DUST events since the last sync.
    pub fn sync(&mut self, indexer: &chain::Indexer) -> Result<Snapshot> {
        let address = self.address()?;
        let mut night = self.night.clone();
        for event in indexer.unshielded_transactions(
            &address,
            night.resume_from(),
            Duration::from_secs(5),
        )? {
            night.apply(&event, &address)?;
        }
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
        self.night = night.clone();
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
        night_balance: s.night.balance(),
        night_utxos: s.night.len(),
        night_unregistered: s.night.unregistered().count(),
        tip_height: s.tip_height,
    })
}

/// Register the wallet's NIGHT for DUST, for `--native --register-dust`.
pub fn register(config: &Config, mut say: impl FnMut(&str)) -> Result<Registered> {
    let indexer = config.endpoints.indexer()?;
    let mut wallet = Wallet::new(&config.seed, &config.endpoints.network_id)?;
    let s = wallet.sync(&indexer)?;
    register_synced(&s, &config.endpoints, |p| say(p.line))
}

/// Deploy a notary contract, for `--native --deploy`.
pub fn deploy(config: &Config, mut say: impl FnMut(&str)) -> Result<Deployed> {
    let indexer = config.endpoints.indexer()?;
    let mut wallet = Wallet::new(&config.seed, &config.endpoints.network_id)?;
    let s = wallet.sync(&indexer)?;
    deploy_synced(&s, &config.endpoints, |p| say(p.line))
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
    mut report: impl FnMut(Progress<'_>),
) -> Result<Deployed> {
    let t = Instant::now();
    let mut rng = StdRng::from_entropy();
    let ttl = s.now + s.params.global_ttl;
    let (stx, address) = tx::deploy(&mut rng, &endpoints.network_id, ttl)?;
    let address = to_hex(&address.0.0);
    report(Progress {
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
    let landed = send(
        &stx,
        s,
        endpoints,
        &mut tx::unsigned,
        timings,
        5,
        &mut report,
    )?;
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
    report(Progress {
        step: None,
        line: &format!("the indexer knows the notary contract {address}"),
    });
    Ok(Deployed { address, landed })
}

/// Send NIGHT, for `--native --transfer`.
pub fn transfer(
    config: &Config,
    request: &TransferRequest,
    mut say: impl FnMut(&str),
) -> Result<Landed> {
    let indexer = config.endpoints.indexer()?;
    let mut wallet = Wallet::new(&config.seed, &config.endpoints.network_id)?;
    let s = wallet.sync(&indexer)?;
    transfer_synced(&s, &config.endpoints, request, |p| say(p.line))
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
    mut report: impl FnMut(Progress<'_>),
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
    report(Progress {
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
    let landed = send(&stx, s, endpoints, &mut sign, timings, 0, &mut report)?;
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
    mut report: impl FnMut(Progress<'_>),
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
    report(Progress {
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
    send(&stx, s, endpoints, &mut sign, timings, 0, &mut report)
}

/// Pay `stx`'s fee with DUST, sign it (`sign`, on every candidate), prove,
/// seal, submit, and wait for its block. `timings` has the time spent so far.
/// `pad_permille` pays that much more DUST than the estimate, for
/// transactions whose estimate is known to come out short.
fn send(
    stx: &tx::Stx,
    s: &Snapshot,
    endpoints: &Endpoints,
    sign: tx::Signer<'_>,
    mut timings: Timings,
    pad_permille: u128,
    report: &mut dyn FnMut(Progress<'_>),
) -> Result<Landed> {
    let mut say = |step: Option<Step>, line: &str| report(Progress { step, line });
    let indexer = endpoints.indexer()?;
    let mut rng = StdRng::from_entropy();

    let t = Instant::now();
    let mut paid = tx::pay_fees(stx, &s.dust, &s.params, s.now, 0, sign)?;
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
    Ok(Landed {
        tx_hash,
        block_height: included.block_height,
        block_time_ms: included.block_time_ms,
        fee,
        fee_reported: included.fee,
        timings,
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
    let contract = config
        .contract
        .context("the dev config has no contractAddress")?;
    notarize_synced(&s, &config.endpoints, contract, commitment, sync_ms, |p| {
        say(p.line)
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
    timings.build_ms = t.elapsed().as_millis();
    // No NIGHT is spent and nothing is registered: nothing to sign.
    let landed = send(
        &call,
        s,
        endpoints,
        &mut tx::unsigned,
        timings,
        0,
        &mut report,
    )?;
    Ok(Outcome::Included {
        tx_hash: landed.tx_hash,
        block_height: landed.block_height,
        block_time_ms: landed.block_time_ms,
        fee: landed.fee,
        fee_reported: landed.fee_reported,
        timings: landed.timings,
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
