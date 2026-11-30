//! Drift tests: every program against the compiled circuits and against
//! what the compiled JavaScript does for the same calls
//! (`src/stake/fixtures/stake_steps.json`, from `midnight/stake/test/fixtures.mjs`),
//! plus the unshielded offers the calls carry.

use super::*;
use crate::native::keys::Keys;
use crate::native::night::NightUtxo;
use crate::native::tx::{Unproven, call_preimage};
use crate::stake::contract::{Bytes32, Forfeit, StakeLedger};
use midnight_ledger_v9::structure::{INITIAL_PARAMETERS, Transaction};
use midnight_onchain_runtime::context::QueryContext;
use midnight_onchain_runtime::cost_model::INITIAL_COST_MODEL;
use midnight_onchain_runtime::state::{ChargedState, ContractMaintenanceVerifyingKey};
use midnight_serialize::tagged_deserialize;
use midnight_transient_crypto::proofs::ProofPreimage;
use rand::SeedableRng as _;
use serde_json::Value;

const STEPS: &str = include_str!("../fixtures/stake_steps.json");
const P: Variant = Variant::Production;

fn fixture() -> Value {
    serde_json::from_str(STEPS).unwrap()
}

fn hex32(v: &Value) -> Bytes32 {
    crate::team::crypto::from_hex_n(v.as_str().unwrap()).unwrap()
}

fn num(v: &Value) -> u128 {
    match v {
        Value::String(s) => s.parse().unwrap(),
        v => u128::from(v.as_u64().unwrap()),
    }
}

fn n<T: TryFrom<u128>>(v: &Value) -> T
where
    T::Error: std::fmt::Debug,
{
    T::try_from(num(v)).unwrap()
}

/// The fixture step's call as an [`Action`].
fn action(step: &Value) -> Action {
    let a = &step["args"];
    match step["circuit"].as_str().unwrap() {
        "stake" => {
            let forfeit = Forfeit::from_u8(n(&a["forfeit"])).unwrap();
            assert_eq!(n::<u8>(&a["mode"]), 0, "referee mode");
            Action::Stake(StakeTerms {
                id: hex32(&a["id"]),
                staker: hex32(&a["staker"]["bytes"]),
                referee: hex32(&a["referee"]),
                forfeit,
                forfeit_to: hex32(&a["forfeitTo"]["bytes"]),
                per_week: n(&a["perWeek"]),
                start: n(&a["start"]),
                weeks: n(&a["weeks"]),
                grace: n(&a["grace"]),
            })
        }
        "settle" => Action::Settle {
            id: hex32(&a["id"]),
            k: n(&a["k"]),
            met: a["met"].as_bool().unwrap(),
            referee_secret: hex32(&step["witness"]["referee"]),
        },
        "expire" => Action::Expire {
            id: hex32(&a["id"]),
            k: n(&a["k"]),
        },
        other => panic!("unknown circuit {other}"),
    }
}

fn contract_state(f: &Value, i: u64) -> ContractState<Db> {
    let hex = f["states"][i as usize].as_str().unwrap();
    tagged_deserialize(&crate::notary::from_hex(hex).unwrap()[..]).unwrap()
}

fn before(f: &Value, step: &Value) -> (StateValue<Db>, StakeLedger) {
    let cs = contract_state(f, step["before"].as_u64().unwrap());
    let data = cs.data.get_ref().clone();
    let st = StakeLedger::from_data(&data).unwrap();
    (data, st)
}

fn step_named<'a>(f: &'a Value, name: &str) -> &'a Value {
    f["steps"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["name"] == name)
        .unwrap_or_else(|| panic!("no step {name}"))
}

/// A deployed stake contract (Metis's operations and keys) with this ledger.
fn deployed(v: Variant, data: StateValue<Db>) -> ContractState<Db> {
    let mut cs = stake_contract(v).unwrap();
    cs.data = ChargedState::new(data);
    cs
}

/// Run a program on a ledger at a block time, as the node does.
fn run(data: &StateValue<Db>, program: &Program, block_time: u64) -> Result<StateValue<Db>> {
    let mut ctx = QueryContext::new(ChargedState::new(data.clone()), ContractAddress::default());
    ctx.call_context.tblock = Timestamp::from_secs(block_time);
    let res = ctx
        .query(program, None, &INITIAL_COST_MODEL)
        .map_err(|e| anyhow!("{e:?}"))?;
    Ok(res.context.state.get_ref().clone())
}

