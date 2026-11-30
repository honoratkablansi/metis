//! Drift tests: every program against the compiled circuits and against
//! what the compiled JavaScript does for the same calls
//! (`src/team/fixtures/team_steps.json`, from `midnight/team/test/fixtures.mjs`).

use super::*;
use crate::native::tx::call_preimage;
use crate::team::contract::{Bytes32, TeamState};
use crate::team::crypto::from_hex_n;
use midnight_ledger_v9::structure::INITIAL_PARAMETERS;
use midnight_onchain_runtime::context::QueryContext;
use midnight_onchain_runtime::cost_model::INITIAL_COST_MODEL;
use midnight_onchain_runtime::state::ChargedState;
use midnight_serialize::{tagged_deserialize, tagged_serialize};
use midnight_transient_crypto::proofs::ProofPreimage;
use rand::SeedableRng as _;
use serde_json::Value;

const STEPS: &str = include_str!("../fixtures/team_steps.json");

fn fixture() -> Value {
    serde_json::from_str(STEPS).unwrap()
}

fn hex32(v: &Value) -> Bytes32 {
    from_hex_n(v.as_str().unwrap()).unwrap()
}

fn num(v: &Value) -> u64 {
    match v {
        Value::String(s) => s.parse().unwrap(),
        v => v.as_u64().unwrap(),
    }
}

fn genesis(f: &Value) -> TeamGenesis {
    let c = &f["constructor"];
    TeamGenesis {
        policy: hex32(&c["policy"]),
        first_lead: hex32(&c["first_lead"]),
        first_next: hex32(&c["first_next"]),
        first_identity: hex32(&c["first_identity"]),
        payer: hex32(&c["payer"]),
        inactive_secs: num(&c["inactive"]),
        notice_secs: num(&c["notice"]),
        anon_daily_limit: u8::try_from(num(&c["anon_daily_limit"])).unwrap(),
    }
}

fn proposal(v: &Value) -> Proposal {
    Proposal {
        kind: ProposalKind::from_u8(v["kind"].as_u64().unwrap() as u8).unwrap(),
        a: hex32(&v["a"]),
        b: hex32(&v["b"]),
        c: hex32(&v["c"]),
        inactive_secs: num(&v["inactive_secs"]),
        notice_secs: num(&v["notice_secs"]),
        nonce: hex32(&v["nonce"]),
    }
}

/// The state the fixture's `anon_path` witness was taken from: the state
/// before the call, except for the post made with a path from before the
/// last addition.
fn path_state(f: &Value, step: &Value) -> TeamState {
    let name = step["name"].as_str().unwrap();
    let at = if name.contains("path from before N4") {
        step_named(f, "add_anon_member N4 by E")
    } else {
        step
    };
    before(f, at).1
}

/// The fixture step's call as an [`Action`]; an `anon_path` witness is
/// computed from the decoded tree ([`TeamState::anon_path`]).
fn action(f: &Value, step: &Value) -> Action {
    let a = &step["args"];
    let w = &step["witness"];
    let lead = || hex32(&w["lead"]);
    let next = || hex32(&w["next"]);
    match step["circuit"].as_str().unwrap() {
        "propose" => Action::Propose {
            proposal: proposal(&a[0]),
            now: num(&a[1]),
            lead_secret: lead(),
        },
        "approve" => Action::Approve {
            proposal: proposal(&a[0]),
            now: num(&a[1]),
            lead_secret: lead(),
        },
        "adopt" => Action::Adopt {
            proposal: proposal(&a[0]),
        },
        "adopt_inactive_start" => Action::AdoptInactiveStart {
            proposal: proposal(&a[0]),
            now: num(&a[1]),
        },
        "adopt_inactive_finish" => Action::AdoptInactiveFinish {
            proposal: proposal(&a[0]),
        },
        "check_in" => Action::CheckIn {
            now: num(&a[0]),
            lead_secret: lead(),
        },
        "rotate_lead" => Action::RotateLead {
            old_id: hex32(&a[0]),
            new_id: hex32(&a[1]),
            new_next: hex32(&a[2]),
            next_secret: next(),
        },
        "rotate_member" => Action::RotateMember {
            old_id: hex32(&a[0]),
            new_id: hex32(&a[1]),
            new_next: hex32(&a[2]),
            next_secret: next(),
        },
        "add_member" => Action::AddMember {
            id: hex32(&a[0]),
            next: hex32(&a[1]),
            identity: hex32(&a[2]),
            lead_secret: lead(),
        },
        "remove_member" => Action::RemoveMember {
            id: hex32(&a[0]),
            lead_secret: lead(),
        },
        "anchor_batch" => Action::AnchorBatch {
            root: hex32(&a[0]),
            payer_secret: hex32(&w["payer"]),
        },
        "add_anon_member" => Action::AddAnonMember {
            leaf: hex32(&a[0]),
            lead_secret: lead(),
        },
        "remove_anon_member" => Action::RemoveAnonMember {
            index: num(&a[0]),
            lead_secret: lead(),
        },
        "set_anon_limit" => Action::SetAnonLimit {
            limit: u8::try_from(num(&a[0])).unwrap(),
            seq: num(&a[1]),
        },
        "anchor_anon" => {
            let anon_secret = hex32(&w["anon"]);
            let path = path_state(f, step)
                .anon_path(&anon_leaf(&anon_secret))
                .unwrap();
            Action::AnchorAnon {
                event_id: hex32(&a[0]),
                day: u32::try_from(num(&a[1])).unwrap(),
                k: u8::try_from(num(&a[2])).unwrap(),
                anon_secret,
                path,
            }
        }
        other => panic!("unknown circuit {other}"),
    }
}

