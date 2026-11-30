//! The native Notarize backend (phase B1, `docs/NOTARIZE.md` §4, §12): the
//! [`Notary`](crate::notarize::Notary) interface over `src/native`. No Node,
//! no proof server: keys, DUST, proving and submission run in this process.
//!
//! - The seed comes from the seed store (the OS keyring; the development
//!   seed file on `undeployed` only), as for the sidecar. The wallet keys are
//!   derived from it once and kept; the seed itself is not.
//! - The wallet's DUST is synced from the indexer on each status check and
//!   before each notarization; after the first sync only new DUST events are
//!   read.
//! - One notarization at a time: each spends DUST the next must not reuse.
//! - Progress goes out as [`Event`]s; the transaction hash as soon as the
//!   node took it, so a crash while waiting for the block can be resumed.
//! - NIGHT is followed from the indexer too (B2): the balance, and how many
//!   outputs don't generate DUST yet. Register for DUST signs and sends the
//!   registration in-process, one transaction at a time with notarizations.

use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use crate::native::{self, Failure};
use crate::notarize::{
    Event, FundingInfo, InitInfo, NativeError, NotarizeOutcome, NotaryConfig, NotaryError, OnEvent,
    Phase, Step, Submitted, WalletStatus, faucet_url,
};
use crate::notary;
use crate::seed::{self, SeedStore};
use crate::store::NotarizationTx;

#[derive(Default)]
struct State {
    stopped: bool,
    /// A problem only the user can fix (no keyring…): nothing is tried
    /// until [`NativeNotary::retry_now`].
    failed: Option<NotaryError>,
    address: Option<String>,
}