fn keys() -> Keys {
    Keys::derive(&[5; 32]).unwrap()
}

fn utxo(value: u128, n: u8) -> NightUtxo {
    NightUtxo {
        value,
        intent_hash: [n; 32],
        output_no: u32::from(n),
        ctime: 1_795_000_000,
        registered: true,
    }
}

/// Wallet NIGHT worth `values` funding a stake.
fn funding(values: &[u128]) -> Funding {
    let k = keys();
    Funding {
        inputs: values
            .iter()
            .enumerate()
            .map(|(i, v)| utxo(*v, i as u8 + 1).spend(k.night_verifying()))
            .collect(),
        change_to: k.address,
    }
}

/// The unproven transaction of `call` on a contract of build `v` with
/// ledger `data`; a stake is funded with exactly its total.
fn transaction(v: Variant, data: &StateValue<Db>, call: StakeCall) -> Result<Stx> {
    let mut rng = StdRng::seed_from_u64(7);
    let ttl = Timestamp::from_secs(call.block_time + 3600);
    let f = (call.night.into > 0).then(|| funding(&[call.night.into]));
    call_tx(
        &mut rng,
        "undeployed",
        &INITIAL_PARAMETERS,
        ContractAddress::default(),
        &deployed(v, data.clone()),
        call,
        f,
        ttl,
    )
}

fn ir(v: Variant, c: Circuit) -> zkir_v3::IrSource {
    tagged_deserialize(c.ir(v)).unwrap()
}

/// What the circuit sees of a proof preimage; the rest (binding input,
/// communication commitment, key location) differs per transaction.
fn witness_part(p: &ProofPreimage) -> impl PartialEq + std::fmt::Debug {
    (
        p.inputs.clone(),
        p.private_transcript.clone(),
        p.public_transcript_inputs.clone(),
        p.public_transcript_outputs.clone(),
    )
}

fn night_balance_of(stx: &Stx) -> std::collections::BTreeMap<u16, i128> {
    let tx: Unproven = Transaction::Standard(stx.clone());
    tx.balance(None)
        .unwrap()
        .into_iter()
        .filter(|((tt, _), _)| *tt == TokenType::Unshielded(NIGHT))
        .map(|((_, seg), v)| (seg, v))
        .collect()
}

#[test]
fn circuit_names_and_keys() {
    for v in Variant::ALL {
        for c in Circuit::ALL {
            assert_eq!(Circuit::from_name(c.name()), Some(c));
            assert_eq!(Circuit::from_key_name(c.key_name(v)), Some((v, c)));
            assert!(c.verifier_key(v).is_ok());
            assert!(tagged_deserialize::<zkir_v3::IrSource>(c.ir(v)).is_ok());
        }
    }
    // Same circuits, other constants: other keys.
    assert_ne!(
        Circuit::Settle.verifier(P),
        Circuit::Settle.verifier(Variant::DevnetShortWeek)
    );
    // No clash with the team's or the notary's key names.
    assert!(Circuit::from_key_name("stake").is_none());
    assert!(Circuit::from_key_name("notarize").is_none());
    assert!(crate::team::program::Circuit::from_name("habit_stake/stake").is_none());
}

/// The constructor's ledger is the compiled `initialState`'s, byte for byte.
#[test]
fn initial_state_is_the_compiled_constructors() {
    let f = fixture();
    assert!(stake_initial_state() == *contract_state(&f, 0).data.get_ref());
    assert_eq!(
        StakeLedger::from_data(&stake_initial_state()).unwrap(),
        StakeLedger::default()
    );
}

