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
use midnight_coin_structure::coin::{NIGHT, UserAddress};
use midnight_coin_structure::contract::ContractAddress;
use midnight_ledger_v9::construct::{PrePartitionContractCall, PreTranscript, SegmentSpecifier};
use midnight_ledger_v9::dust::{
    DustActions, DustLocalState, DustNullifier, DustOutput, DustPublicKey, DustRegistration,
    DustSecretKey, DustSpend, QualifiedDustOutput,
};
use midnight_ledger_v9::events::Event;
use midnight_ledger_v9::structure::{
    ContractDeploy, Intent, LedgerParameters, MaintenanceUpdate, ProofMarker, ProofPreimageMarker,
    Signature, SignatureVerifyingKey, SigningKey as LedgerSigningKey, StandardTransaction,
    Transaction, UnshieldedOffer, UtxoOutput, UtxoSpend,
};
use midnight_onchain_runtime::context::QueryContext;
use midnight_onchain_runtime::ops::{Key, Op};
use midnight_onchain_runtime::result_mode::ResultModeVerify;
use midnight_onchain_runtime::state::{
    AlignedValueChecked, ContractMaintenanceAuthority, ContractOperation, ContractState,
    EntryPointBuf, StateValue,
};
use midnight_serialize::{Serializable as _, tagged_deserialize, tagged_serialize};
use midnight_storage::arena::Sp;
use midnight_storage::db::InMemoryDB;
use midnight_transient_crypto::commitment::{PedersenRandomness, PureGeneratorPedersen};
use midnight_transient_crypto::proofs::{KeyLocation, ProofPreimage, VerifierKey};
use rand::Rng as _;
use rand::rngs::StdRng;

use super::Failure;
use super::night::{NightUtxo, RegistrationPlan};
use super::prover::{self, NOTARIZE_KEY, NOTARIZE_VERIFIER};

pub type Db = InMemoryDB;
pub type Stx = StandardTransaction<Signature, ProofPreimageMarker, PedersenRandomness, Db>;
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

/// Why a contract's entry point isn't the compiled circuit Metis has keys for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OperationMismatch {
    /// The contract has no such entry point.
    Missing,
    /// It has one, with another verifier key (or no ZKIR v3 key).
    WrongKey,
}

/// Find `entry_point` in a contract state, checking its ZKIR v3 verifier key
/// is `verifier` (the tagged serialization of the compiled-in key).
pub fn compiled_operation(
    state: &ContractState<Db>,
    entry_point: &[u8],
    verifier: &[u8],
) -> Result<std::result::Result<ContractOperation, OperationMismatch>> {
    let Some(op) = state.operations.get(&EntryPointBuf(entry_point.to_vec())) else {
        return Ok(Err(OperationMismatch::Missing));
    };
    // No ZKIR v3 key: an older compiler's build, so not the one compiled in.
    let Some(on_chain) = op.v3.as_ref() else {
        return Ok(Err(OperationMismatch::WrongKey));
    };
    let mut bytes = Vec::new();
    tagged_serialize(on_chain, &mut bytes).context("serializing the verifier key")?;
    if bytes != verifier {
        return Ok(Err(OperationMismatch::WrongKey));
    }
    Ok(Ok((*op).clone()))
}

/// Decode a contract state from the indexer and find `notarize` in it,
/// checking it's the circuit whose keys are compiled into Metis.
pub fn notarize_operation(state: &ContractState<Db>) -> Result<ContractOperation> {
    match compiled_operation(state, ENTRY_POINT, NOTARIZE_VERIFIER)? {
        Ok(op) => Ok(op),
        Err(OperationMismatch::Missing) => bail!(Failure::NotANotary),
        Err(OperationMismatch::WrongKey) => bail!(Failure::WrongVerifierKey),
    }
}

// ----- deploy ----------------------------------------------------------------------

/// The notary's initial ledger state, as its compiled constructor builds it
/// (`index.js`, `initialState`): field 0 the `commitments` set (an empty
/// map), field 1 the `count` counter (a cell holding 0 as a `u64`).
pub fn notary_initial_state() -> StateValue<Db> {
    StateValue::Array(
        vec![
            StateValue::Map(midnight_storage::storage::HashMap::new()),
            StateValue::Cell(Sp::new(AlignedValue::from(0u64))),
        ]
        .into(),
    )
}

/// The notary contract as deployed by Metis: the initial state, one
/// operation `notarize` with the compiled-in ZKIR v3 verifier key (no IR,
/// as midnight-js deploys), and an empty maintenance authority.
///
/// The empty authority (no committee, threshold 1) makes the contract
/// immutable: a maintenance update needs at least one signature from a
/// committee member, and there are none, so nobody can ever replace the
/// verifier key or the authority. A notary's rules should never change.
pub fn notary_contract() -> Result<ContractState<Db>> {
    let vk: VerifierKey = tagged_deserialize(NOTARIZE_VERIFIER)
        .map_err(|e| anyhow!("the compiled-in notarize verifier key doesn't decode: {e}"))?;
    let operations = midnight_storage::storage::HashMap::new().insert(
        EntryPointBuf(ENTRY_POINT.to_vec()),
        ContractOperation::new(Some(vk), None),
    );
    Ok(ContractState::new(
        notary_initial_state(),
        operations,
        ContractMaintenanceAuthority::new(),
    ))
}

/// A deploy of a fresh notary (random nonce), alone in the segment-1
/// intent, fees unpaid. Its address is known now: the hash of the deploy.
pub fn deploy(
    rng: &mut StdRng,
    network_id: &str,
    ttl: Timestamp,
) -> Result<(Stx, ContractAddress)> {
    Ok(deploy_contract(rng, network_id, notary_contract()?, ttl))
}