fn contract_state(f: &Value, n: u64) -> ContractState<Db> {
    let hex = f["states"][n as usize].as_str().unwrap();
    tagged_deserialize(&crate::notary::from_hex(hex).unwrap()[..]).unwrap()
}

/// A deployed team contract (Metis's operations and keys) with this ledger.
fn deployed(f: &Value, data: StateValue<Db>) -> ContractState<Db> {
    let mut cs = team_contract_with(&genesis(f), &Circuit::ALL).unwrap();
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

/// The unproven transaction of `call` on a contract with ledger `data`.
fn transaction(f: &Value, data: &StateValue<Db>, call: TeamCall) -> Result<Stx> {
    let mut rng = StdRng::seed_from_u64(7);
    let ttl = Timestamp::from_secs(call.block_time + 3600);
    call_tx(
        &mut rng,
        "undeployed",
        &INITIAL_PARAMETERS,
        ContractAddress::default(),
        &deployed(f, data.clone()),
        call,
        ttl,
    )
}

fn ir(c: Circuit) -> zkir_v3::IrSource {
    tagged_deserialize(c.ir()).unwrap()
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

fn step_named<'a>(f: &'a Value, name: &str) -> &'a Value {
    f["steps"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["name"] == name)
        .unwrap_or_else(|| panic!("no step {name}"))
}

fn before(f: &Value, step: &Value) -> (StateValue<Db>, TeamState) {
    let cs = contract_state(f, step["before"].as_u64().unwrap());
    let data = cs.data.get_ref().clone();
    let st = TeamState::from_data(&data).unwrap();
    (data, st)
}

#[test]
fn circuit_names_and_keys() {
    for c in Circuit::ALL {
        assert_eq!(Circuit::from_name(c.name()), Some(c));
        assert!(c.verifier_key().is_ok(), "{}", c.name());
        assert!(
            tagged_deserialize::<zkir_v3::IrSource>(c.ir()).is_ok(),
            "{}",
            c.name()
        );
    }
    assert_eq!(Circuit::from_name("notarize"), None);
}

/// The constructor's ledger is the compiled `initialState`'s, byte for byte.
#[test]
fn initial_state_is_the_compiled_constructors() {
    let f = fixture();
    let js = contract_state(&f, 0);
    assert!(team_initial_state(&genesis(&f)).unwrap() == *js.data.get_ref());
    // The constructor's checks.
    let g = genesis(&f);
    let short = TeamGenesis {
        inactive_secs: MIN_INACTIVE_SECS - 1,
        ..g
    };
    assert!(
        team_initial_state(&short)
            .unwrap_err()
            .to_string()
            .contains("inactive_secs below minimum")
    );
    let short = TeamGenesis {
        notice_secs: MIN_NOTICE_SECS - 1,
        ..g
    };
    assert!(
        team_initial_state(&short)
            .unwrap_err()
            .to_string()
            .contains("notice_secs below minimum")
    );
    let zero = TeamGenesis {
        first_lead: ZERO,
        ..g
    };
    assert!(
        team_initial_state(&zero)
            .unwrap_err()
            .to_string()
            .contains("zero lead id")
    );
}

/// The heart of it: for every call of the JavaScript scenario, the Rust
/// program built from the decoded state before the call
/// 1. leaves the ledger exactly as the compiled JavaScript did,
/// 2. goes through the ledger into a proof preimage the compiled circuit
///    accepts,
/// 3. and that preimage is, field element for field element, the one the
///    JavaScript's proof data makes (inputs, witness results, transcript).
#[test]
fn every_scenario_call_matches_the_compiled_contract() {
    let f = fixture();
    let steps = f["steps"].as_array().unwrap();
    assert!(steps.len() > 70);
    let mut seen = std::collections::HashSet::new();
    for step in steps {
        let name = step["name"].as_str().unwrap();
        let time = num(&step["time"]);
        let (data, st) = before(&f, step);
        let after = contract_state(&f, step["after"].as_u64().unwrap());
        let call =
            team_call(&st, &action(&f, step), time).unwrap_or_else(|e| panic!("{name}: {e:#}"));
        assert_eq!(call.circuit.name(), step["circuit"].as_str().unwrap());
        seen.insert(call.circuit);

        // 1. The state transition.
        let ours = run(&data, &call.program, time).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!(
            ours == *after.data.get_ref(),
            "{name}: another resulting state"
        );
        assert_eq!(
            TeamState::from_data(&ours).unwrap(),
            TeamState::from_data(after.data.get_ref()).unwrap()
        );

        // 2. The compiled circuit accepts the call.
        let circuit = call.circuit;
        let stx = transaction(&f, &data, call).unwrap_or_else(|e| panic!("{name}: {e:#}"));
        let preimage = call_preimage(&stx);
        let checked = preimage.check(&ir(circuit));
        assert!(checked.is_ok(), "{name}: {checked:?}");

        // 3. The same preimage as the JavaScript's.
        let js: ProofPreimage = tagged_deserialize(
            &crate::notary::from_hex(step["preimage"].as_str().unwrap()).unwrap()[..],
        )
        .unwrap();
        assert!(
            js.check(&ir(circuit)).is_ok(),
            "{name}: the JS preimage itself"
        );
        assert_eq!(witness_part(&preimage), witness_part(&js), "{name}");
    }
    assert_eq!(seen.len(), Circuit::ALL.len(), "every circuit is exercised");
}