/// For every call of the JavaScript scenario, the Rust program built from
/// the decoded ledger before the call
/// 1. leaves the ledger exactly as the compiled JavaScript did,
/// 2. moves the NIGHT the JavaScript recorded (into / payouts),
/// 3. goes through the ledger into a proof preimage the compiled circuit
///    accepts, and that preimage is the JavaScript's, field for field,
/// 4. in a transaction whose unshielded offer balances NIGHT exactly.
#[test]
fn every_scenario_call_matches_the_compiled_contract() {
    let f = fixture();
    let steps = f["steps"].as_array().unwrap();
    assert!(steps.len() >= 9);
    let mut seen = std::collections::HashSet::new();
    for step in steps {
        let name = step["name"].as_str().unwrap();
        let time: u64 = n(&step["time"]);
        let (data, st) = before(&f, step);
        let after = contract_state(&f, step["after"].as_u64().unwrap());
        let call =
            stake_call(P, &st, &action(step), time).unwrap_or_else(|e| panic!("{name}: {e:#}"));
        assert_eq!(call.circuit.name(), step["circuit"].as_str().unwrap());
        seen.insert(call.circuit);

        // 1. The state transition.
        let ours = run(&data, &call.program, time).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!(
            ours == *after.data.get_ref(),
            "{name}: another resulting state"
        );
        assert_eq!(
            StakeLedger::from_data(&ours).unwrap(),
            StakeLedger::from_data(after.data.get_ref()).unwrap()
        );

        // 2. The NIGHT.
        let e = &step["effects"];
        assert_eq!(call.night.into, num(&e["into"]), "{name}");
        let claims: Vec<(Bytes32, u128)> = e["claims"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| (hex32(&c["to"]), num(&c["value"])))
            .collect();
        assert_eq!(call.night.payouts, claims, "{name}");

        // 3. The compiled circuit accepts the call, and it's the JS's.
        let circuit = call.circuit;
        let stx = transaction(P, &data, call).unwrap_or_else(|e| panic!("{name}: {e:#}"));
        let preimage = call_preimage(&stx);
        let checked = preimage.check(&ir(P, circuit));
        assert!(checked.is_ok(), "{name}: {checked:?}");
        let js: ProofPreimage = tagged_deserialize(
            &crate::notary::from_hex(step["preimage"].as_str().unwrap()).unwrap()[..],
        )
        .unwrap();
        assert!(
            js.check(&ir(P, circuit)).is_ok(),
            "{name}: the JS preimage itself"
        );
        assert_eq!(witness_part(&preimage), witness_part(&js), "{name}");

        // 4. NIGHT balances to zero in every section (a stake funded with
        //    exactly its total; payouts matched by their outputs).
        let bal = night_balance_of(&stx);
        assert!(bal.values().all(|v| *v == 0), "{name}: {bal:?}");
        let (g, fb) = tx::offer_sections(&stx);
        let moves = num(&e["into"]) > 0 || !claims.is_empty();
        assert_eq!(g || fb, moves, "{name}: an offer iff NIGHT moves");
    }
    assert_eq!(seen.len(), Circuit::ALL.len(), "every circuit is exercised");
}

/// The branches the scenario must cover.
#[test]
fn the_scenario_covers_the_branches() {
    let f = fixture();
    let flows = |name: &str| {
        let e = &step_named(&f, name)["effects"];
        (num(&e["into"]), e["claims"].as_array().unwrap().len())
    };
    assert_eq!(flows("settle A week 0 met"), (0, 1));
    assert_eq!(
        flows("settle A week 1 missed (to the forfeit address)"),
        (0, 1)
    );
    assert_eq!(flows("settle B week 1 missed (lock: no payout)"), (0, 0));
    assert_eq!(flows("expire B week 0"), (0, 1));
    let (data, _) = before(&f, step_named(&f, "settle M week 51 met, last second"));
    let st = StakeLedger::from_data(&data).unwrap();
    let m = st.stake(&[0x33; 32]).unwrap();
    assert_eq!((m.weeks, m.per_week), (52, u64::MAX));
}

