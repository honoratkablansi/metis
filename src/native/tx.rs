//! The notarize transaction: the contract call, the DUST that pays for it,
//! proving and sealing. Built with `midnight-ledger-v9`'s own constructors
//! (`StandardTransaction::add_calls`, `DustLocalState::spend`,
//! `Transaction::prove`, `seal`); the fee loop follows midnight-node's toolkit
//! (`ledger/helpers/unsafe/src/ledger_9/transaction.rs`, `pay_fees`).

use std::borrow::Cow;

use anyhow::{Context as _, Result, anyhow, bail};
use midnight_base_crypto::fab::AlignedValue;
use midnight_base_crypto::rng::SplittableRng as _;
use midnight_base_crypto::time::Timestamp;
use midnight_coin_structure::coin::TokenType;
use midnight_coin_structure::contract::ContractAddress;
use midnight_ledger_v9::construct::{PrePartitionContractCall, PreTranscript, SegmentSpecifier};
use midnight_ledger_v9::dust::{DustActions, DustLocalState, DustOutput, DustSecretKey, DustSpend};
use midnight_ledger_v9::events::Event;
use midnight_ledger_v9::structure::{
    LedgerParameters, ProofMarker, ProofPreimageMarker, Signature, StandardTransaction, Transaction,
};
use midnight_onchain_runtime::context::QueryContext;
use midnight_onchain_runtime::ops::{Key, Op};
use midnight_onchain_runtime::result_mode::ResultModeVerify;
use midnight_onchain_runtime::state::{
    AlignedValueChecked, ContractOperation, ContractState, EntryPointBuf, StateValue,
};
use midnight_serialize::{Serializable as _, tagged_deserialize, tagged_serialize};
use midnight_storage::arena::Sp;
use midnight_storage::db::InMemoryDB;
use midnight_transient_crypto::commitment::{PedersenRandomness, PureGeneratorPedersen};
use midnight_transient_crypto::proofs::{KeyLocation, ProofPreimage};
use rand::Rng as _;
use rand::rngs::StdRng;

use super::Failure;
use super::prover::{self, NOTARIZE_KEY, NOTARIZE_VERIFIER};

pub type Db = InMemoryDB;
pub type Unproven = Transaction<Signature, ProofPreimageMarker, PedersenRandomness, Db>;
pub type Sealed = Transaction<Signature, ProofMarker, PureGeneratorPedersen, Db>;

/// The notary contract's entry point (`notarize(c: Bytes<32>)`).
const ENTRY_POINT: &[u8] = b"notarize";
/// The intent segment the call and the fee payment share.
const SEGMENT: u16 = 1;
/// Fee margin in blocks of maximal price increase, as midnight-node's toolkit.
const FEE_MARGIN_BLOCKS: usize = 3;
/// Segment 0 holds the fee balance.
const GUARANTEED: u16 = 0;

fn checked(value: AlignedValue) -> Result<AlignedValueChecked> {
    AlignedValueChecked::try_from(value).map_err(|e| anyhow!("aligned value: {e:?}"))
}

fn cell(value: AlignedValue) -> Result<StateValue<Db, AlignedValueChecked>> {
    Ok(StateValue::Cell(Sp::new(checked(value)?)))
}