/// The branches the scenario must cover (the test above runs them all).
#[test]
fn the_scenario_covers_the_branches() {
    let f = fixture();
    let kind_of = |name: &str| proposal(&step_named(&f, name)["args"][0]).kind;
    assert_eq!(
        kind_of("set_policy (3 leads): adopt"),
        ProposalKind::SetPolicy
    );
    assert_eq!(kind_of("add_lead B (1 lead): adopt"), ProposalKind::AddLead);
    assert_eq!(kind_of("remove_lead C: adopt"), ProposalKind::RemoveLead);
    assert_eq!(kind_of("prune: adopt"), ProposalKind::Prune);
    let leads_before = |name: &str| before(&f, step_named(&f, name)).1.lead_count();
    assert_eq!(leads_before("add_lead B (1 lead): adopt"), 1);
    assert_eq!(leads_before("add_lead I (6 leads): adopt"), 6);
    // Approved by the second of three leads.
    let s = step_named(&f, "set_policy (3 leads): approve 2/3");
    assert_eq!(s["circuit"], "approve");
    assert_eq!(leads_before("set_policy (3 leads): approve 2/3"), 3);
    // Proposing an already proposed change (its approvals set exists).
    let again = step_named(&f, "prune: propose again");
    assert_eq!(again["circuit"], "propose");
    let p = proposal(&again["args"][0]);
    assert!(before(&f, again).1.approvals.contains_key(&p.hash()));
    // A lead added into a slot emptied by a removal.
    let st = before(
        &f,
        step_named(&f, "add_lead D (2 leads, reuses a slot): adopt"),
    )
    .1;
    assert_eq!(st.leads[2], ZERO);
}

fn call_for(f: &Value, name: &str) -> (StateValue<Db>, TeamState, Action, u64) {
    let step = step_named(f, name);
    let (data, st) = before(f, step);
    (data, st, action(f, step), num(&step["time"]))
}

/// A witness that returns another secret than the one the program was built
/// for: the circuit refuses the preimage (the lead id doesn't match).
#[test]
fn a_wrong_witness_secret_fails_the_circuit() {
    let f = fixture();
    for name in [
        "set_policy (3 leads): approve 2/3",
        "rotate_lead C",
        "anchor_batch by the new payer",
        "add_anon_member N1 by A",
        "anchor_anon N2 k=1",
    ] {
        let (data, st, action, time) = call_for(&f, name);
        let mut call = team_call(&st, &action, time).unwrap();
        let circuit = call.circuit;
        call.private_outputs[0] = AlignedValue::from([0x99u8; 32]);
        let stx = transaction(&f, &data, call).unwrap();
        assert!(call_preimage(&stx).check(&ir(circuit)).is_err(), "{name}");
    }
}

/// A program that drifted from the circuit (another increment, a skipped
/// approval check) is refused too.
#[test]
fn a_drifted_program_fails_the_circuit() {
    let f = fixture();
    let (data, st, action, time) = call_for(&f, "remove_member M2 by C");
    let mut call = team_call(&st, &action, time).unwrap();
    let at = call
        .program
        .iter()
        .position(|op| matches!(op, Op::Addi { .. }))
        .unwrap();
    call.program[at] = Op::Addi { immediate: 2 };
    let stx = transaction(&f, &data, call).unwrap();
    assert!(
        call_preimage(&stx)
            .check(&ir(Circuit::RemoveMember))
            .is_err()
    );

    // adopt checking the first lead's approval twice instead of the third
    // lead's: the ledger accepts it (A did approve), the circuit doesn't.
    let (data, st, action, time) = call_for(&f, "set_policy (3 leads): adopt");
    let mut call = team_call(&st, &action, time).unwrap();
    let last_member = call
        .program
        .iter()
        .rposition(|op| matches!(op, Op::Member))
        .unwrap();
    // dup, idx, push key, member, popeq
    call.program[last_member - 1] = Op::Push {
        storage: false,
        value: cell(AlignedValue::from(st.leads[0])).unwrap(),
    };
    let stx = transaction(&f, &data, call).unwrap();
    assert!(call_preimage(&stx).check(&ir(Circuit::Adopt)).is_err());
}

