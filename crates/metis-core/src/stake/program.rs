//! Calls of the habit stake contract (`midnight/stake/habit_stake.compact`),
//! built in Rust like the team's (`crate::team::program`): for each circuit
//! the Impact program op for op as the Compact 0.36.1 compiler emits it
//! (`midnight/stake/managed/habit_stake/contract/index.js`, `_stake_0`,
//! `_settle_0`, `_expire_0` and the standard library's
//! `_receiveUnshielded_0` / `_sendUnshielded_0`), its inputs and the witness
//! result, plus the deploy.
//!
//! Unlike the notary's and the team's, these calls move NIGHT: `stake`
//! takes `per_week × weeks` from the caller's unshielded inputs, `settle`
//! and `expire` pay `per_week` to a user address. A call therefore says
//! which NIGHT the transaction must carry ([`NightFlow`]), and [`call_tx`]
//! adds the matching unshielded offer (FINDINGS.md §4).
//!
//! The builder first checks every `assert` the circuit would run and fails
//! with the contract's message instead of building a call that can't be
//! proven. The drift tests check each program against the compiled circuit
//! and against the JavaScript the compiler emitted
//! (`src/stake/fixtures/stake_steps.json`, from `midnight/stake/test/fixtures.mjs`).

use anyhow::{Result, anyhow, bail, ensure};
use midnight_base_crypto::fab::AlignedValue;
use midnight_base_crypto::time::Timestamp;
use midnight_coin_structure::coin::{NIGHT, TokenType, UserAddress};
use midnight_coin_structure::contract::ContractAddress;
use midnight_ledger_v9::structure::{LedgerParameters, UtxoSpend};
use midnight_onchain_runtime::ops::{Key, Op};
use midnight_onchain_runtime::result_mode::ResultModeVerify;
use midnight_onchain_runtime::state::{
    AlignedValueChecked, ContractMaintenanceAuthority, ContractOperation, ContractState,
    EntryPointBuf, StateValue,
};
use midnight_storage::arena::Sp;
use rand::rngs::StdRng;

use super::contract::{
    Bytes32, Circuit, Db, Forfeit, MAX_GRACE_SECS, MAX_LEAD_SECS, MAX_START, MAX_WEEKS, Outcome,
    SettleMode, Stake, StakeLedger, Variant, ZERO, field, referee_id, stake_value,
};
use crate::native::tx::{self, CallSpec, OperationMismatch, Stx};

pub type Program = Vec<Op<ResultModeVerify, Db>>;

// ----- what a call does ------------------------------------------------------------

/// A new stake's terms (the `stake` circuit's arguments). The mode is
/// always referee: the contract refuses self-settle until H6.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StakeTerms {
    /// Random, chosen by the client; must not be in use.
    pub id: Bytes32,
    /// The staker's `UserAddress` (refunds of met weeks).
    pub staker: Bytes32,
    /// [`referee_id`] of the referee's secret.
    pub referee: Bytes32,
    pub forfeit: Forfeit,
    /// Zero in lock mode.
    pub forfeit_to: Bytes32,
    pub per_week: u64,
    pub start: u64,
    pub weeks: u8,
    pub grace: u32,
}

impl StakeTerms {
    pub fn as_stake(&self) -> Stake {
        Stake {
            staker: self.staker,
            referee: self.referee,
            mode: SettleMode::Referee,
            forfeit: self.forfeit,
            forfeit_to: self.forfeit_to,
            per_week: self.per_week,
            start: self.start,
            weeks: self.weeks,
            grace: self.grace,
        }
    }
}

/// One call of the contract.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Stake(StakeTerms),
    /// The referee (who knows `referee_secret`) settles week `k`.
    Settle {
        id: Bytes32,
        k: u8,
        met: bool,
        referee_secret: Bytes32,
    },
    /// Anyone pays week `k` out once its grace period is over.
    Expire {
        id: Bytes32,
        k: u8,
    },
}

impl Action {
    pub fn circuit(&self) -> Circuit {
        match self {
            Action::Stake(_) => Circuit::Stake,
            Action::Settle { .. } => Circuit::Settle,
            Action::Expire { .. } => Circuit::Expire,
        }
    }
}