/// A deploy of `contract` (random nonce), alone in the segment-1 intent, fees
/// unpaid, and its address (the hash of the deploy).
pub fn deploy_contract(
    rng: &mut StdRng,
    network_id: &str,
    contract: ContractState<Db>,
    ttl: Timestamp,
) -> (Stx, ContractAddress) {
    let deploy = ContractDeploy::new(rng, contract);
    let address = deploy.address();
    let intent = Intent::new(rng, None, None, vec![], vec![], vec![deploy], None, ttl);
    (standard(network_id, intent), address)
}

/// A contract maintenance update (signed by its committee already), alone in
/// the segment-1 intent, fees unpaid. The ledger applies it in the intent's
/// fallible phase.
pub fn maintenance(
    rng: &mut StdRng,
    network_id: &str,
    update: MaintenanceUpdate<Db>,
    ttl: Timestamp,
) -> Stx {
    let intent = Intent::new(rng, None, None, vec![], vec![update], vec![], None, ttl);
    standard(network_id, intent)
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
) -> Result<Stx> {
    call_with_program(
        rng,
        network_id,
        params,
        address,
        state,
        commitment,
        notarize_program(commitment)?,
        ttl,
    )
}

/// [`notarize_call`] with a given Impact program (the drift test feeds it a
/// wrong one).
#[allow(clippy::too_many_arguments)]
fn call_with_program(
    rng: &mut StdRng,
    network_id: &str,
    params: &LedgerParameters,
    address: ContractAddress,
    state: &ContractState<Db>,
    commitment: [u8; 32],
    program: Vec<Op<ResultModeVerify, Db>>,
    ttl: Timestamp,
) -> Result<Stx> {
    let call = CallSpec {
        entry_point: ENTRY_POINT,
        op: notarize_operation(state)?,
        program,
        input: AlignedValue::from(commitment),
        output: AlignedValue::from(()),
        private_outputs: vec![],
        key: NOTARIZE_KEY,
        block_time: None,
    };
    contract_call(rng, network_id, params, address, state, call, ttl)
}

/// One call of a compiled contract's circuit, as its compiled JavaScript
/// would make it: the Impact program it runs on the ledger (with the results
/// of its reads), its inputs and outputs, and what its witnesses returned.
pub struct CallSpec {
    pub entry_point: &'static [u8],
    /// The entry point's operation in the contract's state (its verifier key).
    pub op: ContractOperation,
    pub program: Vec<Op<ResultModeVerify, Db>>,
    /// The circuit's arguments, concatenated.
    pub input: AlignedValue,
    pub output: AlignedValue,
    /// Witness results, in the order the circuit called them.
    pub private_outputs: Vec<AlignedValue>,
    /// The circuit's name for the prover's key resolver.
    pub key: &'static str,
    /// The block time the program's time comparisons are checked against
    /// (`blockTimeLt`, `blockTimeGte`); `None` for circuits that read none.
    pub block_time: Option<Timestamp>,
}

/// The unproven transaction with one contract call alone (no fee payment).
pub fn contract_call(
    rng: &mut StdRng,
    network_id: &str,
    params: &LedgerParameters,
    address: ContractAddress,
    state: &ContractState<Db>,
    spec: CallSpec,
    ttl: Timestamp,
) -> Result<Stx> {
    let mut context = QueryContext::new(state.data.clone(), address);
    if let Some(t) = spec.block_time {
        context.call_context.tblock = t;
    }
    let call = PrePartitionContractCall {
        address,
        entry_point: EntryPointBuf(spec.entry_point.to_vec()),
        op: spec.op,
        pre_transcript: PreTranscript {
            context,
            program: spec.program,
            comm_comm: None,
        },
        private_transcript_outputs: spec.private_outputs,
        input: spec.input,
        output: spec.output,
        communication_commitment_rand: rng.r#gen(),
        key_location: KeyLocation(Cow::Borrowed(spec.key)),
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

    /// Whether some outputs are marked as spent by a transaction not seen
    /// on-chain yet (`pending_until`).
    pub fn has_pending(&self) -> bool {
        self.state
            .dust_utxos
            .values()
            .any(|u| u.pending_until.is_some())
    }

    /// Mark `spent` as spent by a transaction in flight, until `until` (the
    /// ledger's own `pending_until`): `utxos()` and the balance skip them.
    pub fn mark_pending(&mut self, spent: &[Spent], until: Timestamp) -> Result<()> {
        for (nullifier, utxo) in spent {
            if self.state.dust_utxos.contains_key(nullifier) {
                self.state = self
                    .state
                    .add_utxo(nullifier, utxo, Some(until))
                    .map_err(|e| anyhow!("marking DUST pending: {e}"))?;
            }
        }
        Ok(())
    }

    /// Put back outputs of a transaction that failed or expired: those still
    /// in the state (not spent after all) become spendable again.
    pub fn put_back(&mut self, spent: &[Spent]) -> Result<usize> {
        let mut n = 0;
        for (nullifier, utxo) in spent {
            if self.state.dust_utxos.contains_key(nullifier) {
                self.state = self
                    .state
                    .add_utxo(nullifier, utxo, None)
                    .map_err(|e| anyhow!("putting DUST back: {e}"))?;
                n += 1;
            }
        }
        Ok(n)
    }

    /// Spends worth `amount` in total from the wallet's outputs, as
    /// midnight-node's toolkit (`DustWallet::speculative_spend`), and the
    /// outputs they spend.
    pub(crate) fn spends(
        &self,
        amount: u128,
        now: Timestamp,
    ) -> Result<(Vec<UnprovenDustSpend>, Vec<Spent>)> {
        let mut spent = Vec::new();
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
            spent.push((qdo.nullifier(&self.secret), qdo));
            spends.push(spend);
            remaining -= v_fee;
        }
        if remaining > 0 {
            bail!(Failure::NoDust {
                need: amount,
                balance: self.balance(now),
            });
        }
        Ok((spends, spent))
    }
}