/// A stake funded with more than its total gets the exact change back to
/// the wallet; underfunding, funding a payout, and an unfunded stake are
/// refused before anything is built.
#[test]
fn stake_offers_balance_exactly() {
    let f = fixture();
    let step = step_named(&f, "stake A (address, 3 weeks)");
    let (data, st) = before(&f, step);
    let time: u64 = n(&step["time"]);
    let call = stake_call(P, &st, &action(step), time).unwrap();
    assert_eq!(call.night.into, 7_500_000);
    let k = keys();
    let mut rng = StdRng::seed_from_u64(1);
    let build = |call: StakeCall, f: Option<Funding>, rng: &mut StdRng| {
        call_tx(
            rng,
            "undeployed",
            &INITIAL_PARAMETERS,
            ContractAddress::default(),
            &deployed(P, data.clone()),
            call,
            f,
            Timestamp::from_secs(time + 3600),
        )
    };
    // Two outputs worth 10 NIGHT: 2.5 back as change.
    let stx = build(
        call.clone(),
        Some(funding(&[6_000_000, 4_000_000])),
        &mut rng,
    )
    .unwrap();
    assert!(night_balance_of(&stx).values().all(|v| *v == 0));
    let intent = stx.intents.get(&1).unwrap();
    let offer = intent
        .guaranteed_unshielded_offer
        .as_ref()
        .or(intent.fallible_unshielded_offer.as_ref())
        .unwrap();
    assert_eq!(offer.inputs.len(), 2);
    let outs: Vec<_> = offer
        .outputs
        .iter()
        .map(|o| (o.value, o.owner, o.type_))
        .collect();
    assert_eq!(outs, vec![(2_500_000, k.address, NIGHT)]);
    // Signing covers the inputs: one signature per input.
    let signed = tx::sign(Transaction::Standard(stx), &k.ledger_signing(), &mut rng).unwrap();
    let Transaction::Standard(signed) = signed else {
        unreachable!()
    };
    let intent = signed.intents.get(&1).unwrap();
    let offer = intent
        .guaranteed_unshielded_offer
        .as_ref()
        .or(intent.fallible_unshielded_offer.as_ref())
        .unwrap();
    assert_eq!(offer.signatures.len(), 2);

    let short = build(call.clone(), Some(funding(&[7_499_999])), &mut rng).unwrap_err();
    assert!(short.to_string().contains("can't fund"), "{short:#}");
    let unfunded = build(call, None, &mut rng).unwrap_err();
    assert!(
        unfunded.to_string().contains("needs NIGHT inputs"),
        "{unfunded:#}"
    );

    let step = step_named(&f, "settle A week 0 met");
    let (data2, st2) = before(&f, step);
    let call = stake_call(P, &st2, &action(step), n(&step["time"])).unwrap();
    let err = call_tx(
        &mut rng,
        "undeployed",
        &INITIAL_PARAMETERS,
        ContractAddress::default(),
        &deployed(P, data2),
        call,
        Some(funding(&[1])),
        Timestamp::from_secs(time + 3600),
    )
    .unwrap_err();
    assert!(err.to_string().contains("takes no NIGHT"), "{err:#}");
}

fn refusal(st: &StakeLedger, action: &Action, time: u64) -> String {
    format!("{:#}", stake_call(P, st, action, time).unwrap_err())
}

/// The builder refuses what the contract would, with its message.
#[test]
fn the_builder_refuses_what_the_contract_would() {
    let f = fixture();
    // After the whole scenario.
    let last = f["states"].as_array().unwrap().len() as u64 - 1;
    let st = StakeLedger::from_data(contract_state(&f, last).data.get_ref()).unwrap();
    let a = *st.stake(&[0x11; 32]).unwrap();
    let secret = [0xbb; 32];
    let settle = |k: u8| Action::Settle {
        id: [0x11; 32],
        k,
        met: true,
        referee_secret: secret,
    };
    let t = a.week_end(P, 0).unwrap() + 10;
    assert!(refusal(&st, &settle(0), t).contains("week already settled"));
    assert!(refusal(&st, &settle(3), t).contains("no such week"));
    let unknown = Action::Expire {
        id: [0x99; 32],
        k: 0,
    };
    assert!(refusal(&st, &unknown, t).contains("no such stake"));

    // A fresh stake: settle too early, too late, by someone else; expire
    // too early.
    let step = step_named(&f, "settle A week 0 met");
    let (_, st) = before(&f, step);
    let end = a.week_end(P, 0).unwrap();
    let grace_end = a.grace_end(P, 0).unwrap();
    assert!(refusal(&st, &settle(0), end - 1).contains("week not over (in 1 s)"));
    assert!(refusal(&st, &settle(0), grace_end).contains("grace period over"));
    let wrong = Action::Settle {
        id: [0x11; 32],
        k: 0,
        met: true,
        referee_secret: [0xbc; 32],
    };
    assert!(refusal(&st, &wrong, end).contains("not the referee"));
    let expire = Action::Expire {
        id: [0x11; 32],
        k: 0,
    };
    assert!(refusal(&st, &expire, grace_end - 1).contains("grace period not over"));
    assert!(stake_call(P, &st, &expire, grace_end).is_ok());

    // stake's validations.
    let s = step_named(&f, "stake A (address, 3 weeks)");
    let (_, empty) = before(&f, s);
    let Action::Stake(terms) = action(s) else {
        unreachable!()
    };
    let time: u64 = n(&s["time"]);
    let bad = |edit: &dyn Fn(&mut StakeTerms)| {
        let mut t = terms;
        edit(&mut t);
        refusal(&empty, &Action::Stake(t), time)
    };
    assert!(bad(&|t| t.id = ZERO).contains("zero stake id"));
    assert!(bad(&|t| t.referee = ZERO).contains("zero referee"));
    assert!(bad(&|t| t.staker = ZERO).contains("zero staker address"));
    assert!(bad(&|t| t.forfeit_to = ZERO).contains("zero forfeit address"));
    assert!(bad(&|t| t.forfeit = Forfeit::Lock).contains("forfeit address given with lock"));
    assert!(bad(&|t| t.per_week = 0).contains("zero amount"));
    assert!(bad(&|t| t.weeks = 0).contains("weeks must be 1..52"));
    assert!(bad(&|t| t.weeks = 53).contains("weeks must be 1..52"));
    assert!(bad(&|t| t.grace = 3599).contains("grace out of range"));
    assert!(bad(&|t| t.grace = MAX_GRACE_SECS + 1).contains("grace out of range"));
    assert!(bad(&|t| t.start = MAX_START + 1).contains("start out of range"));
    assert!(bad(&|t| t.start = time + MAX_LEAD_SECS + 1).contains("start too far ahead"));
    assert!(bad(&|t| t.start = time - P.week_secs()).contains("first week already over"));
    let taken = refusal(&st, &Action::Stake(terms), time);
    assert!(taken.contains("stake id taken"), "{taken}");
}