/// The NIGHT a call moves, which the transaction's unshielded offer must
/// match: what the contract takes in from the caller (`stake`), and the
/// outputs it pays (claimed spends: one per payout, to a user address).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NightFlow {
    /// STAR the contract receives (`receiveUnshielded`).
    pub into: u128,
    /// (user address, STAR) the contract pays (`sendUnshielded`).
    pub payouts: Vec<(Bytes32, u128)>,
}

/// A call ready to go into a transaction: what the compiled circuit's proof
/// data would be, and the NIGHT the transaction must move.
#[derive(Clone, Debug)]
pub struct StakeCall {
    pub variant: Variant,
    pub circuit: Circuit,
    pub program: Program,
    pub input: AlignedValue,
    pub output: AlignedValue,
    pub private_outputs: Vec<AlignedValue>,
    /// Block time the program's time comparisons assume.
    pub block_time: u64,
    pub night: NightFlow,
}

// ----- values ----------------------------------------------------------------------

fn checked(value: AlignedValue) -> Result<AlignedValueChecked> {
    AlignedValueChecked::try_from(value).map_err(|e| anyhow!("aligned value: {e:?}"))
}

fn cell(value: AlignedValue) -> Result<StateValue<Db, AlignedValueChecked>> {
    Ok(StateValue::Cell(Sp::new(checked(value)?)))
}

fn b32(x: &Bytes32) -> AlignedValue {
    AlignedValue::from(*x)
}

/// `nativeToken()`: the all-zero unshielded token type, NIGHT.
const NATIVE_TOKEN: Bytes32 = ZERO;

/// `left<Bytes<32>, Bytes<32>>(color)` (`_left_0`): is_left, left, right.
fn either_left_color(color: &Bytes32) -> AlignedValue {
    AlignedValue::concat(&[AlignedValue::from(true), b32(color), b32(&ZERO)])
}

/// `right<ContractAddress, UserAddress>(user)` (`_right_0`).
fn either_right_user(user: &Bytes32) -> AlignedValue {
    AlignedValue::concat(&[AlignedValue::from(false), b32(&ZERO), b32(user)])
}

// ----- program fragments -----------------------------------------------------------

/// A ledger path step: a field index (`Uint<8>`) or a map key (`Bytes<32>`).
#[derive(Clone, Copy)]
enum K {
    F(u8),
    B(Bytes32),
}

/// Kernel effect fields the standard library writes (`Effects`, in the
/// order of onchain-runtime's `context.rs`).
mod effect {
    pub const UNSHIELDED_INPUTS: u8 = 6;
    pub const UNSHIELDED_OUTPUTS: u8 = 7;
    pub const CLAIMED_UNSHIELDED_SPENDS: u8 = 8;
}

fn key(k: K) -> Result<Key> {
    Ok(Key::Value(checked(match k {
        K::F(n) => AlignedValue::from(n),
        K::B(b) => b32(&b),
    })?))
}

/// Ops appended in the order the compiled circuit runs its queries.
#[derive(Default)]
struct Builder {
    ops: Program,
}

impl Builder {
    fn idx(&mut self, cached: bool, push_path: bool, path: &[K]) -> Result<()> {
        let path: Vec<Key> = path.iter().map(|k| key(*k)).collect::<Result<_>>()?;
        self.ops.push(Op::Idx {
            cached,
            push_path,
            path: path.into(),
        });
        Ok(())
    }

    fn push(&mut self, storage: bool, value: StateValue<Db, AlignedValueChecked>) {
        self.ops.push(Op::Push { storage, value });
    }

    /// `container.member(key)` answering `result`: `dup 0; idx path; push
    /// key; member; popeq`.
    fn member(&mut self, path: &[K], key: AlignedValue, result: bool) -> Result<()> {
        self.ops.push(Op::Dup { n: 0 });
        self.idx(false, false, path)?;
        self.push(false, cell(key)?);
        self.ops.push(Op::Member);
        self.ops.push(Op::Popeq {
            cached: true,
            result: AlignedValue::from(result),
        });
        Ok(())
    }

    /// `map.lookup(key)` answering `result`: `dup 0; idx map; idx key; popeq`.
    fn lookup(&mut self, map: &[K], key: Bytes32, result: AlignedValue) -> Result<()> {
        self.ops.push(Op::Dup { n: 0 });
        self.idx(false, false, map)?;
        self.idx(false, false, &[K::B(key)])?;
        self.ops.push(Op::Popeq {
            cached: false,
            result,
        });
        Ok(())
    }

