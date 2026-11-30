//! Habit stakes on the chain (`docs/HABITS.md` §9.4, phase H7): deploy the
//! stake contract, stake NIGHT, settle and expire weeks, read a stake back.
//! The contract and its calls are built in [`crate::stake::program`]; this
//! is the wallet side, like the notary's and the team's calls in the parent
//! module: sync, build against the contract's current state, pay the fee
//! with DUST, sign, prove in-process, submit, wait for the block.
//!
//! What's new here is NIGHT: a `stake` spends wallet NIGHT outputs worth at
//! least the stake into the contract, with the exact change back to the
//! wallet, and is signed so the signatures cover those inputs; `settle` and
//! `expire` carry the output the contract pays (FINDINGS.md §4).

use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, anyhow, bail};
use midnight_base_crypto::hash::HashOutput;
use midnight_coin_structure::coin::UserAddress;
use midnight_coin_structure::contract::ContractAddress;
use midnight_onchain_runtime::state::ContractState;
use rand::SeedableRng as _;
use rand::rngs::StdRng;

use super::{
    Config, Endpoints, Failure, Hooks, Landed, Progress, Snapshot, Timings, config_send, keys,
    night, send, tx,
};
use crate::notary::to_hex;
use crate::stake::contract::{Bytes32, DEFAULT_GRACE_SECS, Forfeit, StakeLedger, Variant, ZERO};
use crate::stake::program::{self, Action, Funding, NightFlow, StakeTerms};

/// A stake contract that landed and passed [`program::check_contract`].
#[derive(Clone, Debug)]
pub struct StakeDeployed {
    /// Hex, as the indexer writes it.
    pub address: String,
    pub landed: Landed,
}

/// A stake contract as the chain shows it now.
#[derive(Clone, Debug)]
pub struct StakeContractView {
    pub address: String,
    pub variant: Variant,
    pub ledger: StakeLedger,
    /// STAR the contract holds (`ContractState.balance`).
    pub night_balance: u128,
}

/// A stake call that landed.
#[derive(Clone, Debug)]
pub struct StakeLanded {
    pub action: Action,
    /// What the contract took in and paid out.
    pub night: NightFlow,
    /// STAR of the wallet's NIGHT outputs spent (a stake only), and the
    /// change back to the wallet: `spent - change` is the stake.
    pub spent: u128,
    pub change: u128,
    /// Whether the unshielded offer went in the guaranteed section (else
    /// the fallible one; `None`: no offer).
    pub guaranteed_offer: Option<bool>,
    pub landed: Landed,
}

/// Where a missed week's NIGHT goes, as the user picks it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ForfeitTo {
    /// A `mn_addr_…` address of the network.
    Address(String),
    /// Kept in the contract for good.
    Lock,
}

/// A new stake, as the app or the CLI asks for it. The staker is the
/// paying wallet; the id is random.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StakeRequest {
    /// STAR per week.
    pub per_week: u64,
    pub weeks: u8,
    /// [`crate::stake::contract::referee_id`] of the referee's secret.
    pub referee: Bytes32,
    pub forfeit: ForfeitTo,
    /// `None`: [`DEFAULT_GRACE_SECS`] (raised to the build's minimum).
    pub grace: Option<u32>,
    /// Start of week 0, UNIX seconds; `None`: the chain's current time.
    pub start: Option<u64>,
}

fn address_of(hex: &str) -> Result<ContractAddress> {
    Ok(ContractAddress(HashOutput(crate::notary::from_hex32(
        hex.trim().trim_start_matches("0x"),
    )?)))
}

/// The contract at `address` from the indexer, checked as one Metis trusts
/// with NIGHT: final maintenance authority, build `v`'s verifier keys.
pub fn load_contract(
    endpoints: &Endpoints,
    v: Variant,
    address: &str,
) -> Result<(ContractState<tx::Db>, StakeLedger)> {
    let indexer = endpoints.indexer()?;
    let bytes = indexer.contract_state(address)?.ok_or_else(|| {
        anyhow!(Failure::NoContract {
            address: address.to_string()
        })
    })?;
    let state = tx::decode_contract_state(&bytes)?;
    let ledger =
        program::check_contract(v, &state).with_context(|| format!("stake contract {address}"))?;
    Ok((state, ledger))
}