/// A witness that returns another secret than the program was built for:
/// the circuit refuses the preimage. So does a program that drifted.
#[test]
fn wrong_witnesses_and_drifted_programs_fail_the_circuit() {
    let f = fixture();
    let step = step_named(&f, "settle A week 1 missed (to the forfeit address)");
    let (data, st) = before(&f, step);
    let time: u64 = n(&step["time"]);
    let mut call = stake_call(P, &st, &action(step), time).unwrap();
    call.private_outputs[0] = AlignedValue::from([0x99u8; 32]);
    let stx = transaction(P, &data, call).unwrap();
    assert!(call_preimage(&stx).check(&ir(P, Circuit::Settle)).is_err());

    // A payout of another amount: the ledger would take it (the offer
    // matches), the circuit doesn't.
    let mut call = stake_call(P, &st, &action(step), time).unwrap();
    let amount = cell(AlignedValue::from(2_500_000u128)).unwrap();
    let at = call
        .program
        .iter()
        .position(|op| matches!(op, Op::Push { storage: false, value } if *value == amount))
        .unwrap();
    call.program[at] = Op::Push {
        storage: false,
        value: cell(AlignedValue::from(2_500_001u128)).unwrap(),
    };
    call.night.payouts[0].1 = 2_500_001;
    // The contract has the NIGHT; only the circuit can tell.
    let stx = transaction(P, &data, call).unwrap();
    assert!(call_preimage(&stx).check(&ir(P, Circuit::Settle)).is_err());

    // The production program proven against the devnet circuit: refused.
    let call = stake_call(P, &st, &action(step), time).unwrap();
    let stx = transaction(P, &data, call).unwrap();
    assert!(
        call_preimage(&stx)
            .check(&ir(Variant::DevnetShortWeek, Circuit::Settle))
            .is_err()
    );
}