    /// `container[key] = value`, the container at `path`.
    fn insert(
        &mut self,
        path: &[K],
        key: AlignedValue,
        value: StateValue<Db, AlignedValueChecked>,
    ) -> Result<()> {
        self.idx(false, true, path)?;
        self.push(false, cell(key)?);
        self.push(true, value);
        self.ops.push(Op::Ins {
            cached: false,
            n: 1,
        });
        let n = u8::try_from(path.len()).map_err(|_| anyhow!("ledger path too long"))?;
        self.ops.push(Op::Ins { cached: true, n });
        Ok(())
    }

    /// `blockTimeLt(t)` answering `result` (`blockTimeGte` is its negation).
    fn block_time_lt(&mut self, t: u64, result: bool) -> Result<()> {
        self.ops.push(Op::Dup { n: 2 });
        self.idx(true, false, &[K::F(2)])?;
        self.push(false, cell(AlignedValue::from(t))?);
        self.ops.push(Op::Lt);
        self.ops.push(Op::Popeq {
            cached: true,
            result: AlignedValue::from(result),
        });
        Ok(())
    }

    /// Add `amount` under `key` in the kernel's effect map `field`, as each
    /// of `receiveUnshielded` / `sendUnshielded`'s queries does.
    fn add_effect(&mut self, field: u8, key: AlignedValue, amount: u128) -> Result<()> {
        self.ops.push(Op::Swap { n: 0 });
        self.idx(true, true, &[K::F(field)])?;
        self.push(false, cell(key)?);
        self.ops.push(Op::Dup { n: 1 });
        self.ops.push(Op::Dup { n: 1 });
        self.ops.push(Op::Member);
        self.push(false, cell(AlignedValue::from(amount))?);
        self.ops.push(Op::Swap { n: 0 });
        self.ops.push(Op::Neg);
        self.ops.push(Op::Branch { skip: 4 });
        self.ops.push(Op::Dup { n: 2 });
        self.ops.push(Op::Dup { n: 2 });
        self.ops.push(Op::Idx {
            cached: true,
            push_path: false,
            path: vec![Key::Stack].into(),
        });
        self.ops.push(Op::Add);
        self.ops.push(Op::Ins { cached: true, n: 2 });
        self.ops.push(Op::Swap { n: 0 });
        Ok(())
    }

    /// `receiveUnshielded(nativeToken(), amount)`.
    fn receive_night(&mut self, amount: u128) -> Result<()> {
        self.add_effect(
            effect::UNSHIELDED_INPUTS,
            either_left_color(&NATIVE_TOKEN),
            amount,
        )
    }

    /// `sendUnshielded(nativeToken(), amount, right(user))`. The third query
    /// (a send to this contract itself) only runs for contract recipients.
    fn send_night(&mut self, amount: u128, user: &Bytes32) -> Result<()> {
        self.add_effect(
            effect::UNSHIELDED_OUTPUTS,
            either_left_color(&NATIVE_TOKEN),
            amount,
        )?;
        self.add_effect(
            effect::CLAIMED_UNSHIELDED_SPENDS,
            AlignedValue::concat(&[either_left_color(&NATIVE_TOKEN), either_right_user(user)]),
            amount,
        )
    }
}

// ----- the circuits ----------------------------------------------------------------

/// The contract's `assert(cond, message)`.
fn require(cond: bool, message: &str) -> Result<()> {
    ensure!(cond, "the stake contract would refuse this call: {message}");
    Ok(())
}

struct Run<'a> {
    v: Variant,
    st: &'a StakeLedger,
    b: Builder,
    block_time: u64,
    night: NightFlow,
}