/// The Impact program of `notarize(c)`, op for op as the Compact 0.36.1
/// compiler emits it for `notary.compact` (`managed/notary/contract/index.js`,
/// `_notarize_0`): the `member` query (which must answer `false`), the set
/// insert, and the counter increment. The ZK proof checks this exact
/// transcript, so any drift from the compiled circuit fails at proving.
pub fn notarize_program(commitment: [u8; 32]) -> Result<Vec<Op<ResultModeVerify, Db>>> {
    let field =
        |n: u8| -> Result<_> { Ok(vec![Key::Value(checked(AlignedValue::from(n))?)].into()) };
    let c = || AlignedValue::from(commitment);
    Ok(vec![
        // assert(!commitments.member(pc), "already notarized")
        Op::Dup { n: 0 },
        Op::Idx {
            cached: false,
            push_path: false,
            path: field(0)?,
        },
        Op::Push {
            storage: false,
            value: cell(c())?,
        },
        Op::Member,
        Op::Popeq {
            cached: true,
            result: AlignedValue::from(false),
        },
        // commitments.insert(pc)
        Op::Idx {
            cached: false,
            push_path: true,
            path: field(0)?,
        },
        Op::Push {
            storage: false,
            value: cell(c())?,
        },
        Op::Push {
            storage: true,
            value: StateValue::Null,
        },
        Op::Ins {
            cached: false,
            n: 1,
        },
        Op::Ins { cached: true, n: 1 },
        // count.increment(1)
        Op::Idx {
            cached: false,
            push_path: true,
            path: field(1)?,
        },
        Op::Addi { immediate: 1 },
        Op::Ins { cached: true, n: 1 },
    ])
}

/// Decode a contract state from the indexer and find `notarize` in it,
/// checking it's the circuit whose keys are compiled into Metis.
pub fn notarize_operation(state: &ContractState<Db>) -> Result<ContractOperation> {
    let op = state
        .operations
        .get(&EntryPointBuf(ENTRY_POINT.to_vec()))
        .ok_or(Failure::NotANotary)?;
    // No ZKIR v3 key: an older compiler's build, so not the one compiled in.
    let on_chain = op.v3.as_ref().ok_or(Failure::WrongVerifierKey)?;
    let mut bytes = Vec::new();
    tagged_serialize(on_chain, &mut bytes).context("serializing the verifier key")?;
    if bytes != NOTARIZE_VERIFIER {
        bail!(Failure::WrongVerifierKey);
    }
    Ok((*op).clone())
}

pub fn decode_contract_state(bytes: &[u8]) -> Result<ContractState<Db>> {
    tagged_deserialize(bytes).map_err(|e| anyhow!("can't decode the contract state: {e}"))
}

/// The unproven transaction with the call alone (no fee payment yet).
pub fn notarize_call(
    rng: &mut StdRng,
    network_id: &str,
    params: &LedgerParameters,
    address: ContractAddress,
    state: &ContractState<Db>,
    commitment: [u8; 32],
    ttl: Timestamp,
) -> Result<StandardTransaction<Signature, ProofPreimageMarker, PedersenRandomness, Db>> {
    let call = PrePartitionContractCall {
        address,
        entry_point: EntryPointBuf(ENTRY_POINT.to_vec()),
        op: notarize_operation(state)?,
        pre_transcript: PreTranscript {
            context: QueryContext::new(state.data.clone(), address),
            program: notarize_program(commitment)?,
            comm_comm: None,
        },
        private_transcript_outputs: vec![],
        input: AlignedValue::from(commitment),
        output: AlignedValue::from(()),
        communication_commitment_rand: rng.r#gen(),
        key_location: KeyLocation(Cow::Borrowed(NOTARIZE_KEY)),
    };
    let empty = StandardTransaction::new(network_id, Default::default(), None, Default::default());
    empty
        .add_calls::<ProofPreimage>(
            rng,
            SegmentSpecifier::Specific(SEGMENT),
            &[call],
            params,
            ttl,
            &[],
            &[],
            &[],
        )
        .map_err(|e| anyhow!("building the call transcript: {e:?}"))
}

// ----- DUST ----------------------------------------------------------------------

/// The wallet's DUST, rebuilt from the chain's DUST events.
#[derive(Clone)]
pub struct Dust {
    pub secret: DustSecretKey,
    pub state: DustLocalState<Db>,
}

impl Dust {
    pub fn replay(
        secret: DustSecretKey,
        params: &LedgerParameters,
        events: &[(u64, Vec<u8>)],
        now: Timestamp,
    ) -> Result<Self> {
        let decoded = decode_events(events)?;
        let state = DustLocalState::new(params.dust)
            .replay_events(&secret, decoded.iter())
            .map_err(|e| anyhow!("replaying DUST events: {e:?}"))?
            .process_ttls(now);
        Ok(Self { secret, state })
    }