/// The devnet build's constants are the ones compiled into its circuits: a
/// stake, a settle after 180 s and an expire after the 240 s grace pass its
/// circuits, and are refused one second early.
#[test]
fn the_devnet_build_has_short_weeks() {
    const D: Variant = Variant::DevnetShortWeek;
    assert_eq!((D.week_secs(), D.min_grace_secs()), (180, 240));
    let t0 = 1_795_300_000u64;
    let secret = [0x42; 32];
    let id = [0x77; 32];
    let terms = StakeTerms {
        id,
        staker: keys().address.0.0,
        referee: referee_id(&secret),
        forfeit: Forfeit::Address,
        forfeit_to: [0xc1; 32],
        per_week: 1_000_000,
        start: t0,
        weeks: 3,
        grace: 240,
    };
    let mut data = stake_initial_state();
    let mut st = StakeLedger::default();
    let mut step = |action: Action, time: u64| {
        let call = stake_call(D, &st, &action, time).unwrap();
        let c = call.circuit;
        let next = run(&data, &call.program, time).unwrap();
        let stx = transaction(D, &data, call).unwrap();
        let checked = call_preimage(&stx).check(&ir(D, c));
        assert!(checked.is_ok(), "{c:?}: {checked:?}");
        assert!(night_balance_of(&stx).values().all(|v| *v == 0));
        data = next;
        st = StakeLedger::from_data(&data).unwrap();
        st.clone()
    };
    step(Action::Stake(terms), t0);
    let settle = Action::Settle {
        id,
        k: 0,
        met: true,
        referee_secret: secret,
    };
    let before_settle = StakeLedger::from_data(
        &run(
            &stake_initial_state(),
            &stake_call(D, &StakeLedger::default(), &Action::Stake(terms), t0)
                .unwrap()
                .program,
            t0,
        )
        .unwrap(),
    )
    .unwrap();
    assert!(stake_call(D, &before_settle, &settle, t0 + 179).is_err());
    let st1 = step(settle, t0 + 180);
    assert_eq!(st1.outcome(&id, 0), Some(Outcome::Met));
    let missed = Action::Settle {
        id,
        k: 1,
        met: false,
        referee_secret: secret,
    };
    let st2 = step(missed, t0 + 360 + 239);
    assert_eq!(st2.outcome(&id, 1), Some(Outcome::Missed));
    let expire = Action::Expire { id, k: 2 };
    assert!(stake_call(D, &st2, &expire, t0 + 540 + 239).is_err());
    let st3 = step(expire, t0 + 540 + 240);
    assert_eq!(st3.outcome(&id, 2), Some(Outcome::Expired));
    assert_eq!(st3.held(&id), Some((0, 0)));
    // The devnet build is refused off the devnet.
    assert!(D.check_network("preview").is_err());
    assert!(D.check_network("undeployed").is_ok());
    assert!(P.check_network("preview").is_ok());
}

/// The pre-stake check: a final authority and exactly the compiled keys.
#[test]
fn only_final_contracts_with_the_compiled_keys_are_used() {
    let cs = stake_contract(P).unwrap();
    assert!(check_contract(P, &cs).is_ok());
    assert!(authority_is_final(&cs.maintenance_authority));
    // The other build's keys.
    let err = check_contract(Variant::DevnetShortWeek, &cs).unwrap_err();
    assert!(
        format!("{err:#}").contains("verifier key differs"),
        "{err:#}"
    );
    // A maintenance committee could replace `settle` and drain the stakes.
    let key = midnight_base_crypto::schnorr::SigningKey::from_bytes(&[7u8; 32]).unwrap();
    let mut maintained = cs.clone();
    maintained.maintenance_authority = ContractMaintenanceAuthority {
        committee: vec![ContractMaintenanceVerifyingKey::Schnorr(
            key.verifying_key(),
        )],
        threshold: 1,
        counter: 0,
    };
    let err = check_contract(P, &maintained).unwrap_err();
    assert!(
        format!("{err:#}").contains("maintenance authority isn't empty"),
        "{err:#}"
    );
    // Threshold 0: anyone could update it.
    let mut open = cs.clone();
    open.maintenance_authority.threshold = 0;
    assert!(check_contract(P, &open).is_err());
    // An extra or a missing entry point.
    let mut extra = cs.clone();
    extra.operations = extra.operations.insert(
        EntryPointBuf(b"drain".to_vec()),
        compiled(P, Circuit::Settle).unwrap(),
    );
    assert!(format!("{:#}", check_contract(P, &extra).unwrap_err()).contains("`drain`"));
    let mut missing = cs.clone();
    missing.operations = missing.operations.remove(&entry_point(Circuit::Expire));
    assert!(format!("{:#}", check_contract(P, &missing).unwrap_err()).contains("no `expire`"));
    // And a call refuses to be built on such a contract.
    let terms = StakeTerms {
        id: [1; 32],
        staker: [2; 32],
        referee: [3; 32],
        forfeit: Forfeit::Lock,
        forfeit_to: ZERO,
        per_week: 1,
        start: 1_795_300_000,
        weeks: 1,
        grace: 3600,
    };
    let call = stake_call(
        P,
        &StakeLedger::default(),
        &Action::Stake(terms),
        1_795_300_000,
    )
    .unwrap();
    let err = call_tx(
        &mut StdRng::seed_from_u64(1),
        "undeployed",
        &INITIAL_PARAMETERS,
        ContractAddress::default(),
        &maintained,
        call,
        Some(funding(&[1])),
        Timestamp::from_secs(1_795_303_600),
    )
    .unwrap_err();
    assert!(format!("{err:#}").contains("maintenance authority isn't empty"));
    assert_eq!(night_balance(&cs), 0);
}