impl Run<'_> {
    /// `blockTimeGte(t)`, required to hold.
    fn require_gte(&mut self, t: u64, message: &str) -> Result<()> {
        let gte = self.block_time >= t;
        self.b.block_time_lt(t, !gte)?;
        if !gte {
            bail!(
                "the stake contract would refuse this call: {message} (in {} s)",
                t - self.block_time
            );
        }
        Ok(())
    }

    /// `blockTimeLt(t)`, required to hold.
    fn require_lt(&mut self, t: u64, message: &str) -> Result<()> {
        let lt = self.block_time < t;
        self.b.block_time_lt(t, lt)?;
        require(lt, message)
    }

    /// `open_week(id, k)`: the stake, which must exist and not have paid week k.
    fn open_week(&mut self, id: &Bytes32, k: u8) -> Result<Stake> {
        let stake = self.st.stake(id).copied();
        self.b
            .member(&[K::F(field::STAKES)], b32(id), stake.is_some())?;
        let s = stake
            .ok_or_else(|| anyhow!("the stake contract would refuse this call: no such stake"))?;
        self.b
            .lookup(&[K::F(field::STAKES)], *id, stake_value(&s))?;
        require(k < s.weeks, "no such week")?;
        let paid = self.st.outcome(id, k).is_some();
        self.b.member(
            &[K::F(field::OUTCOMES), K::B(*id)],
            AlignedValue::from(k),
            paid,
        )?;
        require(!paid, "week already settled")?;
        Ok(s)
    }

    /// `pay_week(id, s, k, met, outcome)`.
    fn pay_week(
        &mut self,
        id: &Bytes32,
        s: &Stake,
        k: u8,
        met: bool,
        outcome: Outcome,
    ) -> Result<()> {
        self.b.insert(
            &[K::F(field::OUTCOMES), K::B(*id)],
            AlignedValue::from(k),
            cell(AlignedValue::from(outcome as u8))?,
        )?;
        if let Some(to) = s.payee(met) {
            let amount = u128::from(s.per_week);
            self.b.send_night(amount, &to)?;
            self.night.payouts.push((to, amount));
        }
        Ok(())
    }
}

/// Build `action` on a stake contract of build `v` whose ledger is `st`, for
/// a block at `block_time` (UNIX seconds). Fails with the contract's own
/// message if the circuit would refuse it.
pub fn stake_call(
    v: Variant,
    st: &StakeLedger,
    action: &Action,
    block_time: u64,
) -> Result<StakeCall> {
    let mut r = Run {
        v,
        st,
        b: Builder::default(),
        block_time,
        night: NightFlow::default(),
    };
    let mut private = Vec::new();
    let input = match action {
        Action::Stake(t) => {
            let s = t.as_stake();
            require(t.id != ZERO, "zero stake id")?;
            let taken = st.stake(&t.id).is_some();
            r.b.member(&[K::F(field::STAKES)], b32(&t.id), taken)?;
            require(!taken, "stake id taken")?;
            require(s.referee != ZERO, "zero referee")?;
            require(s.staker != ZERO, "zero staker address")?;
            require(
                s.forfeit == Forfeit::Lock || s.forfeit_to != ZERO,
                "zero forfeit address",
            )?;
            require(
                s.forfeit == Forfeit::Address || s.forfeit_to == ZERO,
                "forfeit address given with lock",
            )?;
            require(s.per_week > 0, "zero amount")?;
            require((1..=MAX_WEEKS).contains(&s.weeks), "weeks must be 1..52")?;
            require(
                (r.v.min_grace_secs()..=MAX_GRACE_SECS).contains(&s.grace),
                "grace out of range",
            )?;
            require(
                (MAX_LEAD_SECS..=MAX_START).contains(&s.start),
                "start out of range",
            )?;
            r.require_gte(s.start - MAX_LEAD_SECS, "start too far ahead")?;
            let end = s.week_end(r.v, 0)?;
            r.require_lt(end, "first week already over")?;
            r.b.insert(&[K::F(field::STAKES)], b32(&t.id), cell(stake_value(&s))?)?;
            r.b.insert(
                &[K::F(field::OUTCOMES)],
                b32(&t.id),
                StateValue::Map(midnight_storage::storage::HashMap::new()),
            )?;
            r.b.receive_night(s.total())?;
            r.night.into = s.total();
            AlignedValue::concat(&[
                b32(&t.id),
                b32(&s.staker),
                b32(&s.referee),
                AlignedValue::from(s.mode as u8),
                AlignedValue::from(s.forfeit as u8),
                b32(&s.forfeit_to),
                AlignedValue::from(s.per_week),
                AlignedValue::from(s.start),
                AlignedValue::from(s.weeks),
                AlignedValue::from(s.grace),
            ])
        }
        Action::Settle {
            id,
            k,
            met,
            referee_secret,
        } => {
            let s = r.open_week(id, *k)?;
            require(s.mode == SettleMode::Referee, "not a referee stake")?;
            private.push(b32(referee_secret));
            require(referee_id(referee_secret) == s.referee, "not the referee")?;
            let end = s.week_end(r.v, *k)?;
            r.require_gte(end, "week not over")?;
            let grace_end = s.grace_end(r.v, *k)?;
            r.require_lt(grace_end, "grace period over")?;
            let outcome = if *met { Outcome::Met } else { Outcome::Missed };
            r.pay_week(id, &s, *k, *met, outcome)?;
            AlignedValue::concat(&[b32(id), AlignedValue::from(*k), AlignedValue::from(*met)])
        }
        Action::Expire { id, k } => {
            let s = r.open_week(id, *k)?;
            let grace_end = s.grace_end(r.v, *k)?;
            r.require_gte(grace_end, "grace period not over")?;
            r.pay_week(id, &s, *k, s.mode == SettleMode::Referee, Outcome::Expired)?;
            AlignedValue::concat(&[b32(id), AlignedValue::from(*k)])
        }
    };
    Ok(StakeCall {
        variant: v,
        circuit: action.circuit(),
        program: r.b.ops,
        input,
        output: AlignedValue::from(()),
        private_outputs: private,
        block_time,
        night: r.night,
    })
}