/// Read a stake contract back (no wallet needed).
pub fn view(endpoints: &Endpoints, v: Variant, address: &str) -> Result<StakeContractView> {
    v.check_network(&endpoints.network_id)?;
    let (state, ledger) = load_contract(endpoints, v, address)?;
    Ok(StakeContractView {
        address: address.to_string(),
        variant: v,
        ledger,
        night_balance: program::night_balance(&state),
    })
}

/// Deploy a fresh stake contract of build `v` from a synced wallet (fee in
/// DUST), with an empty maintenance authority; after the block, the indexer
/// must show a contract that passes [`program::check_contract`].
pub fn deploy_synced(
    s: &Snapshot,
    endpoints: &Endpoints,
    v: Variant,
    hooks: &mut Hooks<'_>,
) -> Result<StakeDeployed> {
    let t = Instant::now();
    let mut rng = StdRng::from_entropy();
    let ttl = s.now + s.params.global_ttl;
    let (stx, address) = program::deploy_tx(&mut rng, &endpoints.network_id, v, ttl)?;
    let address = to_hex(&address.0.0);
    (hooks.report)(Progress {
        step: None,
        line: &format!(
            "deploying a stake contract ({}) at {address}, final: no maintenance authority",
            v.name()
        ),
    });
    let timings = Timings {
        build_ms: t.elapsed().as_millis(),
        ..Timings::default()
    };
    // As for the notary's deploy: the estimate before proving is a little
    // low; pay 0.5% more.
    let landed = send(&stx, s, endpoints, &mut tx::unsigned, timings, 5, hooks)?.succeeded()?;
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        match load_contract(endpoints, v, &address) {
            Ok(_) => break,
            Err(e)
                if matches!(super::failure(&e), Some(Failure::NoContract { .. }))
                    && Instant::now() < deadline =>
            {
                std::thread::sleep(Duration::from_millis(500));
            }
            Err(e) => return Err(e),
        }
    }
    (hooks.report)(Progress {
        step: None,
        line: &format!("the indexer knows the stake contract {address}; its authority is final"),
    });
    Ok(StakeDeployed { address, landed })
}

/// Call the stake contract at `address` (build `v`) from a synced wallet.
/// `build` makes the action from the chain's current time (seconds, the
/// tip's) and the contract's current ledger. A call that takes NIGHT spends
/// the wallet's NIGHT outputs (largest first) with the exact change back,
/// and is signed; one that pays NIGHT carries the output.
pub fn call_synced(
    s: &Snapshot,
    endpoints: &Endpoints,
    v: Variant,
    address: &str,
    build: &dyn Fn(u64, &StakeLedger) -> Result<Action>,
    hooks: &mut Hooks<'_>,
) -> Result<StakeLanded> {
    let t = Instant::now();
    v.check_network(&endpoints.network_id)?;
    let (state, ledger) = load_contract(endpoints, v, address)?;
    let now = s.now.to_secs();
    let action = build(now, &ledger)?;
    let call = program::stake_call(v, &ledger, &action, now)?;
    let night_flow = call.night.clone();
    let (funding, spent) = if night_flow.into > 0 {
        let utxos = night::select(&s.night, night_flow.into)?;
        let spent: u128 = utxos.iter().map(|u| u.value).sum();
        let inputs = utxos
            .iter()
            .map(|u| u.spend(s.night_verifying.clone()))
            .collect();
        (
            Some(Funding {
                inputs,
                change_to: UserAddress::from(s.night_verifying.clone()),
            }),
            spent,
        )
    } else {
        (None, 0)
    };
    let change = spent.saturating_sub(night_flow.into);
    let mut rng = StdRng::from_entropy();
    let ttl = s.now + s.params.global_ttl;
    let stx = program::call_tx(
        &mut rng,
        &endpoints.network_id,
        &s.params,
        address_of(address)?,
        &state,
        call,
        funding,
        ttl,
    )?;
    let guaranteed_offer = match tx::offer_sections(&stx) {
        (false, false) => None,
        (g, _) => Some(g),
    };
    (hooks.report)(Progress {
        step: None,
        line: &format!(
            "stake contract {address}: {}{}{}",
            action.circuit().name(),
            if night_flow.into > 0 {
                format!(
                    ", {} STAR into the contract from {} STAR of wallet NIGHT ({} STAR change)",
                    night_flow.into, spent, change
                )
            } else {
                String::new()
            },
            night_flow
                .payouts
                .iter()
                .map(|(to, v)| format!(", pays {v} STAR to {}", to_hex(to)))
                .collect::<String>()
        ),
    });
    let timings = Timings {
        build_ms: t.elapsed().as_millis(),
        ..Timings::default()
    };
    let key = s.night_key.clone();
    let mut sign_rng = StdRng::from_entropy();
    let mut sign = |t: tx::Unproven| tx::sign(t, &key, &mut sign_rng);
    // As for team calls, the size estimate before proving comes out a few
    // percent low: pay 3% more up front.
    let landed = if spent > 0 {
        send(&stx, s, endpoints, &mut sign, timings, 30, hooks)?
    } else {
        send(&stx, s, endpoints, &mut tx::unsigned, timings, 30, hooks)?
    }
    .succeeded()?;
    Ok(StakeLanded {
        action,
        night: night_flow,
        spent,
        change,
        guaranteed_offer,
        landed,
    })
}