type UnprovenDustSpend = DustSpend<ProofPreimageMarker, Db>;

/// A DUST output spent by a transaction: its nullifier and the output.
pub type Spent = (DustNullifier, QualifiedDustOutput);

/// Whether a DUST event was written by ledger 8 (tag `event[v9]`). On a
/// chain that forked from ledger 8 to 9 (Preview, 2026-11), the indexer
/// first lists the ledger-8 events, then replays the whole DUST history
/// again as ledger-9 events, numbered on from the fork: a ledger-9 wallet
/// skips the first part and starts from an empty state at the second (the
/// TS wallet SDK does the same: `dust-wallet` v2, `makeCrossLedgerMigration`
/// and `findDustTimelineStart`).
pub fn is_ledger8_event(raw: &[u8]) -> bool {
    raw.starts_with(b"midnight:event[v9]:")
}

fn decode_events(events: &[(u64, Vec<u8>)]) -> Result<Vec<Event<Db>>> {
    events
        .iter()
        .map(|(id, raw)| {
            tagged_deserialize::<Event<Db>>(&raw[..]).map_err(|e| {
                // Preview's first DUST events (before its upgrade to ledger
                // 9) are ledger 8's `event[v9]`, which this ledger crate
                // can't read.
                if is_ledger8_event(raw) {
                    anyhow!(Failure::DustHistory(format!(
                        "DUST event {id} is from an older ledger (ledger 8, `event[v9]`); this \
                         Metis can only replay DUST history written by ledger 9"
                    )))
                } else {
                    anyhow!("can't decode DUST event {id}: {e}")
                }
            })
        })
        .collect()
}

/// `stx` with `spends` paying its fees, in its segment-1 intent, at `now`.
/// The intent's DUST registrations (if any) are kept.
fn with_dust(
    stx: &Stx,
    spends: Vec<DustSpend<ProofPreimageMarker, Db>>,
    now: Timestamp,
) -> Result<Unproven> {
    let mut intent = stx
        .intents
        .get(&SEGMENT)
        .map(|i| (*i).clone())
        .context("the transaction has no segment-1 intent")?;
    let registrations = intent
        .dust_actions
        .as_ref()
        .map(|da| da.registrations.clone())
        .unwrap_or_else(|| vec![].into());
    intent.dust_actions = Some(Sp::new(DustActions {
        spends: spends.into(),
        registrations,
        ctime: now,
    }));
    // The DUST spends are authorized by their proofs; NIGHT spends and
    // registrations by signatures, added afterwards (`sign`): they cover the
    // whole intent, fee payment included. `set_intent` recomputes the
    // binding randomness.
    Ok(Transaction::Standard(stx.set_intent(SEGMENT, intent)))
}