/// The builder refuses what the contract would refuse, with its message.
#[test]
fn refuses_what_the_contract_refuses() {
    let f = fixture();
    let refused = |st: &TeamState, a: &Action, t: u64, msg: &str| {
        let err = team_call(st, a, t).unwrap_err().to_string();
        assert!(err.contains(msg), "{err} (wanted {msg})");
    };
    let (_, st, action, time) = call_for(&f, "set_policy (3 leads): approve 2/3");
    let Action::Approve {
        proposal: p, now, ..
    } = action
    else {
        panic!()
    };
    // Not a lead.
    refused(
        &st,
        &Action::Approve {
            proposal: p,
            now,
            lead_secret: [0x99; 32],
        },
        time,
        "not a lead",
    );
    // `now` checks.
    let lead_secret = [0x20; 32];
    refused(
        &st,
        &Action::CheckIn {
            now: time + 1,
            lead_secret,
        },
        time,
        "now is in the future",
    );
    refused(
        &st,
        &Action::CheckIn {
            now: time - 3600,
            lead_secret,
        },
        time,
        "now is too old",
    );
    assert!(
        team_call(
            &st,
            &Action::CheckIn {
                now: time - 3599,
                lead_secret
            },
            time
        )
        .is_ok()
    );
    // Adopting before the last lead approved.
    refused(
        &st,
        &Action::Adopt { proposal: p },
        time,
        "missing approval",
    );
    // Not proposed / remove_inactive through adopt.
    let other = Proposal {
        nonce: [0xfe; 32],
        ..p
    };
    refused(
        &st,
        &Action::Adopt { proposal: other },
        time,
        "not proposed",
    );
    refused(
        &st,
        &Action::Approve {
            proposal: other,
            now,
            lead_secret,
        },
        time,
        "not proposed",
    );
    let ri = Proposal::remove_inactive(st.leads[0], [1; 32]);
    refused(
        &st,
        &Action::AdoptInactiveStart {
            proposal: ri,
            now: time,
        },
        time,
        "not proposed",
    );

    // Already adopted.
    let (_, st, action, time) = call_for(&f, "prune: propose");
    let Action::Propose {
        lead_secret, now, ..
    } = action
    else {
        panic!()
    };
    let adopted = proposal(&step_named(&f, "set_policy (3 leads): adopt")["args"][0]);
    refused(
        &st,
        &Action::Propose {
            proposal: adopted,
            now,
            lead_secret,
        },
        time,
        "already adopted",
    );
    refused(
        &st,
        &Action::Adopt { proposal: adopted },
        time,
        "already adopted",
    );

    // Inactive removal too early, and finishing before the deadline.
    let (_, st, action, time) = call_for(&f, "adopt_inactive_start B");
    refused(&st, &action, time - 2 * 86_400, "now is in the future");
    let Action::AdoptInactiveStart { proposal: rm, .. } = action else {
        panic!()
    };
    let early = time - 30 * 86_400;
    refused(
        &st,
        &Action::AdoptInactiveStart {
            proposal: rm,
            now: early,
        },
        early,
        "lead not inactive long enough",
    );
    let (_, st, action, _) = call_for(&f, "adopt_inactive_finish B");
    let deadline = st.notices.values().next().unwrap().deadline;
    refused(&st, &action, deadline - 1, "notice period not over");
    assert!(team_call(&st, &action, deadline).is_ok());

    // Rotation with the current secret instead of the next one.
    let (_, st, action, time) = call_for(&f, "rotate_lead C");
    let Action::RotateLead {
        old_id, new_next, ..
    } = action
    else {
        panic!()
    };
    let current = [0x30; 32];
    let thief = Action::RotateLead {
        old_id,
        new_id: lead_id(&current),
        new_next,
        next_secret: current,
    };
    refused(&st, &thief, time, "wrong next secret");

    // The fee payer only; no anchoring twice.
    let (_, st, _, time) = call_for(&f, "anchor_batch by the new payer");
    refused(
        &st,
        &Action::AnchorBatch {
            root: [1; 32],
            payer_secret: [0xee; 32],
        },
        time,
        "not the payer",
    );
    let st = TeamState::from_data(
        contract_state(
            &f,
            step_named(&f, "anchor_batch by the new payer")["after"]
                .as_u64()
                .unwrap(),
        )
        .data
        .get_ref(),
    )
    .unwrap();
    refused(
        &st,
        &Action::AnchorBatch {
            root: [0x77; 32],
            payer_secret: [0xef; 32],
        },
        time,
        "already anchored",
    );

    // An eighth lead.
    let last = step_named(&f, "add_lead I (6 leads): adopt");
    let st = TeamState::from_data(
        contract_state(&f, last["after"].as_u64().unwrap())
            .data
            .get_ref(),
    )
    .unwrap();
    let mut seven = st.clone();
    let p = Proposal::add_lead([0x42; 32], [0x43; 32], [0x44; 32], [0x45; 32]);
    seven
        .approvals
        .insert(p.hash(), st.current_leads().copied().collect());
    refused(
        &seven,
        &Action::Adopt { proposal: p },
        num(&last["time"]),
        "at most 7 leads",
    );
}

fn state_after(f: &Value, name: &str) -> TeamState {
    let n = step_named(f, name)["after"].as_u64().unwrap();
    TeamState::from_data(contract_state(f, n).data.get_ref()).unwrap()
}

/// What the anonymous-mode scenario must cover (the drift test above runs
/// it): a post with a path from an older root, one after a removal, and one
/// with the limit raised.
#[test]
fn the_scenario_covers_the_anon_branches() {
    let f = fixture();
    // The stale path's root is no longer the current root, yet accepted.
    let step = step_named(&f, "anchor_anon N3 k=0 (path from before N4)");
    let (_, st) = before(&f, step);
    let Action::AnchorAnon { path, .. } = action(&f, step) else {
        panic!()
    };
    assert_ne!(Some(path.root()), st.anon_tree.root());
    assert!(st.anon_roots.contains(&path.root()));
    // A removal in the middle of the used slots.
    let st = before(&f, step_named(&f, "remove_anon_member slot 1 (N2) by F")).1;
    assert!(st.anon_size > 2);
    // k = 2 needs the raised limit.
    let step = step_named(&f, "anchor_anon N3 k=2");
    assert_eq!(before(&f, step).1.anon_limit, 3);
}