// ----- deploy ----------------------------------------------------------------------

/// The ledger as the compiled constructor leaves it (`index.js`,
/// `initialState`): two empty maps.
pub fn stake_initial_state() -> StateValue<Db> {
    StateValue::Array(
        vec![
            StateValue::Map(midnight_storage::storage::HashMap::new()),
            StateValue::Map(midnight_storage::storage::HashMap::new()),
        ]
        .into(),
    )
}

fn entry_point(c: Circuit) -> EntryPointBuf {
    EntryPointBuf(c.name().as_bytes().to_vec())
}

/// The operation of `c` exactly as Metis deploys it: the compiled ZKIR v3
/// verifier key, no older key, no IR.
fn compiled(v: Variant, c: Circuit) -> Result<ContractOperation> {
    Ok(ContractOperation::new(Some(c.verifier_key(v)?), None))
}

/// The stake contract of build `v` as Metis deploys it: the initial ledger,
/// the three operations with their compiled-in verifier keys, and an empty
/// maintenance authority (no committee, threshold 1). Nobody can ever change
/// its circuits, which is what keeps every stake's NIGHT safe (and lock-mode
/// NIGHT locked): FINDINGS.md §5.
pub fn stake_contract(v: Variant) -> Result<ContractState<Db>> {
    let mut operations = midnight_storage::storage::HashMap::new();
    for c in Circuit::ALL {
        operations = operations.insert(entry_point(c), compiled(v, c)?);
    }
    Ok(ContractState::new(
        stake_initial_state(),
        operations,
        ContractMaintenanceAuthority::new(),
    ))
}

/// A deploy of a fresh stake contract of build `v` (random nonce), alone in
/// its intent, fees unpaid, and its address.
pub fn deploy_tx(
    rng: &mut StdRng,
    network_id: &str,
    v: Variant,
    ttl: Timestamp,
) -> Result<(Stx, ContractAddress)> {
    v.check_network(network_id)?;
    Ok(tx::deploy_contract(
        rng,
        network_id,
        stake_contract(v)?,
        ttl,
    ))
}

/// Whether an authority can never sign an update: no committee, and at
/// least one signature needed (a threshold of 0 would let anyone update).
pub fn authority_is_final(auth: &ContractMaintenanceAuthority) -> bool {
    auth.committee.is_empty() && auth.threshold >= 1
}

/// Check a deployed contract before trusting it with NIGHT (FINDINGS.md §5,
/// the High deployment item): its maintenance authority must be final, it
/// must have exactly the three entry points, each with the verifier key of
/// build `v` compiled into Metis, and its ledger must decode. Returns the
/// ledger.
pub fn check_contract(v: Variant, state: &ContractState<Db>) -> Result<StakeLedger> {
    ensure!(
        authority_is_final(&state.maintenance_authority),
        "this stake contract's maintenance authority isn't empty: its circuits could be \
         replaced and every stake drained; Metis won't use it"
    );
    for (ep, _) in state
        .operations
        .iter()
        .map(|kv| (kv.0.clone(), kv.1.clone()))
    {
        let name = String::from_utf8_lossy(&ep.0).into_owned();
        ensure!(
            Circuit::from_name(&name).is_some(),
            "the contract has a `{name}` entry point: not a Metis stake contract"
        );
    }
    for c in Circuit::ALL {
        operation(v, state, c)?;
    }
    StakeLedger::from_data(state.data.get_ref())
}