/// DUST still owed: fees (with margin) minus what the transaction pays.
pub(crate) fn missing_dust<P, B>(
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

/// A fee-paid, signed, still unproven transaction.
pub struct Paid {
    pub tx: Unproven,
    /// The fee it was sized for (with margin), in SPECK.
    pub fee: u128,
    /// DUST spends added (each needs a proof).
    pub dust_spends: usize,
    /// SPECK those spends pay in all.
    pub dust_paid: u128,
    /// The outputs those spends spend.
    pub spent: Vec<Spent>,
}

/// Signs a candidate transaction: called on every fee-paid candidate, so
/// signatures always cover the final fee payment.
pub type Signer<'a> = &'a mut dyn FnMut(Unproven) -> Result<Unproven>;

/// For transactions with nothing to sign (the notarize call).
pub fn unsigned(tx: Unproven) -> Result<Unproven> {
    Ok(tx)
}

/// `stx` with DUST paying its fees (beyond what it pays itself, such as a
/// registration's `allow_fee_payment`), then signed, and the fee it was
/// sized for. Sized on the unproven, signed transaction (the ledger
/// estimates proof sizes for it), so proving happens once.
pub fn pay_fees(
    stx: &Stx,
    dust: &Dust,
    params: &LedgerParameters,
    now: Timestamp,
    extra: u128,
    sign: Signer<'_>,
) -> Result<Paid> {
    let mut amount = extra;
    for _ in 0..10 {
        let (spends, spent) = if amount == 0 {
            (vec![], vec![])
        } else {
            dust.spends(amount, now)?
        };
        let dust_spends = spends.len();
        let candidate = sign(with_dust(stx, spends, now)?)?;
        let (fee, missing) = missing_dust(&candidate, params)?;
        if missing == 0 {
            return Ok(Paid {
                tx: candidate,
                fee,
                dust_spends,
                dust_paid: amount,
                spent,
            });
        }
        amount += missing;
    }
    bail!("couldn't balance the transaction's fees")
}

/// DUST `stx` still owes once signed, without any DUST spend.
pub fn fee_shortfall(
    stx: &Stx,
    params: &LedgerParameters,
    now: Timestamp,
    sign: Signer<'_>,
) -> Result<u128> {
    let candidate = sign(with_dust(stx, vec![], now)?)?;
    Ok(missing_dust(&candidate, params)?.1)
}

/// Sign every NIGHT input and DUST registration of the segment-1 intent with
/// the wallet's NIGHT key (`Intent::sign` checks each owner and registrant
/// is that key). The intent must not be signed yet.
pub fn sign(tx: Unproven, key: &LedgerSigningKey, rng: &mut StdRng) -> Result<Unproven> {
    let Transaction::Standard(stx) = tx else {
        bail!("only standard transactions are signed here");
    };
    let intent = stx
        .intents
        .get(&SEGMENT)
        .map(|i| (*i).clone())
        .context("the transaction has no segment-1 intent")?;
    let inputs = |o: &Option<Sp<UnshieldedOffer<Signature, Db>, Db>>| -> Result<usize> {
        match o {
            Some(o) if !o.signatures.is_empty() => bail!("the intent is signed already"),
            Some(o) => Ok(o.inputs.len()),
            None => Ok(0),
        }
    };
    let guaranteed = vec![key.clone(); inputs(&intent.guaranteed_unshielded_offer)?];
    let fallible = vec![key.clone(); inputs(&intent.fallible_unshielded_offer)?];
    let registrations = vec![
        key.clone();
        intent
            .dust_actions
            .as_ref()
            .map_or(0, |da| da.registrations.len())
    ];
    let signed = intent
        .sign(rng, SEGMENT, &guaranteed, &fallible, &registrations)
        .map_err(|e| anyhow!("signing the intent: {e:?}"))?;
    Ok(Transaction::Standard(stx.set_intent(SEGMENT, signed)))
}

// ----- NIGHT: DUST registration, transfer ---------------------------------------

/// Sorted, as the ledger requires.
fn offer(
    mut inputs: Vec<UtxoSpend>,
    mut outputs: Vec<UtxoOutput>,
) -> UnshieldedOffer<Signature, Db> {
    inputs.sort();
    outputs.sort();
    UnshieldedOffer {
        inputs: inputs.into(),
        outputs: outputs.into(),
        signatures: vec![].into(),
    }
}

fn night_output(value: u128, owner: UserAddress) -> UtxoOutput {
    UtxoOutput {
        value,
        owner,
        type_: NIGHT,
    }
}

fn standard(
    network_id: &str,
    intent: Intent<Signature, ProofPreimageMarker, PedersenRandomness, Db>,
) -> Stx {
    StandardTransaction::new(network_id, Default::default(), None, Default::default())
        .set_intent(SEGMENT, intent)
}

/// The registration of the wallet's unregistered NIGHT for DUST, unsigned
/// and without DUST spends (midnight-node's toolkit,
/// `register_dust_address.rs`): the paying output in the guaranteed offer,
/// the others in the fallible one, each sent back to the wallet, and one
/// `DustRegistration` of the NIGHT key to the wallet's DUST key that may
/// claim the paying output's retroactive DUST for the fee.
#[allow(clippy::too_many_arguments)]
pub fn registration(
    rng: &mut StdRng,
    network_id: &str,
    night_key: SignatureVerifyingKey,
    dust_key: DustPublicKey,
    plan: &RegistrationPlan,
    now: Timestamp,
    ttl: Timestamp,
) -> Stx {
    let me = UserAddress::from(night_key.clone());
    let guaranteed = offer(
        vec![plan.guaranteed.spend(night_key.clone())],
        vec![night_output(plan.guaranteed.value, me)],
    );
    let fallible = (!plan.fallible.is_empty()).then(|| {
        offer(
            plan.fallible
                .iter()
                .map(|u| u.spend(night_key.clone()))
                .collect(),
            vec![night_output(
                plan.fallible.iter().map(|u| u.value).sum(),
                me,
            )],
        )
    });
    let registration = DustRegistration {
        night_key,
        dust_address: Some(Sp::new(dust_key)),
        allow_fee_payment: plan.allow_fee_payment,
        signature: None,
    };
    let intent = Intent::new(
        rng,
        Some(guaranteed),
        fallible,
        vec![],
        vec![],
        vec![],
        Some(DustActions {
            spends: vec![].into(),
            registrations: vec![registration].into(),
            ctime: now,
        }),
        ttl,
    );
    standard(network_id, intent)
}

/// `stx`, whose segment-1 intent holds one contract call, with an
/// unshielded offer spending `inputs` and making NIGHT `outputs` (value,
/// owner), for a call that moves NIGHT (receives it from the caller, or pays
/// it to user addresses). The ledger balances each section on its own and
/// matches a call's claimed spends with outputs of the same section, so the
/// offer goes where `add_calls` put the transcript with the call's NIGHT
/// effects: the guaranteed offer for a guaranteed transcript, else the
/// fallible one. Add it before paying fees and signing: `sign` signs the
/// inputs, and the signatures cover the whole intent.
pub fn with_call_offer(
    stx: &Stx,
    inputs: Vec<UtxoSpend>,
    outputs: Vec<(u128, UserAddress)>,
) -> Result<Stx> {
    use midnight_onchain_runtime::transcript::Transcript;
    let mut intent = stx
        .intents
        .get(&SEGMENT)
        .map(|i| (*i).clone())
        .context("the transaction has no segment-1 intent")?;
    let moves_night = |t: &Transcript<Db>| {
        let e = &t.effects;
        !(e.unshielded_inputs.is_empty()
            && e.unshielded_outputs.is_empty()
            && e.claimed_unshielded_spends.is_empty())
    };
    let guaranteed = {
        let mut calls = intent.calls();
        let call = calls
            .next()
            .context("the transaction has no contract call")?;
        if calls.next().is_some() {
            bail!("an unshielded offer for one call, but the intent has several");
        }
        match (&call.guaranteed_transcript, &call.fallible_transcript) {
            (Some(g), _) if moves_night(g) => true,
            (_, Some(f)) if moves_night(f) => false,
            _ => bail!("the call moves no unshielded tokens: it needs no offer"),
        }
    };
    let offer = Sp::new(offer(
        inputs,
        outputs
            .into_iter()
            .map(|(value, owner)| night_output(value, owner))
            .collect(),
    ));
    let slot = if guaranteed {
        &mut intent.guaranteed_unshielded_offer
    } else {
        &mut intent.fallible_unshielded_offer
    };
    if slot.is_some() {
        bail!("the intent has an unshielded offer in that section already");
    }
    *slot = Some(offer);
    Ok(stx.set_intent(SEGMENT, intent))
}

/// Which sections of the segment-1 intent hold an unshielded offer:
/// `(guaranteed, fallible)`.
pub fn offer_sections(stx: &Stx) -> (bool, bool) {
    stx.intents.get(&SEGMENT).map_or((false, false), |i| {
        (
            i.guaranteed_unshielded_offer.is_some(),
            i.fallible_unshielded_offer.is_some(),
        )
    })
}

/// Inputs plus outputs that still fit the guaranteed offer
/// (midnight-node's toolkit, `MAX_GUARANTEED_INPUTS_OUTPUTS`).
const MAX_GUARANTEED_INPUTS_OUTPUTS: usize = 3;

/// A NIGHT transfer of `amount` STAR to `to` from `inputs` (owned by
/// `night_key`), with the change back to the wallet; unsigned, fees unpaid.
pub fn transfer(
    rng: &mut StdRng,
    network_id: &str,
    night_key: SignatureVerifyingKey,
    inputs: &[NightUtxo],
    to: UserAddress,
    amount: u128,
    ttl: Timestamp,
) -> Result<Stx> {
    let total: u128 = inputs.iter().map(|u| u.value).sum();
    if amount == 0 || total < amount {
        bail!("can't send {amount} STAR from inputs worth {total}");
    }
    let me = UserAddress::from(night_key.clone());
    let mut outputs = vec![night_output(amount, to)];
    if total > amount {
        outputs.push(night_output(total - amount, me));
    }
    let spends: Vec<UtxoSpend> = inputs.iter().map(|u| u.spend(night_key.clone())).collect();
    let guaranteed = spends.len() + outputs.len() <= MAX_GUARANTEED_INPUTS_OUTPUTS;
    let offer = offer(spends, outputs);
    let (g, f) = if guaranteed {
        (Some(offer), None)
    } else {
        (None, Some(offer))
    };
    Ok(standard(
        network_id,
        Intent::new(rng, g, f, vec![], vec![], vec![], None, ttl),
    ))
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

/// The proof preimage of the (first) contract call in `stx`.
#[cfg(test)]
pub(crate) fn call_preimage(stx: &Stx) -> std::sync::Arc<ProofPreimage> {
    use midnight_ledger_v9::structure::{ContractAction, ProofPreimageVersioned};
    let intent = stx.intents.get(&SEGMENT).unwrap();
    for action in intent.actions.iter_deref() {
        if let ContractAction::Call(call) = action {
            return match &call.proof {
                ProofPreimageVersioned::V2(p) => p.clone(),
                _ => panic!("a newer proof preimage version"),
            };
        }
    }
    panic!("no call in the intent")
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

    /// Drift guard: the hand-written Impact program, run through the ledger
    /// into a proof preimage, satisfies the compiled `notarize` circuit
    /// (`notarize.bzkir`, the same check the prover runs before proving). A
    /// change to `notary.compact` that isn't copied into `notarize_program`
    /// fails here, without keys or a network. A wrong program fails too.
    #[test]
    fn program_matches_the_compiled_circuit() {
        use rand::SeedableRng as _;

        let ir: zkir_v3::IrSource = tagged_deserialize(prover::NOTARIZE_IR).unwrap();
        let state = notary_contract().unwrap();
        let params = midnight_ledger_v9::structure::INITIAL_PARAMETERS;
        let ttl = Timestamp::from_secs(1_795_106_400);
        let address = ContractAddress::default();
        for c in [[7u8; 32], [0u8; 32], [0xff; 32]] {
            let mut rng = StdRng::seed_from_u64(3);
            let stx =
                notarize_call(&mut rng, "undeployed", &params, address, &state, c, ttl).unwrap();
            let checked = call_preimage(&stx).check(&ir);
            assert!(checked.is_ok(), "{checked:?}");
        }
        // Counting by 2 instead of 1: the circuit refuses the transcript.
        let c = [7u8; 32];
        let mut program = notarize_program(c).unwrap();
        let at = program
            .iter()
            .position(|op| matches!(op, Op::Addi { .. }))
            .unwrap();
        program[at] = Op::Addi { immediate: 2 };
        let mut rng = StdRng::seed_from_u64(3);
        let bad = call_with_program(
            &mut rng,
            "undeployed",
            &params,
            address,
            &state,
            c,
            program,
            ttl,
        )
        .unwrap();
        assert!(call_preimage(&bad).check(&ir).is_err());
    }

    #[test]
    fn initial_state_is_the_test_helpers() {
        assert!(notary_initial_state() == notary_state(&[]));
    }

    /// The deploy: the notary's initial state, `notarize` with the
    /// compiled-in verifier key (accepted by the same check as an on-chain
    /// notary), an empty authority, no balance; the address is the hash of
    /// the deploy, so a new nonce gives a new address.
    #[test]
    fn deploy_shape_and_address() {
        use midnight_ledger_v9::structure::ContractAction;
        use rand::SeedableRng as _;

        let ttl = Timestamp::from_secs(1_795_106_400);
        let (stx, address) = deploy(&mut StdRng::seed_from_u64(1), "undeployed", ttl).unwrap();
        let intent = stx.intents.get(&SEGMENT).unwrap();
        assert!(intent.guaranteed_unshielded_offer.is_none());
        assert!(intent.fallible_unshielded_offer.is_none());
        assert!(intent.dust_actions.is_none());
        assert_eq!(intent.ttl, ttl);
        let actions: Vec<_> = intent.actions.iter_deref().cloned().collect();
        assert_eq!(actions.len(), 1);
        let ContractAction::Deploy(d) = &actions[0] else {
            panic!("not a deploy")
        };
        assert_eq!(d.address(), address);
        let state = &d.initial_state;
        assert!(state.data.get_ref().clone() == notary_state(&[]));
        assert!(notarize_operation(state).is_ok());
        assert_eq!(state.operations.iter().count(), 1);
        let auth = &state.maintenance_authority;
        assert!(auth.committee.is_empty());
        assert_eq!((auth.threshold, auth.counter), (1, 0));
        assert!(state.balance.iter().next().is_none());
        // The address is SHA-256 of the tagged deploy.
        let mut bytes = Vec::new();
        tagged_serialize(&**d, &mut bytes).unwrap();
        let digest: [u8; 32] = <sha2::Sha256 as sha2::Digest>::digest(&bytes).into();
        assert_eq!(address.0.0, digest);
        // Same seed, same address; another nonce, another address.
        let (_, again) = deploy(&mut StdRng::seed_from_u64(1), "undeployed", ttl).unwrap();
        assert_eq!(again, address);
        let (_, other) = deploy(&mut StdRng::seed_from_u64(2), "undeployed", ttl).unwrap();
        assert_ne!(other, address);
        // Unbalanced only in DUST (the fee), nothing else.
        let tx = Transaction::Standard(stx);
        let balance = tx.balance(None).unwrap();
        assert!(balance.values().all(|v| *v >= 0), "{balance:?}");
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

    /// Preview's DUST events around its fork from ledger 8 to 9 (captured
    /// 2026-11-20): ids 1 and 2873–2875 are ledger 8's, 2876–2915 the first
    /// ledger-9 ones. The ledger-8 ones don't decode; from 2876 on, the
    /// history replays into an empty state (the trees fill from index 0), so
    /// the ledger-9 part is a complete history on its own.
    #[test]
    fn preview_fork_boundary() {
        let fixture: Vec<serde_json::Value> =
            serde_json::from_str(include_str!("fixtures/preview-dust-events.json")).unwrap();
        let events: Vec<(u64, Vec<u8>, u64)> = fixture
            .iter()
            .map(|e| {
                (
                    e["id"].as_u64().unwrap(),
                    crate::notary::from_hex(e["raw"].as_str().unwrap()).unwrap(),
                    e["protocolVersion"].as_u64().unwrap(),
                )
            })
            .collect();
        let (old, new): (Vec<_>, Vec<_>) = events.iter().partition(|e| is_ledger8_event(&e.1));
        assert_eq!(
            old.iter().map(|e| e.0).collect::<Vec<_>>(),
            [1, 2873, 2874, 2875]
        );
        assert!(old.iter().all(|e| e.2 == 1_000_000));
        assert!(new.iter().all(|e| e.2 == 2_001_100 && e.0 >= 2876));
        let err = decode_events(&[(old[0].0, old[0].1.clone())]).unwrap_err();
        assert!(matches!(err.downcast_ref(), Some(Failure::DustHistory(_))));
        let new: Vec<(u64, Vec<u8>)> = new.iter().map(|e| (e.0, e.1.clone())).collect();
        let params = midnight_ledger_v9::structure::INITIAL_PARAMETERS;
        let secret = crate::native::keys::Keys::derive(&[1; 32])
            .unwrap()
            .dust_secret;
        let now = Timestamp::from_secs(1_795_150_000);
        let dust = Dust::replay(secret, &params, &new, now).unwrap();
        assert!(dust.state.commitment_tree_first_free + dust.state.generating_tree_first_free > 0);
        // Out of order (the second half first) is refused: the trees must
        // fill linearly, so skipping the start of the ledger-9 part fails.
        let secret = crate::native::keys::Keys::derive(&[1; 32])
            .unwrap()
            .dust_secret;
        assert!(Dust::replay(secret, &params, &new[20..], now).is_err());
    }

    // ----- NIGHT: registration, transfer, signing -----------------------------

    use crate::native::keys::Keys;
    use crate::native::night::NightUtxo;
    use midnight_ledger_v9::structure::INITIAL_PARAMETERS;
    use rand::SeedableRng as _;

    const NOW: u64 = 1_795_106_400;

    fn night(value: u128, n: u8) -> NightUtxo {
        NightUtxo {
            value,
            intent_hash: [n; 32],
            output_no: u32::from(n),
            ctime: NOW - 600,
            registered: false,
        }
    }

    fn plan() -> RegistrationPlan {
        RegistrationPlan {
            guaranteed: night(2_000_000_000, 7),
            fallible: vec![night(5_000_000, 9), night(3_000_000, 4)],
            // Far more than any fee: the registration pays for itself.
            allow_fee_payment: 10u128.pow(17),
        }
    }

    fn rng() -> StdRng {
        StdRng::seed_from_u64(42)
    }

    fn segment(tx: &Unproven) -> Intent<Signature, ProofPreimageMarker, PedersenRandomness, Db> {
        let Transaction::Standard(stx) = tx else {
            panic!("not standard")
        };
        (*stx.intents.get(&SEGMENT).unwrap()).clone()
    }

    /// Every NIGHT input signature and registration signature verifies
    /// against the intent as it is now (the ledger's `data_to_sign`).
    fn signatures_valid(tx: &Unproven, keys: &Keys) -> bool {
        let intent = segment(tx);
        let data = intent
            .erase_proofs()
            .erase_signatures()
            .data_to_sign(SEGMENT);
        let vk = keys.night_signing.verifying_key();
        let ok = |sig: &Signature| matches!(sig, Signature::Schnorr(s) if vk.verify(&data, s));
        let offers = [
            &intent.guaranteed_unshielded_offer,
            &intent.fallible_unshielded_offer,
        ];
        let offers_ok = offers.iter().all(|o| {
            o.as_ref().is_none_or(|o| {
                o.signatures.len() == o.inputs.len() && o.signatures.iter().all(|s| ok(&s))
            })
        });
        let regs_ok = intent.dust_actions.as_ref().is_none_or(|da| {
            da.registrations
                .iter()
                .all(|r| r.signature.as_ref().is_some_and(|s| ok(s)))
        });
        offers_ok && regs_ok
    }

    #[test]
    fn registration_intent_shape() {
        let keys = Keys::derive(&[5; 32]).unwrap();
        let now = Timestamp::from_secs(NOW);
        let stx = registration(
            &mut rng(),
            "undeployed",
            keys.night_verifying(),
            keys.dust_public(),
            &plan(),
            now,
            now + INITIAL_PARAMETERS.global_ttl,
        );
        assert_eq!(stx.intents.iter().count(), 1);
        let intent = (*stx.intents.get(&SEGMENT).unwrap()).clone();
        // The paying output alone in the guaranteed offer, sent back to the
        // wallet unchanged.
        let g = intent.guaranteed_unshielded_offer.as_ref().unwrap();
        assert_eq!(g.inputs.len(), 1);
        let input = g.inputs.get(0).unwrap();
        assert_eq!(input.value, 2_000_000_000);
        assert_eq!(input.owner, keys.night_verifying());
        assert_eq!(input.type_, NIGHT);
        assert_eq!(input.intent_hash.0.0, [7; 32]);
        assert_eq!(input.output_no, 7);
        let out = g.outputs.get(0).unwrap();
        assert_eq!(
            (out.value, out.owner, out.type_),
            (2_000_000_000, keys.address, NIGHT)
        );
        // The others in the fallible offer, sorted, one output back.
        let f = intent.fallible_unshielded_offer.as_ref().unwrap();
        let ins: Vec<UtxoSpend> = f.inputs.iter_deref().cloned().collect();
        assert_eq!(ins.len(), 2);
        assert!(ins.is_sorted());
        assert_eq!(f.outputs.len(), 1);
        assert_eq!(f.outputs.get(0).unwrap().value, 8_000_000);
        // One registration of the NIGHT key to the wallet's DUST key, with
        // the claim, unsigned; no DUST spends yet; ctime is `now`.
        let da = intent.dust_actions.as_ref().unwrap();
        assert_eq!(da.ctime, now);
        assert!(da.spends.is_empty());
        assert_eq!(da.registrations.len(), 1);
        let reg = da.registrations.get(0).unwrap();
        assert_eq!(reg.night_key, keys.night_verifying());
        assert_eq!(reg.dust_address.as_deref(), Some(&keys.dust_public()));
        assert_eq!(reg.allow_fee_payment, 10u128.pow(17));
        assert!(reg.signature.is_none());
        assert!(g.signatures.is_empty() && f.signatures.is_empty());
        // Balanced in NIGHT per segment; the claim credits DUST.
        let tx = Transaction::Standard(stx);
        let balance = tx.balance(None).unwrap();
        assert!(balance.values().all(|v| *v >= 0), "{balance:?}");
        assert_eq!(
            balance.get(&(TokenType::Dust, GUARANTEED)).copied(),
            Some(10i128.pow(17))
        );
    }

    /// Signatures cover the fee payment: a signature made before the DUST
    /// actions change no longer verifies, so `pay_fees` signs each
    /// candidate after paying, and a retry signs again.
    #[test]
    fn signing_comes_after_the_fee() {
        let keys = Keys::derive(&[5; 32]).unwrap();
        let key = keys.ledger_signing();
        let now = Timestamp::from_secs(NOW);
        let params = INITIAL_PARAMETERS;
        let stx = registration(
            &mut rng(),
            "undeployed",
            keys.night_verifying(),
            keys.dust_public(),
            &plan(),
            now,
            now + params.global_ttl,
        );
        let mut r = rng();
        // Signed, then the DUST actions change (another ctime here, as a
        // fee payment would): the signatures break.
        let early = sign(with_dust(&stx, vec![], now).unwrap(), &key, &mut r).unwrap();
        assert!(signatures_valid(&early, &keys));
        let Transaction::Standard(early_stx) = &early else {
            unreachable!()
        };
        let changed = with_dust(early_stx, vec![], now + params.global_ttl).unwrap();
        assert!(!signatures_valid(&changed, &keys));
        // An intent is signed once.
        assert!(sign(early.clone(), &key, &mut r).is_err());

        // pay_fees signs every candidate after the payment.
        let dust = Dust::replay(keys.dust_secret.clone(), &params, &[], now).unwrap();
        let signed = std::cell::Cell::new(0);
        let mut signer = |t: Unproven| {
            signed.set(signed.get() + 1);
            sign(t, &key, &mut r)
        };
        let paid = pay_fees(&stx, &dust, &params, now, 0, &mut signer).unwrap();
        assert_eq!(signed.get(), 1);
        assert_eq!(paid.dust_spends, 0);
        assert!(paid.fee > 0);
        assert!(signatures_valid(&paid.tx, &keys));
        // A retry (more to pay) asks for DUST the empty wallet doesn't have,
        // before anything is signed.
        let Err(err) = pay_fees(&stx, &dust, &params, now, 1, &mut signer) else {
            panic!("paid without DUST")
        };
        assert!(matches!(err.downcast_ref(), Some(Failure::NoDust { .. })));
        assert_eq!(signed.get(), 1);
        // With nothing claimed, the fee is short by about the fee.
        let mut poor = plan();
        poor.allow_fee_payment = 0;
        let poor = registration(
            &mut rng(),
            "undeployed",
            keys.night_verifying(),
            keys.dust_public(),
            &poor,
            now,
            now + params.global_ttl,
        );
        let mut r2 = rng();
        let short = fee_shortfall(&poor, &params, now, &mut |t| sign(t, &key, &mut r2)).unwrap();
        assert!(short >= paid.fee / 2, "{short} vs {}", paid.fee);
    }

    #[test]
    fn transfer_shape() {
        let keys = Keys::derive(&[5; 32]).unwrap();
        let other = Keys::derive(&[6; 32]).unwrap().address;
        let ttl = Timestamp::from_secs(NOW) + INITIAL_PARAMETERS.global_ttl;
        let vk = keys.night_verifying();
        // One input, recipient plus change: fits the guaranteed offer.
        let stx = transfer(
            &mut rng(),
            "undeployed",
            vk.clone(),
            &[night(10, 1)],
            other,
            4,
            ttl,
        )
        .unwrap();
        let intent = (*stx.intents.get(&SEGMENT).unwrap()).clone();
        assert!(intent.fallible_unshielded_offer.is_none());
        let g = intent.guaranteed_unshielded_offer.unwrap();
        let outs: Vec<UtxoOutput> = g.outputs.iter_deref().cloned().collect();
        assert!(outs.is_sorted());
        let mut values: Vec<(u128, bool)> =
            outs.iter().map(|o| (o.value, o.owner == other)).collect();
        values.sort();
        assert_eq!(values, [(4, true), (6, false)]);
        // The exact amount: no change output.
        let stx = transfer(
            &mut rng(),
            "undeployed",
            vk.clone(),
            &[night(4, 1)],
            other,
            4,
            ttl,
        )
        .unwrap();
        let g = stx
            .intents
            .get(&SEGMENT)
            .unwrap()
            .guaranteed_unshielded_offer
            .clone()
            .unwrap();
        assert_eq!(g.outputs.len(), 1);
        // Three inputs and change: too many for the guaranteed offer.
        let stx = transfer(
            &mut rng(),
            "undeployed",
            vk.clone(),
            &[night(3, 1), night(3, 2), night(3, 3)],
            other,
            8,
            ttl,
        )
        .unwrap();
        let intent = (*stx.intents.get(&SEGMENT).unwrap()).clone();
        assert!(intent.guaranteed_unshielded_offer.is_none());
        assert_eq!(intent.fallible_unshielded_offer.unwrap().inputs.len(), 3);
        assert!(transfer(&mut rng(), "undeployed", vk, &[night(3, 1)], other, 4, ttl).is_err());
    }
}

/// Why two notarizations built on the same contract state can't both land
/// while the contract is young: the ledger declares a call's gas from its
/// cost at build time plus 20% of the net bytes written, and checks it when
/// the call is applied. While the `commitments` set has fewer than about 9
/// members, one more member (another notarization landing first) raises the
/// bytes written beyond that, and the node refuses the second call
/// ("Custom error: 104", a transcript error). From about 9 members on, the
/// cost no longer changes with each insert.
#[cfg(test)]
mod concurrent_budget {
    use super::*;
    use midnight_base_crypto::cost_model::RunningCost;
    use midnight_onchain_runtime::state::ChargedState;

    fn cost(n: u32) -> RunningCost {
        let mut map = midnight_storage::storage::HashMap::new();
        for i in 0..n {
            let mut k = [0u8; 32];
            k[..4].copy_from_slice(&i.to_le_bytes());
            k[31] = 1;
            map = map.insert(AlignedValue::from(k), StateValue::Null);
        }
        let state: StateValue<Db> = StateValue::Array(
            vec![
                StateValue::Map(map),
                StateValue::Cell(Sp::new(AlignedValue::from(u64::from(n)))),
            ]
            .into(),
        );
        QueryContext::new(ChargedState::new(state), ContractAddress::default())
            .query(
                &notarize_program([9; 32]).unwrap(),
                None,
                &midnight_ledger_v9::structure::INITIAL_PARAMETERS
                    .cost_model
                    .runtime_cost_model,
            )
            .unwrap()
            .gas_cost
    }

    /// The ledger's declared bytes (`construct.rs`, `gas_heuristic`) for a
    /// call built with `n` members, against what it costs with `n + 1`.
    fn fits_after_one_more(n: u32) -> bool {
        let (built, applied) = (cost(n), cost(n + 1));
        let churned = built.bytes_written.min(built.bytes_deleted);
        let net = built.bytes_written - churned;
        let declared_written = churned + (net as f64 * 1.2).ceil() as u64;
        let declared_deleted = (built.bytes_deleted as f64 * 0.95).floor() as u64;
        applied.bytes_written <= declared_written && applied.bytes_deleted >= declared_deleted
    }

    #[test]
    fn young_contracts_refuse_a_concurrent_second_call() {
        for n in 0..6 {
            assert!(!fits_after_one_more(n), "{n}");
        }
        for n in [10, 20, 50, 100] {
            assert!(fits_after_one_more(n), "{n}");
        }
    }
}