/// The builder refuses what the anonymous-mode circuits refuse.
#[test]
fn refuses_what_the_anon_circuits_refuse() {
    let f = fixture();
    let refused = |st: &TeamState, a: &Action, t: u64, msg: &str| {
        let err = team_call(st, a, t).unwrap_err().to_string();
        assert!(err.contains(msg), "{err} (wanted {msg})");
    };

    // add_anon_member: a lead, a non-zero leaf, room in the tree.
    let (_, st, action, time) = call_for(&f, "add_anon_member N1 by A");
    let Action::AddAnonMember { leaf, lead_secret } = action else {
        panic!()
    };
    let not_lead = Action::AddAnonMember {
        leaf,
        lead_secret: [0xc1; 32],
    };
    refused(&st, &not_lead, time, "not a lead");
    let zero = Action::AddAnonMember {
        leaf: ZERO,
        lead_secret,
    };
    refused(&st, &zero, time, "zero leaf");
    let full = TeamState {
        anon_first_free: 1 << 16,
        ..st.clone()
    };
    refused(&full, &action, time, "anonymous member tree full");
    let almost = TeamState {
        anon_first_free: (1 << 16) - 1,
        ..st
    };
    assert!(team_call(&almost, &action, time).is_ok());

    // remove_anon_member: a lead, a used slot.
    let (_, st, action, time) = call_for(&f, "remove_anon_member slot 1 (N2) by F");
    let Action::RemoveAnonMember { lead_secret, .. } = action else {
        panic!()
    };
    let past_end = Action::RemoveAnonMember {
        index: st.anon_size,
        lead_secret,
    };
    refused(&st, &past_end, time, "no such slot");
    let not_lead = Action::RemoveAnonMember {
        index: 0,
        lead_secret: [0xc1; 32],
    };
    refused(&st, &not_lead, time, "not a lead");

    // set_anon_limit: adopted, and newer than the last change.
    let (_, st, _, time) = call_for(&f, "set_anon_limit 3 seq 1");
    let other = Action::SetAnonLimit { limit: 4, seq: 1 };
    refused(&st, &other, time, "change not adopted");
    let applied = state_after(&f, "set_anon_limit 3 seq 1");
    let again = Action::SetAnonLimit { limit: 3, seq: 1 };
    refused(&applied, &again, time, "stale change");

    // anchor_anon: today, below the limit, a member, a fresh (day, k) and a
    // fresh event id.
    let step = step_named(&f, "anchor_anon N1 k=1");
    let (_, st, action, time) = call_for(&f, "anchor_anon N1 k=1");
    let Action::AnchorAnon {
        event_id,
        day,
        anon_secret,
        path,
        ..
    } = action.clone()
    else {
        panic!()
    };
    let post = |event_id: Bytes32, day: u32, k: u8, path: MerklePath<Bytes32>| Action::AnchorAnon {
        event_id,
        day,
        k,
        anon_secret,
        path,
    };
    let start = u64::from(day) * crate::team::contract::DAY_SECS;
    refused(&st, &action, start - 1, "day is in the future");
    refused(
        &st,
        &action,
        start + crate::team::contract::DAY_SECS,
        "day is over",
    );
    assert!(team_call(&st, &action, start).is_ok());
    refused(
        &st,
        &post(event_id, day, st.anon_limit, path.clone()),
        time,
        "daily limit reached",
    );
    // The same (secret, day, k) as the first post.
    refused(
        &st,
        &post([0x99; 32], day, 0, path.clone()),
        time,
        "already posted with this k today",
    );
    refused(
        &st,
        &post([0x81; 32], day, 1, path.clone()),
        time,
        "already anchored",
    );
    // Another secret with N1's path: its leaf isn't in the tree.
    let thief = Action::AnchorAnon {
        event_id,
        day,
        k: 1,
        anon_secret: [0xcf; 32],
        path: path.clone(),
    };
    refused(&st, &thief, time, "not an anonymous member");
    let mut short = path.clone();
    short.path.pop();
    refused(&st, &post(event_id, day, 1, short), time, "16 levels");
    assert_eq!(num(&step["args"][2]), 1);

    // A removed member, with the path it had: that root is forgotten.
    let removed = state_after(&f, "remove_anon_member slot 1 (N2) by F");
    let n2 = [0xc2; 32];
    let old = before(&f, step_named(&f, "remove_anon_member slot 1 (N2) by F"))
        .1
        .anon_path(&anon_leaf(&n2))
        .unwrap();
    let next_day = step_named(&f, "anchor_anon N1 k=0 next day, after the removal");
    let t = num(&next_day["time"]);
    let late = Action::AnchorAnon {
        event_id: [0x98; 32],
        day: u32::try_from(t / crate::team::contract::DAY_SECS).unwrap(),
        k: 0,
        anon_secret: n2,
        path: old,
    };
    refused(&removed, &late, t, "not an anonymous member");
    assert!(removed.anon_path(&anon_leaf(&n2)).is_err());
}