    /// This DUST with more events applied (those after the ones it has).
    pub fn apply(&self, events: &[(u64, Vec<u8>)], now: Timestamp) -> Result<Self> {
        let decoded = decode_events(events)?;
        let state = self
            .state
            .replay_events(&self.secret, decoded.iter())
            .map_err(|e| anyhow!("replaying DUST events: {e:?}"))?
            .process_ttls(now);
        Ok(Self {
            secret: self.secret.clone(),
            state,
        })
    }

    /// Spendable DUST at `now`, in SPECK.
    pub fn balance(&self, now: Timestamp) -> u128 {
        self.state.wallet_balance(now)
    }

    /// Spends worth `amount` in total from the wallet's outputs, as
    /// midnight-node's toolkit (`DustWallet::speculative_spend`).
    fn spends(
        &self,
        amount: u128,
        now: Timestamp,
    ) -> Result<Vec<DustSpend<ProofPreimageMarker, Db>>> {
        let mut spends = Vec::new();
        let mut remaining = amount;
        let mut state = self.state.clone();
        for qdo in self.state.utxos() {
            if remaining == 0 {
                break;
            }
            let Some(gen_info) = state.generation_info(&qdo) else {
                continue;
            };
            let value = DustOutput::from(qdo).updated_value(&gen_info, now, &self.state.params);
            let v_fee = remaining.min(value);
            if v_fee == 0 {
                continue;
            }
            let (next, spend) = state
                .spend(&self.secret, &qdo, v_fee, now)
                .map_err(|e| anyhow!("spending DUST: {e:?}"))?;
            state = next;
            spends.push(spend);
            remaining -= v_fee;
        }
        if remaining > 0 {
            bail!(Failure::NoDust {
                need: amount,
                balance: self.balance(now),
            });
        }
        Ok(spends)
    }
}

fn decode_events(events: &[(u64, Vec<u8>)]) -> Result<Vec<Event<Db>>> {
    events
        .iter()
        .map(|(id, raw)| {
            tagged_deserialize::<Event<Db>>(&raw[..])
                .map_err(|e| anyhow!("can't decode DUST event {id}: {e}"))
        })
        .collect()
}

/// `stx` with `spends` paying its fees, in the call's intent.
fn with_dust(
    stx: &StandardTransaction<Signature, ProofPreimageMarker, PedersenRandomness, Db>,
    spends: Vec<DustSpend<ProofPreimageMarker, Db>>,
    now: Timestamp,
) -> Result<Unproven> {
    let mut intent = stx
        .intents
        .get(&SEGMENT)
        .map(|i| (*i).clone())
        .context("the transaction has no call intent")?;
    intent.dust_actions = Some(Sp::new(DustActions {
        spends: spends.into(),
        registrations: vec![].into(),
        ctime: now,
    }));
    // No NIGHT is spent and nothing is registered: there is nothing to sign.
    // The DUST spends are authorized by their proofs. `set_intent` recomputes
    // the binding randomness.
    Ok(Transaction::Standard(stx.set_intent(SEGMENT, intent)))
}

/// DUST still owed: fees (with margin) minus what the transaction pays.
fn missing_dust<P, B>(
    tx: &Transaction<Signature, P, B, Db>,
    params: &LedgerParameters,
) -> Result<(u128, u128)>
where
    P: midnight_ledger_v9::structure::ProofKind<Db>,
    B: midnight_storage::Storable<Db>
        + midnight_ledger_v9::structure::PedersenDowngradeable<Db>
        + midnight_serialize::Serializable
        + midnight_serialize::Tagged,
    Transaction<Signature, P, B, Db>: midnight_serialize::Serializable,
{
    let fees = tx
        .fees_with_margin(params, FEE_MARGIN_BLOCKS)
        .map_err(|e| anyhow!("computing fees: {e:?}"))?;
    let balance = tx
        .balance(Some(fees))
        .map_err(|e| anyhow!("balancing: {e:?}"))?;
    let dust = balance
        .get(&(TokenType::Dust, GUARANTEED))
        .copied()
        .unwrap_or_default();
    Ok((fees, if dust < 0 { dust.unsigned_abs() } else { 0 }))
}

