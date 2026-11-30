//! Midnight on Android (A4): Notarize and habit seals with the in-process
//! prover (the `native` feature), the same paths as `metis notarize` and the
//! desktop's Notarize dialog. Without `native` the calls say so.

use std::sync::Arc;
#[cfg(feature = "native")]
use std::sync::Mutex;

use metis_core::notary::{self, Target};
use metis_core::settings::MidnightNetwork;
use metis_core::store::NotarizationStatus;

use crate::{MetisCore, Result, fail};

/// Told what a long Midnight call is doing ("Syncing the wallet…", "Proving…").
#[uniffi::export(with_foreign)]
pub trait MidnightProgress: Send + Sync {
    fn on_step(&self, label: String);
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct MidnightSettingsRecord {
    pub enabled: bool,
    /// `preview`, `preprod` or `undeployed` (a local devnet).
    pub network: String,
    pub node_url: Option<String>,
    pub indexer_url: Option<String>,
    pub proof_server_url: Option<String>,
    pub contract_address: Option<String>,
    /// The habit stake contract (test networks).
    pub stake_contract: Option<String>,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct WalletRecord {
    pub address: String,
    pub network: String,
    pub synced: bool,
    /// tNIGHT, formatted ("12.5").
    pub night: String,
    /// DUST, formatted.
    pub dust: String,
    pub unregistered_night_utxos: i64,
    pub contract: Option<String>,
    /// Why it can't notarize yet, if it can't.
    pub not_ready: Option<String>,
    pub faucet_url: Option<String>,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct NotarizationRecord {
    pub id: i64,
    /// `pending`, `submitted`, `confirmed` or `failed`.
    pub status: String,
    pub network: String,
    pub tx_hash: Option<String>,
    pub block_height: Option<i64>,
    pub block_time_ms: Option<i64>,
    pub created_at: String,
    pub error: Option<String>,
    /// Whether the task changed since (`None`: can't tell).
    pub changed_since: Option<bool>,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct StakeWeekRecord {
    pub week: i32,
    /// The week's first day, `YYYY-MM-DD`.
    pub starts: String,
    /// `met`, `missed`, `expired`, or empty while open.
    pub outcome: String,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct StakeRecord {
    /// Stake id, hex.
    pub id: String,
    pub habit_name: Option<String>,
    /// tNIGHT per week, formatted.
    pub per_week: String,
    pub weeks: Vec<StakeWeekRecord>,
    /// Made from this phone.
    pub mine: bool,
    /// This phone is its referee (can settle weeks).
    pub i_referee: bool,
}

/// Whether this build proves in-process (Notarize, seals, stakes).
#[uniffi::export]
pub fn midnight_available() -> bool {
    cfg!(feature = "native")
}

fn network_id(n: MidnightNetwork) -> String {
    n.id().to_string()
}

pub(crate) fn notarization_record(
    store: &metis_core::store::Store,
    n: &metis_core::store::Notarization,
) -> NotarizationRecord {
    NotarizationRecord {
        id: n.id,
        status: n.status.as_str().to_string(),
        network: n.network.clone(),
        tx_hash: n.tx_hash.clone(),
        block_height: n.block_height,
        block_time_ms: n.block_time_ms,
        created_at: n.created_at.clone(),
        error: n.error.clone(),
        changed_since: metis_core::notary::changed_since(store, n),
    }
}

/// The engine kept alive between calls (wallet sync is slow to redo), and
/// where its events go during a call.
#[derive(Default)]
pub(crate) struct NotaryHolder {
    #[cfg(feature = "native")]
    engine: Option<(
        metis_core::notarize::NotaryConfig,
        metis_core::notarize::Notary,
    )>,
    #[cfg(feature = "native")]
    events: Arc<Mutex<Option<std::sync::mpsc::Sender<metis_core::notarize::Event>>>>,
}

#[uniffi::export]
impl MetisCore {
    pub fn midnight_settings(&self) -> MidnightSettingsRecord {
        let g = self.lock();
        let n = &g.settings.notarize;
        let cur = n.current();
        MidnightSettingsRecord {
            enabled: n.enabled,
            network: network_id(n.network),
            node_url: cur.node_url,
            indexer_url: cur.indexer_url,
            proof_server_url: cur.proof_server_url,
            contract_address: cur
                .contract_address
                .or_else(|| metis_core::notarize::default_contract(n.network).map(String::from)),
            stake_contract: cur.stake_contract,
        }
    }

    pub fn update_midnight_settings(&self, rec: MidnightSettingsRecord) -> Result<()> {
        let network = MidnightNetwork::ALL
            .into_iter()
            .find(|n| n.id() == rec.network)
            .ok_or_else(|| fail(format!("unknown network {}", rec.network)))?;
        let mut g = self.lock();
        let s = &mut g.settings.notarize;
        s.enabled = rec.enabled;
        s.network = network;
        let cur = s.current_mut();
        let clean = |v: Option<String>| v.map(|x| x.trim().to_string()).filter(|x| !x.is_empty());
        cur.node_url = clean(rec.node_url);
        cur.indexer_url = clean(rec.indexer_url);
        cur.proof_server_url = clean(rec.proof_server_url);
        cur.stake_contract = clean(rec.stake_contract);
        let contract = clean(rec.contract_address);
        cur.contract_address =
            if contract.as_deref() == metis_core::notarize::default_contract(network) {
                None
            } else {
                contract
            };
        g.settings.save();
        Ok(())
    }

    /// Notarizations of a task, newest first.
    pub fn notarizations(&self, item_id: i64) -> Vec<NotarizationRecord> {
        let g = self.lock();
        let mut list: Vec<NotarizationRecord> = g
            .store
            .notarizations_of_item(item_id)
            .into_iter()
            .map(|n| notarization_record(&g.store, n))
            .collect();
        list.sort_by(|a, b| b.created_at.cmp(&a.created_at));
        list
    }

    /// The `.metis-proof.json` of a notarization.
    pub fn proof_json(&self, notarization_id: i64) -> Result<String> {
        let g = self.lock();
        let n = g
            .store
            .notarization(notarization_id)
            .ok_or_else(|| fail("no such notarization"))?;
        if n.status != NotarizationStatus::Confirmed {
            return Err(fail("this notarization isn't confirmed yet"));
        }
        serde_json::to_string_pretty(&notary::export_proof(n)).map_err(|e| fail(e.to_string()))
    }

    /// The wallet as the chain sees it, once synced (up to 3 minutes).
    pub fn wallet_status(&self, progress: Arc<dyn MidnightProgress>) -> Result<WalletRecord> {
        #[cfg(feature = "native")]
        {
            native::wallet_status(self, progress)
        }
        #[cfg(not(feature = "native"))]
        {
            let _ = progress;
            Err(fail("this build has no Midnight support"))
        }
    }

    /// Register the wallet's NIGHT for DUST (fees). Returns how many outputs.
    pub fn register_dust(&self) -> Result<i64> {
        #[cfg(feature = "native")]
        {
            native::with_engine(self, |e| e.register_dust().map(|n| n as i64))
        }
        #[cfg(not(feature = "native"))]
        {
            Err(fail("this build has no Midnight support"))
        }
    }

    /// Deploy a notary contract (local devnet only) and use it.
    pub fn deploy_notary_contract(&self) -> Result<String> {
        #[cfg(feature = "native")]
        {
            let address = native::with_engine(self, |e| e.deploy(false))?;
            let mut g = self.lock();
            g.settings.notarize.current_mut().contract_address = Some(address.clone());
            g.settings.save();
            drop(g);
            *self.notary.lock().unwrap_or_else(|e| e.into_inner()) = NotaryHolder::default();
            Ok(address)
        }
        #[cfg(not(feature = "native"))]
        {
            Err(fail("this build has no Midnight support"))
        }
    }

    /// Notarize a task (or a project): snapshot, commitment, proof, submit,
    /// wait for the block. Long: call it from a foreground service.
    pub fn notarize(
        &self,
        item_id: Option<i64>,
        project_id: Option<i64>,
        progress: Arc<dyn MidnightProgress>,
    ) -> Result<NotarizationRecord> {
        let target = match (item_id, project_id) {
            (Some(i), None) => Target::Task(i),
            (None, Some(p)) => Target::Project(p),
            _ => return Err(fail("notarize a task or a project")),
        };
        #[cfg(feature = "native")]
        {
            native::notarize(self, target, progress)
        }
        #[cfg(not(feature = "native"))]
        {
            let _ = (target, progress);
            Err(fail("this build has no Midnight support"))
        }
    }

    /// Seal a habit week on Midnight (all active habits' ticks of that week).
    pub fn seal_habit_week(
        &self,
        week_start: String,
        progress: Arc<dyn MidnightProgress>,
    ) -> Result<NotarizationRecord> {
        let start = crate::parse_date(&week_start)?;
        #[cfg(feature = "native")]
        {
            native::seal_week(self, start, progress)
        }
        #[cfg(not(feature = "native"))]
        {
            let _ = (start, progress);
            Err(fail("this build has no Midnight support"))
        }
    }

    /// The seal of the week starting `week_start`, if it was sealed.
    pub fn habit_week_seal(&self, week_start: String) -> Option<NotarizationRecord> {
        let start = crate::parse_date(&week_start).ok()?;
        let g = self.lock();
        let (_, n) = g.store.habit_seal(start)?;
        Some(notarization_record(&g.store, n))
    }

    /// One habit's proof from a sealed week (reveals that habit only).
    pub fn habit_seal_proof(&self, week_start: String, habit_id: i64) -> Result<String> {
        let start = crate::parse_date(&week_start)?;
        let g = self.lock();
        let (seal, n) = g
            .store
            .habit_seal(start)
            .ok_or_else(|| fail("that week isn't sealed"))?;
        if n.status != NotarizationStatus::Confirmed {
            return Err(fail("the seal isn't confirmed yet"));
        }
        let proof = metis_core::habit_seal::export_habit_proof(&seal, n, habit_id)?;
        serde_json::to_string_pretty(&proof).map_err(|e| fail(e.to_string()))
    }

    /// The stake contract for the current network, if one is set.
    pub fn stake_contract(&self) -> Option<String> {
        self.lock()
            .settings
            .notarize
            .current()
            .stake_contract
            .filter(|c| !c.trim().is_empty())
    }

    /// This phone's referee id (hex): give it to someone who stakes on you.
    pub fn my_referee_id(&self) -> Result<String> {
        let secret = self.lock().store.referee_secret()?;
        #[cfg(feature = "native")]
        {
            Ok(metis_core::notary::to_hex(
                &metis_core::stake::contract::referee_id(&secret),
            ))
        }
        #[cfg(not(feature = "native"))]
        {
            let _ = secret;
            Err(fail("this build has no Midnight support"))
        }
    }

    /// Deploy a stake contract (local devnet only) and use it.
    pub fn deploy_stake_contract(&self) -> Result<String> {
        #[cfg(feature = "native")]
        {
            let network = self.lock().settings.notarize.network;
            if network != MidnightNetwork::Undeployed {
                return Err(fail(
                    "stake contracts are deployed from the app on the local devnet only",
                ));
            }
            let address = native::with_engine(self, |e| e.stake_deploy())?;
            let mut g = self.lock();
            g.settings.notarize.current_mut().stake_contract = Some(address.clone());
            g.settings.save();
            Ok(address)
        }
        #[cfg(not(feature = "native"))]
        {
            Err(fail("this build has no Midnight support"))
        }
    }

    /// Stake `per_week` tNIGHT a week on a habit for `weeks` weeks, the
    /// first week starting on `starts` (`YYYY-MM-DD`, local midnight; the app
    /// passes the habit week's first day so stake weeks match habit weeks).
    /// Missed weeks go to `forfeit_to` (an address), or stay locked when it's empty.
    #[allow(clippy::too_many_arguments)]
    pub fn stake_on_habit(
        &self,
        habit_id: i64,
        per_week: String,
        weeks: i32,
        referee: String,
        forfeit_to: Option<String>,
        starts: Option<String>,
        progress: Arc<dyn MidnightProgress>,
    ) -> Result<String> {
        let start = match starts.as_deref().filter(|s| !s.trim().is_empty()) {
            Some(d) => {
                let day = crate::parse_date(d)?;
                let local = day
                    .and_hms_opt(0, 0, 0)
                    .and_then(|t| t.and_local_timezone(chrono::Local).earliest())
                    .ok_or_else(|| fail("bad start date"))?;
                Some(local.timestamp().max(0) as u64)
            }
            None => None,
        };
        #[cfg(feature = "native")]
        {
            native::stake(
                self, habit_id, &per_week, weeks, &referee, forfeit_to, start, progress,
            )
        }
        #[cfg(not(feature = "native"))]
        {
            let _ = (
                habit_id, per_week, weeks, referee, forfeit_to, start, progress,
            );
            Err(fail("this build has no Midnight support"))
        }
    }

    /// The stakes on the contract that concern this phone (mine, or I referee).
    pub fn stakes(&self) -> Result<Vec<StakeRecord>> {
        #[cfg(feature = "native")]
        {
            native::stakes(self)
        }
        #[cfg(not(feature = "native"))]
        {
            Err(fail("this build has no Midnight support"))
        }
    }

    /// As the referee: settle week `week` of a stake as met or missed.
    pub fn settle_stake_week(&self, stake_id: String, week: i32, met: bool) -> Result<()> {
        #[cfg(feature = "native")]
        {
            native::settle(self, &stake_id, week, Some(met))
        }
        #[cfg(not(feature = "native"))]
        {
            let _ = (stake_id, week, met);
            Err(fail("this build has no Midnight support"))
        }
    }

    /// Pay out a week nobody settled once its grace period is over.
    pub fn expire_stake_week(&self, stake_id: String, week: i32) -> Result<()> {
        #[cfg(feature = "native")]
        {
            native::settle(self, &stake_id, week, None)
        }
        #[cfg(not(feature = "native"))]
        {
            let _ = (stake_id, week);
            Err(fail("this build has no Midnight support"))
        }
    }

    /// Stop the wallet engine (leaving Notarize, or the app going away).
    pub fn shutdown_midnight(&self) {
        #[cfg(feature = "native")]
        {
            let holder =
                std::mem::take(&mut *self.notary.lock().unwrap_or_else(|e| e.into_inner()));
            if let Some((_, engine)) = holder.engine {
                engine.shutdown(std::time::Duration::from_secs(10));
            }
        }
    }
}

#[cfg(feature = "native")]
mod native {
    use std::time::{Duration, Instant};

    use metis_core::notarize::{self, Event, Notary, NotaryConfig, Recorded};
    use metis_core::store::Store;

    use super::*;

    /// Proving recurses deeply: far more stack than an Android thread (or the
    /// test runner's) has. Every engine call runs on a thread with 64 MB.
    fn on_big_stack<T: Send>(f: impl FnOnce() -> T + Send) -> T {
        std::thread::scope(|scope| {
            std::thread::Builder::new()
                .name("metis-midnight".into())
                .stack_size(64 << 20)
                .spawn_scoped(scope, f)
                .expect("starting the Midnight thread")
                .join()
                .unwrap_or_else(|p| std::panic::resume_unwind(p))
        })
    }

    /// The engine for the current settings, made (or remade) as needed.
    pub(super) fn with_engine<T: Send>(
        core: &MetisCore,
        f: impl FnOnce(&Notary) -> std::result::Result<T, notarize::NotaryError> + Send,
    ) -> Result<T> {
        with_engine_raw(core, f)?.map_err(|e| fail(e.to_string()))
    }

    /// As [`with_engine`], keeping the engine's own error (to record it).
    fn with_engine_raw<T: Send>(
        core: &MetisCore,
        f: impl FnOnce(&Notary) -> std::result::Result<T, notarize::NotaryError> + Send,
    ) -> Result<std::result::Result<T, notarize::NotaryError>> {
        let settings = core.lock().settings.notarize.clone();
        if !settings.enabled {
            return Err(fail("turn Notarize on first"));
        }
        let config = NotaryConfig::from_settings(&settings, &Store::data_dir())
            .map_err(|e| fail(e.to_string()))?;
        let mut holder = core.notary.lock().unwrap_or_else(|e| e.into_inner());
        if holder.engine.as_ref().is_none_or(|(c, _)| *c != config) {
            if let Some((_, old)) = holder.engine.take() {
                old.shutdown(Duration::from_secs(5));
            }
            let sink = holder.events.clone();
            let engine = Notary::for_config(
                config.clone(),
                Arc::new(move |e| {
                    if let Some(tx) = sink.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
                        let _ = tx.send(e);
                    }
                }),
            )
            .map_err(|e| fail(e.to_string()))?;
            holder.engine = Some((config, engine));
        }
        let (_, engine) = holder.engine.as_ref().expect("made above");
        Ok(on_big_stack(|| f(engine)))
    }

    pub(super) fn wallet_status(
        core: &MetisCore,
        progress: Arc<dyn MidnightProgress>,
    ) -> Result<WalletRecord> {
        progress.on_step("Syncing the wallet…".into());
        let network = core.lock().settings.notarize.network;
        let deadline = Instant::now() + Duration::from_secs(180);
        loop {
            let (status, funding) =
                with_engine(core, |e| Ok((e.status()?, e.funding_info().ok())))?;
            if status.synced || Instant::now() >= deadline {
                let has_contract = status.contract_address.is_some();
                return Ok(WalletRecord {
                    address: status.address.clone(),
                    network: status.network.clone(),
                    synced: status.synced,
                    night: status
                        .night
                        .map_or_else(|| "-".into(), |n| notarize::format_amount(n, 6)),
                    dust: notarize::format_amount(status.dust, 15),
                    unregistered_night_utxos: status.unregistered_night_utxos as i64,
                    contract: status.contract_address.clone(),
                    not_ready: status.not_ready_reason(has_contract).map(String::from),
                    faucet_url: funding
                        .and_then(|f| f.faucet_url)
                        .or_else(|| notarize::faucet_url(network).map(String::from)),
                });
            }
            std::thread::sleep(Duration::from_secs(2));
        }
    }

    /// Run `work` on the engine while recording its events here: a crash
    /// after submission still leaves the transaction hash in the store.
    fn while_recording<T: Send>(
        core: &MetisCore,
        progress: &Arc<dyn MidnightProgress>,
        work: impl FnOnce(&Notary) -> std::result::Result<T, notarize::NotaryError> + Send,
    ) -> Result<std::result::Result<T, notarize::NotaryError>> {
        let (tx, rx) = std::sync::mpsc::channel();
        let holder_events = core
            .notary
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .events
            .clone();
        *holder_events.lock().unwrap_or_else(|e| e.into_inner()) = Some(tx);
        let result = std::thread::scope(|scope| {
            let handle = scope.spawn(|| with_engine_raw(core, work));
            loop {
                let finished = handle.is_finished();
                while let Ok(event) = rx.try_recv() {
                    match event {
                        Event::Submitted(s) => {
                            let _ = notarize::record_submitted(&mut core.lock().store, &s);
                            progress.on_step("Submitted, waiting for a block…".into());
                        }
                        Event::Progress { step, .. } => progress.on_step(step.label().into()),
                    }
                }
                if finished {
                    break;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            handle
                .join()
                .unwrap_or_else(|_| Err(fail("the Midnight call crashed")))
        });
        *holder_events.lock().unwrap_or_else(|e| e.into_inner()) = None;
        result
    }

    fn finish(
        core: &MetisCore,
        id: i64,
        outcome: &std::result::Result<notarize::NotarizeOutcome, notarize::NotaryError>,
    ) -> Result<NotarizationRecord> {
        let mut g = core.lock();
        let recorded =
            notarize::record_outcome(&mut g.store, id, outcome).map_err(crate::MetisError::from)?;
        if let Recorded::Failed(why) = &recorded {
            return Err(fail(why.clone()));
        }
        let n = g
            .store
            .notarization(id)
            .ok_or_else(|| fail("the notarization disappeared"))?
            .clone();
        Ok(notarization_record(&g.store, &n))
    }

    pub(super) fn notarize(
        core: &MetisCore,
        target: Target,
        progress: Arc<dyn MidnightProgress>,
    ) -> Result<NotarizationRecord> {
        let status = wallet_status(core, progress.clone())?;
        if let Some(why) = status.not_ready {
            return Err(fail(format!("not ready to notarize: {why}")));
        }
        let config = core
            .notary
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .engine
            .as_ref()
            .map(|(c, _)| c.clone())
            .ok_or_else(|| fail("the wallet stopped"))?;
        let pending = notarize::prepare(&mut core.lock().store, target, &config)
            .map_err(crate::MetisError::from)?;
        let commitment = pending.commitment;
        progress.on_step("Proving…".into());
        let outcome = while_recording(core, &progress, move |e| e.notarize(&commitment))?;
        finish(core, pending.id, &outcome)
    }

    fn stake_address(core: &MetisCore) -> Result<String> {
        core.stake_contract()
            .ok_or_else(|| fail("no stake contract is set for this network"))
    }

    fn parse_tnight(s: &str) -> Option<u64> {
        let s = s.trim();
        let (whole, frac) = s.split_once('.').unwrap_or((s, ""));
        if (whole.is_empty() && frac.is_empty()) || frac.len() > 6 {
            return None;
        }
        let w: u64 = if whole.is_empty() {
            0
        } else {
            whole.parse().ok()?
        };
        let f: u64 = if frac.is_empty() {
            0
        } else {
            format!("{frac:0<6}").parse().ok()?
        };
        w.checked_mul(1_000_000)?.checked_add(f).filter(|v| *v > 0)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn stake(
        core: &MetisCore,
        habit: i64,
        per_week: &str,
        weeks: i32,
        referee: &str,
        forfeit_to: Option<String>,
        start: Option<u64>,
        progress: Arc<dyn MidnightProgress>,
    ) -> Result<String> {
        use metis_core::native::stake::{ForfeitTo, StakeRequest};
        let network = core.lock().settings.notarize.network;
        if !matches!(
            network,
            MidnightNetwork::Undeployed | MidnightNetwork::Preview | MidnightNetwork::Preprod
        ) {
            return Err(fail("stakes are for test networks"));
        }
        let per_week = parse_tnight(per_week)
            .ok_or_else(|| fail("enter an amount per week, like 5 or 2.5"))?;
        let weeks = u8::try_from(weeks)
            .ok()
            .filter(|w| (1..=52).contains(w))
            .ok_or_else(|| fail("1 to 52 weeks"))?;
        let referee = metis_core::notary::from_hex32(referee.trim().trim_start_matches("0x"))
            .map_err(|_| fail("paste the referee's id (64 hex characters)"))?;
        let forfeit = match forfeit_to
            .map(|f| f.trim().to_string())
            .filter(|f| !f.is_empty())
        {
            Some(a) => ForfeitTo::Address(a),
            None => ForfeitTo::Lock,
        };
        let address = stake_address(core)?;
        let _ = wallet_status(core, progress.clone())?;
        progress.on_step("Proving…".into());
        let req = StakeRequest {
            per_week,
            weeks,
            referee,
            forfeit,
            grace: None,
            start,
        };
        let (id, landed) = with_engine(core, |e| e.stake_create(&address, &req))?;
        let mut g = core.lock();
        g.store
            .add_habit_stake(&metis_core::habit_stake::LocalStake {
                stake_id: id,
                habit_id: Some(habit),
                network: network.id().to_string(),
                contract: address,
                tx_hash: Some(landed.landed.tx_hash.clone()),
            })?;
        Ok(metis_core::notary::to_hex(&id))
    }

    pub(super) fn stakes(core: &MetisCore) -> Result<Vec<StakeRecord>> {
        use metis_core::stake::contract::Outcome;
        let address = stake_address(core)?;
        let (secret, local, network) = {
            let mut g = core.lock();
            let network = g.settings.notarize.network.id().to_string();
            (
                g.store.referee_secret()?,
                g.store.habit_stakes(&network)?,
                network,
            )
        };
        let _ = network;
        let me = metis_core::stake::contract::referee_id(&secret);
        let view = with_engine(core, |e| e.stake_view(&address))?;
        let g = core.lock();
        let mut out = Vec::new();
        for (id, st) in &view.ledger.stakes {
            let mine = local.iter().find(|l| l.stake_id == *id);
            let i_referee = st.referee == me;
            if mine.is_none() && !i_referee {
                continue;
            }
            let outcomes = view.ledger.outcomes.get(id);
            let weeks = (0..st.weeks)
                .map(|k| {
                    let start = chrono::DateTime::from_timestamp(
                        (st.start + u64::from(k) * 7 * 86_400) as i64,
                        0,
                    )
                    .map(|d| d.date_naive().format("%Y-%m-%d").to_string())
                    .unwrap_or_default();
                    StakeWeekRecord {
                        week: i32::from(k),
                        starts: start,
                        outcome: match outcomes.and_then(|o| o.get(&k)) {
                            Some(Outcome::Met) => "met",
                            Some(Outcome::Missed) => "missed",
                            Some(Outcome::Expired) => "expired",
                            None => "",
                        }
                        .into(),
                    }
                })
                .collect();
            out.push(StakeRecord {
                id: metis_core::notary::to_hex(id),
                habit_name: mine
                    .and_then(|l| l.habit_id)
                    .and_then(|h| g.store.habit(h))
                    .map(|h| h.name.clone()),
                per_week: notarize::format_amount(u128::from(st.per_week), 6),
                weeks,
                mine: mine.is_some(),
                i_referee,
            });
        }
        Ok(out)
    }

    pub(super) fn settle(
        core: &MetisCore,
        stake_id: &str,
        week: i32,
        met: Option<bool>,
    ) -> Result<()> {
        use metis_core::stake::program::Action;
        let address = stake_address(core)?;
        let id = metis_core::notary::from_hex32(stake_id).map_err(|_| fail("bad stake id"))?;
        let k = u8::try_from(week).map_err(|_| fail("bad week"))?;
        let action = match met {
            Some(met) => {
                let referee_secret = core.lock().store.referee_secret()?;
                Action::Settle {
                    id,
                    k,
                    met,
                    referee_secret,
                }
            }
            None => Action::Expire { id, k },
        };
        with_engine(core, |e| e.stake_call(&address, action)).map(drop)
    }

    pub(super) fn seal_week(
        core: &MetisCore,
        start: chrono::NaiveDate,
        progress: Arc<dyn MidnightProgress>,
    ) -> Result<NotarizationRecord> {
        let status = wallet_status(core, progress.clone())?;
        if let Some(why) = status.not_ready {
            return Err(fail(format!("not ready to seal: {why}")));
        }
        let config = core
            .notary
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .engine
            .as_ref()
            .map(|(c, _)| c.clone())
            .ok_or_else(|| fail("the wallet stopped"))?;
        let pending = {
            let mut g = core.lock();
            let sow = g.settings.start_week;
            let contract = config.contract_address.clone().unwrap_or_default();
            g.store
                .prepare_habit_seal(start, sow, config.network.id(), &contract)
                .map_err(crate::MetisError::from)?
        };
        let commitment = pending.commitment;
        progress.on_step("Proving…".into());
        let outcome = while_recording(core, &progress, move |e| e.notarize(&commitment))?;
        finish(core, pending.id, &outcome)
    }
}