/// The circuit's operation in a deployed contract, checked against the
/// compiled-in verifier key of build `v`.
pub fn operation(v: Variant, state: &ContractState<Db>, c: Circuit) -> Result<ContractOperation> {
    match tx::compiled_operation(state, c.name().as_bytes(), c.verifier(v))? {
        Ok(op) => Ok(op),
        Err(OperationMismatch::Missing) => bail!(
            "the contract has no `{}` entry point: not a Metis stake contract",
            c.name()
        ),
        Err(OperationMismatch::WrongKey) => bail!(
            "the contract's `{}` verifier key differs from the one compiled into Metis for \
             {} (another build of habit_stake.compact?)",
            c.name(),
            v.name()
        ),
    }
}

/// The NIGHT a contract holds (`ContractState.balance`, outside its ledger).
pub fn night_balance(state: &ContractState<Db>) -> u128 {
    state
        .balance
        .get(&TokenType::Unshielded(NIGHT))
        .map_or(0, |b| *b)
}

// ----- calling ---------------------------------------------------------------------

/// The NIGHT the caller's wallet puts into a call: UTXOs it spends (worth at
/// least the contract's intake) and the change back to it.
pub struct Funding {
    pub inputs: Vec<UtxoSpend>,
    /// The wallet's own address, for the change.
    pub change_to: UserAddress,
}

/// The NIGHT inputs an offer spends and the outputs (value, owner) it makes.
pub type OfferParts = (Vec<UtxoSpend>, Vec<(u128, UserAddress)>);

/// The unshielded offer for `night`: `funding`'s inputs, an exact change
/// output (a surplus would not be rejected, it would be lost), and one output
/// per payout. A call that takes no NIGHT must not be funded, and one that
/// does must be.
pub fn offer_parts(night: &NightFlow, funding: Option<Funding>) -> Result<OfferParts> {
    let mut outputs: Vec<(u128, UserAddress)> = night
        .payouts
        .iter()
        .map(|(to, v)| (*v, UserAddress(midnight_base_crypto::hash::HashOutput(*to))))
        .collect();
    let inputs = match (night.into, funding) {
        (0, None) => vec![],
        (0, Some(_)) => bail!("this call takes no NIGHT; it must not spend any"),
        (_, None) => bail!("this call takes {} STAR; it needs NIGHT inputs", night.into),
        (into, Some(f)) => {
            let total: u128 = f.inputs.iter().map(|i| i.value).sum();
            ensure!(
                total >= into,
                "NIGHT inputs worth {total} STAR can't fund a stake of {into} STAR"
            );
            ensure!(
                f.inputs.iter().all(|i| i.type_ == NIGHT),
                "only NIGHT can fund a stake"
            );
            if total > into {
                outputs.push((total - into, f.change_to));
            }
            f.inputs
        }
    };
    ensure!(
        outputs.iter().all(|(v, _)| *v > 0),
        "a zero-value NIGHT output (the ledger refuses those)"
    );
    Ok((inputs, outputs))
}

/// The unproven transaction with `call` alone (no fee payment yet) against
/// the deployed contract's current `state`, carrying the unshielded offer
/// its NIGHT needs (`funding` for a stake). Checks the contract first
/// ([`check_contract`]).
#[allow(clippy::too_many_arguments)]
pub fn call_tx(
    rng: &mut StdRng,
    network_id: &str,
    params: &LedgerParameters,
    address: ContractAddress,
    state: &ContractState<Db>,
    call: StakeCall,
    funding: Option<Funding>,
    ttl: Timestamp,
) -> Result<Stx> {
    call.variant.check_network(network_id)?;
    check_contract(call.variant, state)?;
    let (inputs, outputs) = offer_parts(&call.night, funding)?;
    let spec = CallSpec {
        entry_point: call.circuit.name().as_bytes(),
        op: operation(call.variant, state, call.circuit)?,
        program: call.program,
        input: call.input,
        output: call.output,
        private_outputs: call.private_outputs,
        key: call.circuit.key_name(call.variant),
        block_time: Some(Timestamp::from_secs(call.block_time)),
    };
    let stx = tx::contract_call(rng, network_id, params, address, state, spec, ttl)?;
    if inputs.is_empty() && outputs.is_empty() {
        return Ok(stx);
    }
    tx::with_call_offer(&stx, inputs, outputs)
}

#[cfg(test)]
mod tests;