/// The terms of `req` for a wallet whose address is `staker`, at chain time
/// `now`, on `network_id`.
pub fn terms(
    req: &StakeRequest,
    v: Variant,
    id: Bytes32,
    staker: Bytes32,
    now: u64,
    network_id: &str,
) -> Result<StakeTerms> {
    let (forfeit, forfeit_to) = match &req.forfeit {
        ForfeitTo::Lock => (Forfeit::Lock, ZERO),
        ForfeitTo::Address(a) => (
            Forfeit::Address,
            keys::parse_address(a, network_id)
                .context("the forfeit address")?
                .0
                .0,
        ),
    };
    Ok(StakeTerms {
        id,
        staker,
        referee: req.referee,
        forfeit,
        forfeit_to,
        per_week: req.per_week,
        start: req.start.unwrap_or(now),
        weeks: req.weeks,
        grace: req
            .grace
            .unwrap_or_else(|| DEFAULT_GRACE_SECS.max(v.min_grace_secs())),
    })
}

/// A fresh random stake id.
pub fn new_stake_id() -> Result<Bytes32> {
    let mut id = ZERO;
    getrandom::fill(&mut id).map_err(|e| anyhow!("no randomness for a stake id: {e}"))?;
    Ok(id)
}

/// Stake `req` from a synced wallet: the staker is the wallet. Returns the
/// new stake's id with the landed call.
pub fn create_synced(
    s: &Snapshot,
    endpoints: &Endpoints,
    v: Variant,
    address: &str,
    req: &StakeRequest,
    hooks: &mut Hooks<'_>,
) -> Result<(Bytes32, StakeLanded)> {
    let id = new_stake_id()?;
    let staker = UserAddress::from(s.night_verifying.clone()).0.0;
    let network = endpoints.network_id.clone();
    let landed = call_synced(
        s,
        endpoints,
        v,
        address,
        &|now, _| Ok(Action::Stake(terms(req, v, id, staker, now, &network)?)),
        hooks,
    )?;
    Ok((id, landed))
}

// ----- from a dev config (the CLI) -------------------------------------------------

pub fn deploy(config: &Config, v: Variant, say: impl FnMut(&str)) -> Result<StakeDeployed> {
    v.check_network(&config.endpoints.network_id)?;
    config_send(config, say, |s, hooks| {
        deploy_synced(s, &config.endpoints, v, hooks)
    })
}

pub fn create(
    config: &Config,
    v: Variant,
    address: &str,
    req: &StakeRequest,
    say: impl FnMut(&str),
) -> Result<(Bytes32, StakeLanded)> {
    config_send(config, say, |s, hooks| {
        create_synced(s, &config.endpoints, v, address, req, hooks)
    })
}

pub fn call(
    config: &Config,
    v: Variant,
    address: &str,
    action: Action,
    say: impl FnMut(&str),
) -> Result<StakeLanded> {
    if matches!(action, Action::Stake(_)) {
        bail!("use `create` to stake: it picks the id and the staker");
    }
    config_send(config, say, |s, hooks| {
        call_synced(s, &config.endpoints, v, address, &|_, _| Ok(action), hooks)
    })
}