/// The first stage of the staged deploy: the deploy alone in the segment-1
/// intent, its address the hash of the deploy, the constructor's ledger,
/// as many compiled operations as fit, and the deployer's one-off key as
/// the maintenance committee. Not usable until the deploy is finished.
#[test]
fn deploy_shape_and_address() {
    use midnight_ledger_v9::structure::ContractAction;
    let f = fixture();
    let g = genesis(&f);
    let ttl = Timestamp::from_secs(1_800_000_000);
    let key = maintenance_key(b"wallet secret", &g).unwrap();
    let (stage, address) = first_stage(
        &mut StdRng::seed_from_u64(1),
        "undeployed",
        &INITIAL_PARAMETERS,
        &g,
        &key,
        ttl,
    )
    .unwrap();
    let intent = stage.stx.intents.get(&1).unwrap();
    let actions: Vec<_> = intent.actions.iter_deref().cloned().collect();
    assert_eq!(actions.len(), 1);
    let ContractAction::Deploy(d) = &actions[0] else {
        panic!("not a deploy")
    };
    assert_eq!(d.address(), address);
    let state = &d.initial_state;
    assert!(*state.data.get_ref() == team_initial_state(&g).unwrap());
    // Not all 15 fit in half a block.
    assert!(!stage.finishes);
    assert!(!stage.circuits.is_empty() && stage.circuits.len() < Circuit::ALL.len());
    assert_eq!(state.operations.iter().count(), stage.circuits.len());
    let auth = &state.maintenance_authority;
    assert_eq!(
        auth.committee,
        vec![ContractMaintenanceVerifyingKey::Schnorr(
            key.verifying_key()
        )]
    );
    assert_eq!((auth.threshold, auth.counter), (1, 0));
    let TeamContractStatus::Staging {
        missing, counter, ..
    } = team_contract_status(state).unwrap()
    else {
        panic!("not staging")
    };
    assert_eq!(counter, 0);
    assert_eq!(missing, Circuit::ALL[stage.circuits.len()..].to_vec());
    let refused = team_operation(state, stage.circuits[0])
        .unwrap_err()
        .to_string();
    assert!(
        refused.contains("staged deploy isn't finished"),
        "{refused}"
    );
    // Every team gets all 15, whatever its membership mode.
    assert_eq!(
        deployed_circuits(&TeamGenesis {
            anon_daily_limit: 0,
            ..g
        }),
        Circuit::ALL.to_vec()
    );
    assert_eq!(
        deployed_circuits(&TeamGenesis {
            anon_daily_limit: 2,
            ..g
        }),
        Circuit::ALL.to_vec()
    );
    let mut bytes = Vec::new();
    tagged_serialize(&**d, &mut bytes).unwrap();
    let digest: [u8; 32] = <sha2::Sha256 as sha2::Digest>::digest(&bytes).into();
    assert_eq!(address.0.0, digest);
    // The JS-built contract has no verifier keys: refused as a Metis team.
    let js = contract_state(&f, 0);
    assert!(team_operation(&js, Circuit::Propose).is_err());
    // A notary isn't a team.
    assert!(
        team_operation(
            &crate::native::tx::notary_contract().unwrap(),
            Circuit::Propose
        )
        .unwrap_err()
        .to_string()
        .contains("no `propose` entry point")
    );
}

/// The maintenance key is the wallet's for this team: the same from the
/// same wallet and genesis (so a deploy resumes), another for another team
/// or wallet.
#[test]
fn maintenance_keys_are_per_wallet_and_team() {
    let g = genesis(&fixture());
    let vk = |secret: &[u8], g: &TeamGenesis| maintenance_key(secret, g).unwrap().verifying_key();
    assert_eq!(vk(b"wallet a", &g), vk(b"wallet a", &g));
    assert_ne!(vk(b"wallet a", &g), vk(b"wallet b", &g));
    assert_ne!(
        vk(b"wallet a", &g),
        vk(
            b"wallet a",
            &TeamGenesis {
                policy: [9; 32],
                ..g
            }
        )
    );
    assert_ne!(
        vk(b"wallet a", &g),
        vk(
            b"wallet a",
            &TeamGenesis {
                anon_daily_limit: 3,
                ..g
            }
        )
    );
    assert!(maintenance_key(b"", &g).is_err());
}

/// A ledger to apply stages to, as the node does (balancing aside: the
/// fees are paid later), at block time `T`.
struct Chain {
    ledger: midnight_ledger_v9::structure::LedgerState<Db>,
}

const T: u64 = 1_800_000_000;

impl Chain {
    fn new() -> Self {
        Self {
            ledger: midnight_ledger_v9::structure::LedgerState::new("undeployed"),
        }
    }

    fn strictness() -> midnight_ledger_v9::verify::WellFormedStrictness {
        let mut s = midnight_ledger_v9::verify::WellFormedStrictness::default();
        s.enforce_balancing = false;
        s
    }

    fn well_formed(
        &self,
        stx: &Stx,
    ) -> std::result::Result<
        midnight_ledger_v9::structure::VerifiedTransaction<Db>,
        midnight_ledger_v9::error::MalformedTransaction<Db>,
    > {
        let tx: crate::native::tx::Unproven = Transaction::Standard(stx.clone());
        tx.well_formed(&self.ledger, Self::strictness(), Timestamp::from_secs(T))
    }