/// The fee-paid, still unproven transaction, and the fee it was sized for.
/// Sized on the unproven transaction (the ledger estimates proof sizes for
/// it), so proving happens once.
pub fn pay_fees(
    stx: &StandardTransaction<Signature, ProofPreimageMarker, PedersenRandomness, Db>,
    dust: &Dust,
    params: &LedgerParameters,
    now: Timestamp,
    extra: u128,
) -> Result<(Unproven, u128)> {
    let mut amount = extra;
    for _ in 0..10 {
        let candidate = with_dust(stx, dust.spends(amount, now)?, now)?;
        let (fees, missing) = missing_dust(&candidate, params)?;
        if missing == 0 {
            return Ok((candidate, fees));
        }
        amount += missing;
    }
    bail!("couldn't balance the transaction's fees")
}

/// DUST the proven transaction still owes (0 if balanced), and its fee.
pub fn check_sealed(tx: &Sealed, params: &LedgerParameters) -> Result<(u128, u128)> {
    missing_dust(tx, params)
}

/// Prove every proof in `tx` in-process and seal it.
pub fn prove(
    tx: &Unproven,
    keys: &prover::Keys,
    params: &LedgerParameters,
    rng: &mut StdRng,
) -> Result<Sealed> {
    let prover = prover::Prover {
        rng: rng.split(),
        keys,
    };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .context("starting the proving runtime")?;
    let proven = runtime
        .block_on(tx.prove(prover, &params.cost_model.runtime_cost_model))
        .map_err(|e| anyhow!("proving: {e:?}"))?;
    Ok(proven.seal(rng.split()))
}

pub fn serialize_tx(tx: &Sealed) -> Result<Vec<u8>> {
    let mut out = Vec::with_capacity(tx.serialized_size() + 64);
    tagged_serialize(tx, &mut out).context("serializing the transaction")?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use midnight_onchain_runtime::state::ChargedState;

    /// The notary's initial state as its constructor builds it
    /// (`index.js`, `initialState`): `[Set {}, Counter 0]`.
    fn notary_state(set: &[[u8; 32]]) -> StateValue<Db> {
        let mut map = midnight_storage::storage::HashMap::new();
        for c in set {
            map = map.insert(AlignedValue::from(*c), StateValue::Null);
        }
        StateValue::Array(
            vec![
                StateValue::Map(map),
                StateValue::Cell(Sp::new(AlignedValue::from(0u64))),
            ]
            .into(),
        )
    }

    fn run(state: StateValue<Db>, c: [u8; 32]) -> Result<StateValue<Db>> {
        let context = QueryContext::new(ChargedState::new(state), ContractAddress::default());
        let program = notarize_program(c)?;
        let res = context
            .query(
                &program,
                None,
                &midnight_onchain_runtime::cost_model::INITIAL_COST_MODEL,
            )
            .map_err(|e| anyhow!("{e:?}"))?;
        Ok(res.context.state.get_ref().clone())
    }

    /// The program runs on the notary's state: inserts the commitment and
    /// bumps the counter.
    #[test]
    fn program_inserts_and_counts() {
        let c = [9u8; 32];
        let after = run(notary_state(&[]), c).unwrap();
        let StateValue::Array(fields) = &after else {
            panic!("not an array")
        };
        let Some(StateValue::Map(set)) = fields.get(0) else {
            panic!("no set")
        };
        assert!(set.contains_key(&AlignedValue::from(c)));
        let Some(StateValue::Cell(count)) = fields.get(1) else {
            panic!("no counter")
        };
        assert_eq!(**count, AlignedValue::from(1u64));
    }

    /// Already notarized: the `member` query answers true, so the transcript
    /// (which says false) is rejected.
    #[test]
    fn program_rejects_a_repeat() {
        let c = [9u8; 32];
        assert!(run(notary_state(&[c]), c).is_err());
    }
}