pub struct NativeNotary {
    config: NotaryConfig,
    endpoints: native::Endpoints,
    seeds: Box<dyn SeedStore>,
    on_event: OnEvent,
    state: Mutex<State>,
    /// Shared with [`native::locked`], which takes it briefly; the file
    /// lock (across processes) is always taken before it.
    wallet: Mutex<Option<Arc<Mutex<native::Wallet>>>>,
    sending: Mutex<()>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl NativeNotary {
    pub fn for_config(config: NotaryConfig, on_event: OnEvent) -> Result<Self, NotaryError> {
        let seeds = seed::store_for(config.network.id())?;
        Ok(Self::new(config, seeds, on_event))
    }

    pub fn new(config: NotaryConfig, seeds: Box<dyn SeedStore>, on_event: OnEvent) -> Self {
        let endpoints = native::Endpoints {
            network_id: config.network.id().to_string(),
            node_url: config.endpoints.node_url.clone(),
            indexer_url: config.endpoints.indexer_url.clone(),
            indexer_ws_url: config.endpoints.indexer_ws_url.clone(),
        };
        Self {
            config,
            endpoints,
            seeds,
            on_event,
            state: Mutex::default(),
            wallet: Mutex::new(None),
            sending: Mutex::new(()),
        }
    }

    pub fn config(&self) -> &NotaryConfig {
        &self.config
    }

    pub fn phase(&self) -> Phase {
        let st = lock(&self.state);
        if st.stopped {
            Phase::Stopped
        } else if let Some(e) = &st.failed {
            Phase::Failed(e.clone())
        } else if let Some(address) = &st.address {
            Phase::Ready(InitInfo {
                network: self.config.network.id().to_string(),
                address: address.clone(),
                contract_address: self.config.contract_address.clone(),
            })
        } else {
            Phase::Idle
        }
    }

    pub fn retry_now(&self) {
        lock(&self.state).failed = None;
    }

    pub fn seed(&self) -> Result<seed::Seed, NotaryError> {
        Ok(seed::load_or_create(self.seeds.as_ref())?)
    }

    pub fn replace_seed(&self, new: &seed::Seed) -> Result<(), NotaryError> {
        self.seeds.save(new)?;
        *lock(&self.wallet) = None;
        let mut st = lock(&self.state);
        st.address = None;
        st.failed = None;
        Ok(())
    }

    fn check_running(&self) -> Result<(), NotaryError> {
        let st = lock(&self.state);
        if st.stopped {
            return Err(NotaryError::Disabled);
        }
        st.failed.clone().map_or(Ok(()), Err)
    }

    /// The wallet, made from the seed on first use. Its state is kept in
    /// the network's data dir (`native::persist`).
    fn wallet(&self) -> Result<Arc<Mutex<native::Wallet>>, NotaryError> {
        self.check_running()?;
        let mut guard = lock(&self.wallet);
        if let Some(w) = &*guard {
            return Ok(w.clone());
        }
        let seed = self.seed().inspect_err(|e| {
            if e.is_permanent() {
                lock(&self.state).failed = Some(e.clone());
            }
        })?;
        let w = native::Wallet::with_state_dir(
            seed.expose_bytes(),
            self.config.network.id(),
            &self.config.data_dir,
        )
        .map_err(native_error)?;
        drop(seed);
        lock(&self.state).address = w.address().ok();
        let w = Arc::new(Mutex::new(w));
        *guard = Some(w.clone());
        Ok(w)
    }

    fn sync(&self) -> Result<native::Snapshot, NotaryError> {
        let indexer = self.endpoints.indexer().map_err(native_error)?;
        let wallet = self.wallet()?;
        // The file lock first, then the wallet (as `native::locked`).
        let file = lock(&wallet).file().cloned();
        let _held = file
            .as_ref()
            .map(|f| f.lock())
            .transpose()
            .map_err(native_error)?;
        lock(&wallet).sync_locked(&indexer).map_err(native_error)
    }

    /// Run a transaction under the wallet's lock (see `native::locked`).
    fn send<R>(
        &self,
        what: &'static str,
        mut op: impl FnMut(&native::Snapshot, &mut native::Hooks<'_>) -> anyhow::Result<R>,
        mut on_progress: impl FnMut(&native::Progress<'_>),
    ) -> Result<R, NotaryError> {
        let indexer = self.endpoints.indexer().map_err(native_error)?;
        let wallet = self.wallet()?;
        native::locked(&wallet, &indexer, |s, on_submit| {
            let mut report = |p: native::Progress<'_>| {
                log::info!("{what}: {}", p.line);
                on_progress(&p);
            };
            op(
                s,
                &mut native::Hooks {
                    report: &mut report,
                    on_submit,
                },
            )
        })
        .map_err(native_error)
    }

    /// The address, NIGHT and DUST, synced with the chain. No proof server
    /// is involved.
    pub fn status(&self) -> Result<WalletStatus, NotaryError> {
        let s = self.sync()?;
        Ok(WalletStatus {
            network: self.config.network.id().to_string(),
            address: s.address.clone(),
            contract_address: self.config.contract_address.clone(),
            synced: true,
            proof_server: None,
            night: Some(s.night.balance()),
            dust: s.dust_balance(),
            unregistered_night_utxos: s.night.unregistered().count() as u64,
        })
    }

    pub fn funding_info(&self) -> Result<FundingInfo, NotaryError> {
        let wallet = self.wallet()?;
        let address = lock(&wallet).address().map_err(native_error)?;
        Ok(FundingInfo {
            address,
            faucet_url: faucet_url(self.config.network).map(str::to_string),
        })
    }

    /// Register the wallet's unregistered NIGHT for DUST and wait for the
    /// block. Returns how many NIGHT outputs; 0 when all generate DUST
    /// already (nothing is sent then).
    pub fn register_dust(&self) -> Result<u64, NotaryError> {
        // A registration may spend DUST too: one transaction at a time.
        let _one_at_a_time = lock(&self.sending);
        self.send(
            "register for DUST",
            |s, hooks| match native::register_synced(s, &self.endpoints, hooks) {
                Ok(r) => Ok(r.utxos as u64),
                Err(e)
                    if matches!(native::failure(&e), Some(Failure::AlreadyRegistered { .. })) =>
                {
                    Ok(0)
                }
                Err(e) => Err(e),
            },
            |_| {},
        )
    }

    /// Deploy a notary contract (immutable, the compiled-in circuit) and
    /// wait until the indexer knows it. Returns its address.
    pub fn deploy(&self) -> Result<String, NotaryError> {
        let _one_at_a_time = lock(&self.sending);
        self.send(
            "deploy",
            |s, hooks| native::deploy_synced(s, &self.endpoints, hooks).map(|d| d.address),
            |_| {},
        )
    }

    /// Deploy a team contract in stages, one transaction (and one sync) at
    /// a time, until it is final. Returns its address.
    /// `resume`: the address of a staged deploy that stopped halfway.
    /// `on_address` learns the address as soon as the first stage landed,
    /// so an interrupted deploy can be resumed.
    pub fn team_deploy(
        &self,
        genesis: &crate::team::program::TeamGenesis,
        resume: Option<&str>,
        on_address: &(dyn Fn(&str) + Sync),
    ) -> Result<String, NotaryError> {
        let _one_at_a_time = lock(&self.sending);
        native::team_deploy_stages(
            resume.map(String::from),
            |at| {
                if let Some(a) = at {
                    on_address(a);
                }
                self.send(
                    "team deploy",
                    |s, hooks| native::team_deploy_synced(s, &self.endpoints, genesis, at, hooks),
                    |_| {},
                )
            },
            || {
                native_error(anyhow::anyhow!(
                    "the team deploy took more than {} transactions",
                    native::MAX_TEAM_DEPLOY_STAGES
                ))
            },
        )
        .map(|d| {
            let txs: Vec<&str> = d.stages.iter().map(|l| l.tx_hash.as_str()).collect();
            log::info!(
                "team deploy: {} is final after {} transaction(s): {}",
                d.address,
                txs.len(),
                txs.join(", ")
            );
            d.address
        })
    }

    /// Call a team contract and wait for its block. Returns the tx hash,
    /// block height and block time (ms).
    pub fn team_call(
        &self,
        address: [u8; 32],
        build: &dyn Fn(
            u64,
            &crate::team::contract::TeamState,
        ) -> anyhow::Result<crate::team::program::Action>,
    ) -> Result<(String, i64, i64), NotaryError> {
        let _one_at_a_time = lock(&self.sending);
        self.send(
            "team call",
            |s, hooks| {
                native::team_call_synced(s, &self.endpoints, address, build, hooks)
                    .map(|l| (l.tx_hash, l.block_height, l.block_time_ms))
            },
            |_| {},
        )
    }

    // ----- habit stakes (docs/HABITS.md §9.4) -----------------------------

    /// Deploy a stake contract (7-day weeks) with a final authority.
    pub fn stake_deploy(&self) -> Result<String, NotaryError> {
        let _one_at_a_time = lock(&self.sending);
        let v = crate::stake::contract::Variant::Production;
        self.send(
            "stake deploy",
            |s, hooks| {
                native::stake::deploy_synced(s, &self.endpoints, v, hooks).map(|d| d.address)
            },
            |_| {},
        )
    }

    /// Stake from the Notarize wallet. Returns the stake id and its call.
    pub fn stake_create(
        &self,
        address: &str,
        req: &native::stake::StakeRequest,
    ) -> Result<([u8; 32], native::stake::StakeLanded), NotaryError> {
        let _one_at_a_time = lock(&self.sending);
        let v = crate::stake::contract::Variant::Production;
        self.send(
            "stake",
            |s, hooks| native::stake::create_synced(s, &self.endpoints, v, address, req, hooks),
            |_| {},
        )
    }

    /// Settle or expire a week of a stake.
    pub fn stake_call(
        &self,
        address: &str,
        action: crate::stake::program::Action,
    ) -> Result<native::stake::StakeLanded, NotaryError> {
        let _one_at_a_time = lock(&self.sending);
        let v = crate::stake::contract::Variant::Production;
        self.send(
            "stake call",
            |s, hooks| {
                native::stake::call_synced(
                    s,
                    &self.endpoints,
                    v,
                    address,
                    &|_, _| Ok(action),
                    hooks,
                )
            },
            |_| {},
        )
    }

    /// Read a stake contract (no wallet involved).
    pub fn stake_view(
        &self,
        address: &str,
    ) -> Result<native::stake::StakeContractView, NotaryError> {
        native::stake::view(
            &self.endpoints,
            crate::stake::contract::Variant::Production,
            address,
        )
        .map_err(native_error)
    }

    /// Pay for a team member's sealed, unpaid call and wait for its block.
    pub fn team_sponsor(
        &self,
        member_tx: &[u8],
        contract: [u8; 32],
        entry_points: &[&str],
    ) -> Result<String, NotaryError> {
        let _one_at_a_time = lock(&self.sending);
        let allowed = native::sponsor::Allowed {
            contract,
            entry_points,
        };
        self.send(
            "team sponsor",
            |s, hooks| {
                native::sponsor::sponsor(s, &self.endpoints, member_tx, &allowed, hooks)
                    .map(|l| l.tx_hash)
            },
            |_| {},
        )
    }

    pub fn notarize(&self, commitment: &[u8; 32]) -> Result<NotarizeOutcome, NotaryError> {
        let _one_at_a_time = lock(&self.sending);
        let contract = self.config.contract_address.as_deref().ok_or_else(|| {
            NotaryError::Native(NativeError::NoContract(
                "no notary contract address is set".into(),
            ))
        })?;
        let contract = notary::from_hex32(contract).map_err(|_| {
            NotaryError::Config(format!(
                "The notary contract address must be 32 bytes of hex: {contract}"
            ))
        })?;
        let commitment = *commitment;
        let emit = |step| (self.on_event)(Event::Progress { commitment, step });
        emit(Step::Syncing);
        let started = Instant::now();
        let outcome = self.send(
            "notarize",
            |s, hooks| {
                let sync_ms = started.elapsed().as_millis();
                native::notarize_synced(s, &self.endpoints, contract, commitment, sync_ms, hooks)
            },
            |p| match &p.step {
                Some(native::Step::Proving) => emit(Step::Proving),
                Some(native::Step::Submitted { tx_hash }) => {
                    (self.on_event)(Event::Submitted(Submitted {
                        commitment,
                        tx_hash: tx_hash.clone(),
                    }));
                    emit(Step::Submitted);
                }
                Some(native::Step::Included) => emit(Step::Included),
                None => {}
            },
        )?;
        Ok(match outcome {
            native::Outcome::Included {
                tx_hash,
                block_height,
                block_time_ms,
                ..
            } => NotarizeOutcome::Recorded(NotarizationTx {
                tx_hash: Some(tx_hash),
                block_height: Some(block_height),
                block_time_ms: Some(block_time_ms),
            }),
            native::Outcome::AlreadyNotarized => NotarizeOutcome::AlreadyNotarized,
            // The notarization exists: the other transaction made it. Ours
            // failed (its fee, if it landed, is logged by `notarize_synced`).
            native::Outcome::LostRace {
                winner_tx,
                block_height,
                block_time_ms,
                ours,
                our_fee_reported,
            } => {
                log::warn!(
                    "notarize: the same commitment landed first in {winner_tx}; ours {} (fee {})",
                    ours.as_deref().unwrap_or("was refused by the node"),
                    our_fee_reported.as_deref().unwrap_or("none")
                );
                NotarizeOutcome::Recorded(NotarizationTx {
                    tx_hash: Some(winner_tx),
                    block_height: Some(block_height),
                    block_time_ms: Some(block_time_ms),
                })
            }
        })
    }

    /// Later calls answer [`NotaryError::Disabled`]. Work in progress
    /// finishes on its thread (a submitted transaction is still recorded).
    pub fn shutdown(&self, _grace: Duration) {
        lock(&self.state).stopped = true;
    }
}

/// A native error as one the user can act on.
fn native_error(e: anyhow::Error) -> NotaryError {
    NotaryError::Native(match native::failure(&e) {
        Some(Failure::NoDust { need, balance }) => NativeError::NoDust { need, balance },
        Some(f @ Failure::NoContract { .. }) => NativeError::NoContract(f.to_string()),
        Some(f @ (Failure::NotANotary | Failure::WrongVerifierKey)) => {
            NativeError::WrongContract(f.to_string())
        }
        Some(Failure::Network(why)) => NativeError::Network(why),
        Some(Failure::Params(why)) => NativeError::Params(why),
        Some(Failure::Rejected(why)) => NativeError::Rejected(why),
        Some(Failure::TxFailed(why)) => NativeError::TxFailed(why),
        Some(Failure::NoNight) => NativeError::NoNight,
        Some(Failure::DustNotYet {
            need,
            available,
            wait_secs,
        }) => NativeError::DustNotYet {
            need,
            available,
            wait_secs,
        },
        Some(Failure::NightTooSmall { need, cap }) => NativeError::NightTooSmall { need, cap },
        Some(f @ (Failure::AlreadyRegistered { .. } | Failure::NotEnoughNight { .. })) => {
            NativeError::Other(f.to_string())
        }
        Some(Failure::NodeChanged(why)) => NativeError::NodeChanged(why),
        Some(Failure::DustHistory(why)) => NativeError::Other(why),
        None => NativeError::Other(format!("{e:#}")),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::notarize::{Backend, Endpoints};
    use crate::seed::{MemorySeedStore, Seed};
    use crate::settings::MidnightNetwork;
    use std::sync::Arc;

    /// Nothing listens there.
    const CLOSED: &str = "http://127.0.0.1:9/api/v4/graphql";

    fn config(contract: Option<&str>) -> NotaryConfig {
        NotaryConfig {
            network: MidnightNetwork::Undeployed,
            endpoints: Endpoints {
                node_url: "ws://127.0.0.1:9".into(),
                indexer_url: CLOSED.into(),
                indexer_ws_url: None,
                proof_server_url: "http://127.0.0.1:9".into(),
            },
            contract_address: contract.map(str::to_string),
            data_dir: std::env::temp_dir(),
            backend: Backend::Native,
        }
    }

    fn notary(
        seeds: MemorySeedStore,
        contract: Option<&str>,
    ) -> (NativeNotary, Arc<Mutex<Vec<Event>>>) {
        let events = Arc::new(Mutex::new(vec![]));
        let sink = events.clone();
        let n = NativeNotary::new(
            config(contract),
            Box::new(seeds),
            Arc::new(move |e| lock(&sink).push(e)),
        );
        (n, events)
    }

    #[test]
    fn no_keyring_is_permanent() {
        let (n, _) = notary(MemorySeedStore::missing(), None);
        assert_eq!(n.phase(), Phase::Idle);
        let err = n.status().unwrap_err();
        assert_eq!(err.code(), "NO_KEYRING");
        assert!(matches!(n.phase(), Phase::Failed(_)));
        assert_eq!(n.funding_info().unwrap_err().code(), "NO_KEYRING");
        n.retry_now();
        assert_eq!(n.phase(), Phase::Idle);
    }

    #[test]
    fn network_down_is_reported_and_the_address_is_known() {
        let seeds = MemorySeedStore::default();
        seeds.save(&Seed::from_bytes([3; 32])).unwrap();
        let (n, _) = notary(seeds, None);
        let err = n.status().unwrap_err();
        assert_eq!(err.code(), "NETWORK", "{err}");
        assert!(
            err.to_string()
                .starts_with("Can't reach the Midnight network"),
            "{err}"
        );
        assert!(!err.is_permanent());
        // The keys were derived: the address is there without the network.
        let Phase::Ready(info) = n.phase() else {
            panic!("not ready: {:?}", n.phase())
        };
        assert!(info.address.starts_with("mn_addr_undeployed1"));
        let funding = n.funding_info().unwrap();
        assert_eq!(funding.address, info.address);
        assert_eq!(funding.faucet_url, None);
    }

    #[test]
    fn refusals_before_any_network_call() {
        let seeds = MemorySeedStore::default();
        seeds.save(&Seed::from_bytes([3; 32])).unwrap();
        let (n, events) = notary(seeds, None);
        assert_eq!(n.notarize(&[1; 32]).unwrap_err().code(), "NO_CONTRACT");
        // Registering needs the chain: down here, so NETWORK, and no
        // notarization event.
        assert_eq!(n.register_dust().unwrap_err().code(), "NETWORK");
        assert!(lock(&events).is_empty());
        n.shutdown(Duration::ZERO);
        assert_eq!(n.phase(), Phase::Stopped);
        assert_eq!(n.status().unwrap_err().code(), "DISABLED");
    }

    #[test]
    fn notarize_reports_syncing_first() {
        let seeds = MemorySeedStore::default();
        seeds.save(&Seed::from_bytes([3; 32])).unwrap();
        let (n, events) = notary(seeds, Some(&"ab".repeat(32)));
        assert_eq!(n.notarize(&[1; 32]).unwrap_err().code(), "NETWORK");
        assert_eq!(
            lock(&events).first(),
            Some(&Event::Progress {
                commitment: [1; 32],
                step: Step::Syncing
            })
        );
    }

    #[test]
    fn failures_map_to_codes() {
        let code = |f: Failure| native_error(anyhow::anyhow!(f)).code().to_string();
        assert_eq!(
            code(Failure::NoDust {
                need: 1,
                balance: 0
            }),
            "NO_DUST"
        );
        assert_eq!(
            code(Failure::NoContract {
                address: "ab".into()
            }),
            "NO_CONTRACT"
        );
        assert_eq!(code(Failure::NotANotary), "WRONG_CONTRACT");
        assert_eq!(code(Failure::WrongVerifierKey), "WRONG_CONTRACT");
        assert_eq!(code(Failure::Params("x".into())), "PARAMS");
        assert_eq!(code(Failure::Rejected("x".into())), "TX_REJECTED");
        assert_eq!(code(Failure::NoNight), "NO_FUNDS");
        assert_eq!(
            code(Failure::DustNotYet {
                need: 2,
                available: 1,
                wait_secs: 30
            }),
            "DUST_NOT_YET"
        );
        assert_eq!(
            code(Failure::NightTooSmall { need: 2, cap: 1 }),
            "NIGHT_TOO_SMALL"
        );
        assert_eq!(native_error(anyhow::anyhow!("odd")).code(), "NATIVE");
    }
}