    /// Apply `stx`, which must be well-formed and fully succeed.
    fn apply(&mut self, stx: &Stx) {
        use midnight_ledger_v9::semantics::{TransactionContext, TransactionResult};
        let verified = self.well_formed(stx).expect("well-formed");
        let context = TransactionContext {
            ref_state: self.ledger.clone(),
            block_context: midnight_onchain_runtime::context::BlockContext {
                tblock: Timestamp::from_secs(T),
                tblock_err: 30,
                parent_block_hash: Default::default(),
                last_block_time: Timestamp::from_secs(T),
            },
            whitelist: None,
        };
        let (next, result) = self.ledger.apply(&verified, &context);
        assert!(
            matches!(result, TransactionResult::Success(_)),
            "{result:?}"
        );
        self.ledger = next;
    }

    fn contract(&self, address: ContractAddress) -> ContractState<Db> {
        self.ledger
            .index(address)
            .expect("the contract is on the chain")
    }
}

/// Cost dimensions of `stx` as fractions of the block limits (`None` if
/// it exceeds them).
fn block_shares(stx: &Stx) -> Option<[(&'static str, f64); 5]> {
    let tx: crate::native::tx::Unproven = Transaction::Standard(stx.clone());
    let p = &INITIAL_PARAMETERS;
    let n = tx
        .cost(p, false)
        .unwrap()
        .normalize(p.limits.block_limits)?;
    Some([
        ("read time", n.read_time.into()),
        ("compute time", n.compute_time.into()),
        ("block usage", n.block_usage.into()),
        ("bytes written", n.bytes_written.into()),
        ("bytes churned", n.bytes_churned.into()),
    ])
}

/// Largest cost dimension of `stx` as a fraction of the block limits.
fn block_share(stx: &Stx) -> f64 {
    let shares = block_shares(stx).expect("within the block limits");
    eprintln!("    {shares:.3?}");
    shares.into_iter().map(|(_, x)| x).fold(0., f64::max)
}

/// The whole staged deploy on a ledger: each stage fits in half a block
/// and applies; mid-way the contract is refused and only the deployer's key
/// can go on; it ends exactly as a one-shot deploy of every circuit would
/// (the same operations, an empty committee with threshold 1), and then no
/// maintenance update is well-formed any more, not even one signed by the
/// deploy's key.
#[test]
fn staged_deploy_ends_final_and_immutable() {
    use midnight_ledger_v9::error::MalformedTransaction;
    let g = genesis(&fixture());
    let key = maintenance_key(b"wallet secret", &g).unwrap();
    let mut rng = StdRng::seed_from_u64(3);
    let ttl = Timestamp::from_secs(T + 600);
    let params = &INITIAL_PARAMETERS;
    let mut chain = Chain::new();

    // What one-shot deploys would take (the node admits a transaction
    // only within its 75% for normal transactions).
    for n in [11, 12, 15] {
        let (stx, _) = crate::native::tx::deploy_contract(
            &mut rng,
            "undeployed",
            team_contract_with(&g, &Circuit::ALL[..n]).unwrap(),
            ttl,
        );
        eprintln!(
            "one-shot deploy with {n} operations: {:.3?}",
            block_shares(&stx)
        );
    }
    let (first, address) = first_stage(&mut rng, "undeployed", params, &g, &key, ttl).unwrap();
    eprintln!(
        "stage 0 (deploy): {} operations, {:.3} of a block",
        first.circuits.len(),
        block_share(&first.stx)
    );
    assert!(block_share(&first.stx) <= 0.5);
    chain.apply(&first.stx);
    let mut added = first.circuits.clone();
    let mut updates = 0u32;
    loop {
        let state = chain.contract(address);
        assert!(matches!(
            team_contract_status(&state).unwrap(),
            TeamContractStatus::Staging { .. }
        ));
        assert!(
            team_operation(&state, Circuit::Propose).is_err(),
            "unusable mid-way"
        );
        // Another wallet's key can't go on.
        let other = maintenance_key(b"another wallet", &g).unwrap();
        let err = next_stage(&mut rng, "undeployed", params, address, &state, &other, ttl)
            .err()
            .expect("refused")
            .to_string();
        assert!(err.contains("other keys"), "{err}");
        let stage = next_stage(&mut rng, "undeployed", params, address, &state, &key, ttl).unwrap();
        updates += 1;
        eprintln!(
            "stage {updates} (update): {} operations{}, {:.3} of a block",
            stage.circuits.len(),
            if stage.finishes { " + surrender" } else { "" },
            block_share(&stage.stx)
        );
        assert!(block_share(&stage.stx) <= 0.5);
        chain.apply(&stage.stx);
        added.extend(stage.circuits.iter().copied());
        if stage.finishes {
            break;
        }
        assert!(updates < 15, "no progress");
    }
    assert_eq!(added, Circuit::ALL.to_vec());

    let state = chain.contract(address);
    assert_eq!(
        team_contract_status(&state).unwrap(),
        TeamContractStatus::Final
    );
    let auth = &state.maintenance_authority;
    assert!(auth.committee.is_empty());
    assert_eq!((auth.threshold, auth.counter), (1, updates));
    assert!(
        state.operations == team_contract(&g).unwrap().operations,
        "as a one-shot deploy"
    );
    for c in Circuit::ALL {
        team_operation(&state, c).unwrap();
    }
    assert!(next_stage(&mut rng, "undeployed", params, address, &state, &key, ttl).is_err());

    // After the end: the deploy's key taking control back, removing an
    // operation, or an update with no signature at all are all malformed.
    let take_back = SingleUpdate::ReplaceAuthority(ContractMaintenanceAuthority {
        committee: vec![ContractMaintenanceVerifyingKey::Schnorr(
            key.verifying_key(),
        )],
        threshold: 1,
        counter: updates + 1,
    });
    let remove = SingleUpdate::VerifierKeyRemove(
        EntryPointBuf(b"propose".to_vec()),
        midnight_ledger_v9::structure::ContractOperationVersion::V4,
    );
    for upd in [take_back.clone(), remove] {
        let signed = maintenance_update(&mut rng, address, updates, vec![upd], &key);
        let stx = crate::native::tx::maintenance(&mut rng, "undeployed", signed, ttl);
        let err = chain.well_formed(&stx).expect_err("refused");
        assert!(
            matches!(
                err,
                MalformedTransaction::KeyNotInCommittee { key_id: 0, .. }
            ),
            "{err:?}"
        );
    }
    let unsigned = MaintenanceUpdate::new(address, vec![take_back], updates);
    let stx = crate::native::tx::maintenance(&mut rng, "undeployed", unsigned, ttl);
    let err = chain.well_formed(&stx).expect_err("refused");
    assert!(
        matches!(
            err,
            MalformedTransaction::ThresholdMissed {
                signatures: 0,
                threshold: 1,
                ..
            }
        ),
        "{err:?}"
    );
}

/// Contracts Metis refuses whatever their ledger: an abandoned staged
/// deploy (final but incomplete), one anyone may update (threshold 0), an
/// operation that isn't the compiled one, an extra entry point.
#[test]
fn refuses_unfinished_or_foreign_contracts() {
    let g = genesis(&fixture());
    let all = team_contract(&g).unwrap();
    assert_eq!(
        team_contract_status(&all).unwrap(),
        TeamContractStatus::Final
    );

    let mut abandoned = team_contract_with(&g, &Circuit::ALL[..5]).unwrap();
    let err = team_contract_status(&abandoned).unwrap_err().to_string();
    assert!(
        err.contains("abandoned") && err.contains("`check_in`"),
        "{err}"
    );
    assert!(team_operation(&abandoned, Circuit::Propose).is_err());

    abandoned.maintenance_authority.threshold = 0;
    let err = team_contract_status(&abandoned).unwrap_err().to_string();
    assert!(err.contains("threshold 0"), "{err}");
    let mut open = all.clone();
    open.maintenance_authority.threshold = 0;
    assert!(team_contract_status(&open).is_err());
    assert!(team_operation(&open, Circuit::Propose).is_err());

    let mut swapped = all.clone();
    swapped.operations = swapped.operations.insert(
        EntryPointBuf(b"propose".to_vec()),
        compiled(Circuit::Approve).unwrap(),
    );
    let err = team_operation(&swapped, Circuit::Approve)
        .unwrap_err()
        .to_string();
    assert!(err.contains("`propose` operation differs"), "{err}");

    let mut with_ir = all.clone();
    let mut op = compiled(Circuit::Approve).unwrap();
    op.ir = Some(midnight_storage::arena::Sp::new(
        midnight_onchain_runtime::state::IrBuf(vec![1]),
    ));
    with_ir.operations = with_ir
        .operations
        .insert(EntryPointBuf(b"approve".to_vec()), op);
    assert!(team_contract_status(&with_ir).is_err());

    let mut extra = all.clone();
    extra.operations = extra.operations.insert(
        EntryPointBuf(b"backdoor".to_vec()),
        compiled(Circuit::Approve).unwrap(),
    );
    let err = team_contract_status(&extra).unwrap_err().to_string();
    assert!(err.contains("`backdoor` entry point"), "{err}");
}

/// Proves real calls in-process with the team prover keys, through the
/// app's prover and key resolver: the smallest circuit and the largest.
/// Run with the keys at hand:
/// `METIS_TEAM_KEYS_DIR=midnight/team/managed/team/keys cargo test --bin metis proves_team_calls -- --ignored`.
#[test]
#[ignore = "needs the team prover keys (METIS_TEAM_KEYS_DIR, else a download) and the ZK parameters"]
fn proves_team_calls() {
    let f = fixture();
    let keys = crate::native::prover::Keys::new().unwrap();
    for name in [
        "anchor_batch by the new payer",
        "add_lead I (6 leads): adopt",
    ] {
        let (data, st, action, time) = call_for(&f, name);
        let call = team_call(&st, &action, time).unwrap();
        let stx = transaction(&f, &data, call).unwrap();
        let mut rng = StdRng::seed_from_u64(11);
        let sealed = crate::native::tx::prove(
            &midnight_ledger_v9::structure::Transaction::Standard(stx),
            &keys,
            &INITIAL_PARAMETERS,
            &mut rng,
        );
        assert!(
            sealed.is_ok(),
            "{name}: {:#}",
            sealed.err().map(|e| e.to_string()).unwrap_or_default()
        );
    }
}
