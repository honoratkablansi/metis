//! Calls of the team contract (`midnight/team/team.compact`), built in
//! Rust like the notary's (`src/native/tx.rs`): for each of its 15 circuits,
//! the Impact program op for op as the Compact 0.36.1 compiler emits it
//! (`midnight/team/managed/team/contract/index.js`, `_propose_0` …), the
//! circuit's inputs and the witness results, plus the deploy.
//!
//! Many circuits read the ledger and branch on what they read (folds over
//! `leads` that short-circuit, `if` on the proposal kind), and the program
//! carries the result of every read. So a program is built from the current
//! [`TeamState`] and the arguments, and the builder first checks every
//! `assert` the circuit would run, failing with the contract's message
//! instead of building a call that can't be proven.
//!
//! The drift tests below check each program against the compiled circuit
//! (`.bzkir`, the prover's own check) and against the JavaScript the
//! compiler emitted (proof preimages and resulting states of the same calls
//! run by `midnight/team/test/fixtures.mjs`).

use anyhow::{Result, anyhow, bail, ensure};
use midnight_base_crypto::fab::AlignedValue;
use midnight_base_crypto::time::Timestamp;
use midnight_coin_structure::contract::ContractAddress;
use midnight_ledger_v9::structure::LedgerParameters;
use midnight_onchain_runtime::ops::{Key, Op};
use midnight_onchain_runtime::result_mode::ResultModeVerify;
use midnight_onchain_runtime::state::{
    AlignedValueChecked, ContractMaintenanceAuthority, ContractOperation, ContractState, StateValue,
};
use midnight_serialize::tagged_deserialize;
use midnight_storage::arena::Sp;
use midnight_transient_crypto::proofs::VerifierKey;
use rand::rngs::StdRng;

use midnight_transient_crypto::merkle_tree::{MerklePath, MerkleTree};

use super::contract::{
    ANON_TREE_HEIGHT, Bytes32, DAY_SECS, MAX_LEADS, MAX_SKEW_SECS, MIN_INACTIVE_SECS,
    MIN_NOTICE_SECS, Notice, Proposal, ProposalKind, TeamState, ZERO, anon_field, anon_leaf,
    anon_limit_request, anon_nullifier, anon_tree_entry, field, lead_id, member_id,
    next_commitment, payer_id,
};
use crate::native::tx::{self, CallSpec, Db, OperationMismatch, Stx};

pub type Program = Vec<Op<ResultModeVerify, Db>>;

// ----- circuits --------------------------------------------------------------------

macro_rules! circuits {
    ($($variant:ident => $name:literal),* $(,)?) => {
        /// The team contract's circuits (its entry points).
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum Circuit { $($variant),* }

        impl Circuit {
            pub const ALL: [Circuit; 15] = [$(Circuit::$variant),*];

            /// The entry point's name, which is also the circuit's key name.
            pub fn name(self) -> &'static str {
                match self { $(Circuit::$variant => $name),* }
            }

            /// The compiled verifier key (`verifier-key[v7]`, tagged).
            pub fn verifier(self) -> &'static [u8] {
                match self {
                    $(Circuit::$variant => include_bytes!(
                        concat!("../../midnight/team/managed/team/keys/", $name, ".verifier")
                    )),*
                }
            }

            /// The compiled circuit (`.bzkir`, ZKIR v3).
            pub fn ir(self) -> &'static [u8] {
                match self {
                    $(Circuit::$variant => include_bytes!(
                        concat!("../../midnight/team/managed/team/zkir/", $name, ".bzkir")
                    )),*
                }
            }
        }
    };
}

circuits! {
    Propose => "propose",
    Approve => "approve",
    Adopt => "adopt",
    AdoptInactiveStart => "adopt_inactive_start",
    AdoptInactiveFinish => "adopt_inactive_finish",
    CheckIn => "check_in",
    RotateLead => "rotate_lead",
    RotateMember => "rotate_member",
    AddMember => "add_member",
    RemoveMember => "remove_member",
    AnchorBatch => "anchor_batch",
    AddAnonMember => "add_anon_member",
    RemoveAnonMember => "remove_anon_member",
    SetAnonLimit => "set_anon_limit",
    AnchorAnon => "anchor_anon",
}

impl Circuit {
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.name() == name)
    }

    fn verifier_key(self) -> Result<VerifierKey> {
        tagged_deserialize(self.verifier()).map_err(|e| {
            anyhow!(
                "the compiled-in {} verifier key doesn't decode: {e}",
                self.name()
            )
        })
    }
}

// ----- what a call does ------------------------------------------------------------

/// One call of the team contract, with the secrets its witnesses return.
#[derive(Clone, Debug)]
pub enum Action {
    /// `propose(p, now)`, as the lead holding `lead_secret`.
    Propose {
        proposal: Proposal,
        now: u64,
        lead_secret: Bytes32,
    },
    /// `approve(p, now)`.
    Approve {
        proposal: Proposal,
        now: u64,
        lead_secret: Bytes32,
    },
    /// `adopt(p)`: anyone, once every lead approved.
    Adopt { proposal: Proposal },
    /// `adopt_inactive_start(p, now)`: anyone.
    AdoptInactiveStart { proposal: Proposal, now: u64 },
    /// `adopt_inactive_finish(p)`: anyone.
    AdoptInactiveFinish { proposal: Proposal },
    /// `check_in(now)`.
    CheckIn { now: u64, lead_secret: Bytes32 },
    /// `rotate_lead(old_id, new_id, new_next)` with the next secret.
    RotateLead {
        old_id: Bytes32,
        new_id: Bytes32,
        new_next: Bytes32,
        next_secret: Bytes32,
    },
    /// `rotate_member(old_id, new_id, new_next)` with the next secret.
    RotateMember {
        old_id: Bytes32,
        new_id: Bytes32,
        new_next: Bytes32,
        next_secret: Bytes32,
    },
    /// `add_member(id, next, identity)`, by any lead.
    AddMember {
        id: Bytes32,
        next: Bytes32,
        identity: Bytes32,
        lead_secret: Bytes32,
    },
    /// `remove_member(id)`, by any lead.
    RemoveMember { id: Bytes32, lead_secret: Bytes32 },
    /// `anchor_batch(root)`, by the fee payer.
    AnchorBatch {
        root: Bytes32,
        payer_secret: Bytes32,
    },
    /// `add_anon_member(leaf)`, by any lead: `leaf` is the member's
    /// [`anon_leaf`](super::contract::anon_leaf).
    AddAnonMember { leaf: Bytes32, lead_secret: Bytes32 },
    /// `remove_anon_member(index)`, by any lead: empties slot `index` (see
    /// [`TeamState::anon_slot`]) and forgets every earlier root.
    RemoveAnonMember { index: u64, lead_secret: Bytes32 },
    /// `set_anon_limit(limit, seq)`: anyone, once the leads adopted the prune
    /// proposal of [`anon_limit_request`]`(limit, seq)`.
    SetAnonLimit { limit: u8, seq: u64 },
    /// `anchor_anon(event_id, day, k)`, as the anonymous member holding
    /// `anon_secret`, with `path` for the `anon_path` witness (from
    /// [`TeamState::anon_path`], against the current tree or one since the
    /// last removal). `day` is the block time divided by
    /// [`DAY_SECS`]; `k` (below the daily limit) stays private.
    AnchorAnon {
        event_id: Bytes32,
        day: u32,
        k: u8,
        anon_secret: Bytes32,
        path: MerklePath<Bytes32>,
    },
}

impl Action {
    pub fn circuit(&self) -> Circuit {
        match self {
            Action::Propose { .. } => Circuit::Propose,
            Action::Approve { .. } => Circuit::Approve,
            Action::Adopt { .. } => Circuit::Adopt,
            Action::AdoptInactiveStart { .. } => Circuit::AdoptInactiveStart,
            Action::AdoptInactiveFinish { .. } => Circuit::AdoptInactiveFinish,
            Action::CheckIn { .. } => Circuit::CheckIn,
            Action::RotateLead { .. } => Circuit::RotateLead,
            Action::RotateMember { .. } => Circuit::RotateMember,
            Action::AddMember { .. } => Circuit::AddMember,
            Action::RemoveMember { .. } => Circuit::RemoveMember,
            Action::AnchorBatch { .. } => Circuit::AnchorBatch,
            Action::AddAnonMember { .. } => Circuit::AddAnonMember,
            Action::RemoveAnonMember { .. } => Circuit::RemoveAnonMember,
            Action::SetAnonLimit { .. } => Circuit::SetAnonLimit,
            Action::AnchorAnon { .. } => Circuit::AnchorAnon,
        }
    }
}

/// A call ready to go into a transaction: what the compiled circuit's proof
/// data would be (`input`, `publicTranscript` as a program,
/// `privateTranscriptOutputs`).
#[derive(Clone, Debug)]
pub struct TeamCall {
    pub circuit: Circuit,
    pub program: Program,
    pub input: AlignedValue,
    pub output: AlignedValue,
    pub private_outputs: Vec<AlignedValue>,
    /// Block time the program's time comparisons assume.
    pub block_time: u64,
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

/// `Vector<7, Bytes<32>>`.
fn leads_value(leads: &[Bytes32; MAX_LEADS]) -> AlignedValue {
    let parts: Vec<AlignedValue> = leads.iter().map(b32).collect();
    AlignedValue::concat(&parts)
}

/// `Proposal`: kind (1 byte), a, b, c, inactive_secs, notice_secs, nonce.
pub fn proposal_value(p: &Proposal) -> AlignedValue {
    AlignedValue::concat(&[
        AlignedValue::from(p.kind as u8),
        b32(&p.a),
        b32(&p.b),
        b32(&p.c),
        AlignedValue::from(p.inactive_secs),
        AlignedValue::from(p.notice_secs),
        b32(&p.nonce),
    ])
}

/// `MerkleTreePath<16, Bytes<32>>`: the leaf, then per level the sibling
/// digest and `goes_left`.
pub fn anon_path_value(path: &MerklePath<Bytes32>) -> AlignedValue {
    let mut parts = vec![b32(&path.leaf)];
    for entry in &path.path {
        parts.push(AlignedValue::from(entry.sibling));
        parts.push(AlignedValue::from(entry.goes_left));
    }
    AlignedValue::concat(&parts)
}

fn notice_value(n: &Notice) -> AlignedValue {
    AlignedValue::concat(&[
        b32(&n.target),
        AlignedValue::from(n.deadline),
        AlignedValue::from(n.target_seen),
    ])
}

// ----- program fragments -----------------------------------------------------------

/// A ledger path step: a field index (`Uint<8>`) or a map key (`Bytes<32>`).
#[derive(Clone, Copy)]
enum K {
    F(u8),
    B(Bytes32),
}

/// The second ledger array's field `n`.
const fn f(n: u8) -> [K; 2] {
    [K::F(1), K::F(n)]
}

/// The third ledger array's field `n` (anonymous mode).
const fn g(n: u8) -> [K; 2] {
    [K::F(2), K::F(n)]
}

/// Ops appended in the order the compiled circuit runs its queries.
struct Builder {
    ops: Program,
}

impl Builder {
    fn new() -> Self {
        Self { ops: Vec::new() }
    }

    fn key(k: K) -> Result<Key> {
        Ok(Key::Value(checked(match k {
            K::F(n) => AlignedValue::from(n),
            K::B(b) => b32(&b),
        })?))
    }

    fn idx(&mut self, cached: bool, push_path: bool, path: &[K]) -> Result<()> {
        let path: Vec<Key> = path.iter().map(|k| Self::key(*k)).collect::<Result<_>>()?;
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

    /// A read: `dup 0; idx path; popeq` with the value it finds.
    fn read(&mut self, path: &[K], result: AlignedValue) -> Result<()> {
        self.read_as(false, path, result)
    }

    /// A read whose `popeq` is `cached` (a counter's `read()` is).
    fn read_as(&mut self, cached: bool, path: &[K], result: AlignedValue) -> Result<()> {
        self.ops.push(Op::Dup { n: 0 });
        self.idx(false, false, path)?;
        self.ops.push(Op::Popeq { cached, result });
        Ok(())
    }

    fn op(&mut self, op: Op<ResultModeVerify, Db>) {
        self.ops.push(op);
    }

    /// `ins` of the root of the tree at `[F(0)]` of the `HistoricMerkleTree`
    /// array on the stack into its history (`[F(2)]`), closing `n` levels:
    /// what every change of the tree ends with.
    fn record_root(&mut self, n: u8) -> Result<()> {
        use anon_field::tree;
        self.idx(false, true, &[K::F(tree::HISTORY)])?;
        self.op(Op::Dup { n: 2 });
        self.idx(false, false, &[K::F(tree::TREE)])?;
        self.op(Op::Root);
        self.push(true, StateValue::Null);
        self.op(Op::Ins {
            cached: false,
            n: 1,
        });
        self.op(Op::Ins { cached: true, n });
        Ok(())
    }

    /// A map lookup (`m.lookup(k)`): `dup 0; idx m; idx k; popeq`.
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

    /// `m.member(k)` answering `result`.
    fn member(&mut self, map: &[K], key: Bytes32, result: bool) -> Result<()> {
        self.ops.push(Op::Dup { n: 0 });
        self.idx(false, false, map)?;
        self.push(false, cell(b32(&key))?);
        self.ops.push(Op::Member);
        self.ops.push(Op::Popeq {
            cached: true,
            result: AlignedValue::from(result),
        });
        Ok(())
    }

    /// `container[key] = value`, where the container is at `path` and `key`
    /// is a field index or a map key.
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
        self.ops.push(Op::Ins {
            cached: true,
            n: path_len(path)?,
        });
        Ok(())
    }

    /// Write ledger field `n` of the second array.
    fn set_field(&mut self, n: u8, value: AlignedValue) -> Result<()> {
        self.insert(&[K::F(1)], AlignedValue::from(n), cell(value)?)
    }

    /// `map.insert(key, value)` for a map of cells.
    fn map_insert(&mut self, map: &[K], key: Bytes32, value: AlignedValue) -> Result<()> {
        self.insert(map, b32(&key), cell(value)?)
    }

    /// `set.insert(key)`.
    fn set_insert(&mut self, set: &[K], key: Bytes32) -> Result<()> {
        self.insert(set, b32(&key), StateValue::Null)
    }

    /// `map.remove(key)`.
    fn remove(&mut self, map: &[K], key: Bytes32) -> Result<()> {
        self.idx(false, true, map)?;
        self.push(false, cell(b32(&key))?);
        self.ops.push(Op::Rem { cached: false });
        self.ops.push(Op::Ins {
            cached: true,
            n: path_len(map)?,
        });
        Ok(())
    }

    /// `counter.increment(by)`.
    fn increment(&mut self, path: &[K], by: u32) -> Result<()> {
        self.idx(false, true, path)?;
        self.ops.push(Op::Addi { immediate: by });
        self.ops.push(Op::Ins {
            cached: true,
            n: path_len(path)?,
        });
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
}

fn path_len(path: &[K]) -> Result<u8> {
    u8::try_from(path.len()).map_err(|_| anyhow!("ledger path too long"))
}

// ----- the circuits' shared helpers ------------------------------------------------

/// The contract's `assert(cond, message)`.
fn require(cond: bool, message: &str) -> Result<()> {
    ensure!(cond, "the team contract would refuse this call: {message}");
    Ok(())
}

/// Builds one circuit's program against a state.
struct Run<'a> {
    st: &'a TeamState,
    b: Builder,
    block_time: u64,
}

impl Run<'_> {
    /// Read `leads` as `is_lead`, `lead_count` and the folds do.
    fn read_leads(&mut self) -> Result<()> {
        self.b.read(&f(field::LEADS), leads_value(&self.st.leads))
    }

    /// `is_lead(id)`: no read at all for a zero id (`&&` short-circuits).
    fn is_lead(&mut self, id: &Bytes32) -> Result<bool> {
        if *id == ZERO {
            return Ok(false);
        }
        self.read_leads()?;
        Ok(self.st.is_lead(id))
    }

    fn lead_count(&mut self) -> Result<usize> {
        self.read_leads()?;
        Ok(self.st.lead_count())
    }

    /// `check_now(now)`: now <= block time < now + MAX_SKEW.
    fn check_now(&mut self, now: u64) -> Result<()> {
        require(self.block_time >= now, "now is in the future")?;
        self.b.block_time_lt(now, false)?;
        let until = now
            .checked_add(MAX_SKEW_SECS)
            .ok_or_else(|| anyhow!("now is out of range"))?;
        require(self.block_time < until, "now is too old")?;
        self.b.block_time_lt(until, true)
    }

    /// `caller_lead()`: the lead id of the witness secret, which must lead.
    fn caller_lead(&mut self, secret: &Bytes32) -> Result<Bytes32> {
        let id = lead_id(secret);
        let lead = self.is_lead(&id)?;
        require(lead, "not a lead")?;
        Ok(id)
    }

    /// `touch(id, now)`: last_seen[id] = max(now, last_seen[id]).
    fn touch(&mut self, id: &Bytes32, now: u64) -> Result<()> {
        let prev = *self
            .st
            .last_seen
            .get(id)
            .ok_or_else(|| anyhow!("no last_seen for a lead"))?;
        self.b
            .lookup(&f(field::LAST_SEEN), *id, AlignedValue::from(prev))?;
        self.b
            .map_insert(&f(field::LAST_SEEN), *id, AlignedValue::from(now.max(prev)))
    }

    /// `all_approved(h, skip)`: one `member` query per lead slot that is not
    /// empty and not `skip`, while every answer so far was yes.
    fn all_approved(&mut self, h: &Bytes32, skip: &Bytes32) -> Result<bool> {
        self.read_leads()?;
        let approved = self.st.approvals.get(h);
        let mut ok = true;
        for x in self.st.leads {
            if !ok || x == ZERO || x == *skip {
                continue;
            }
            let yes = approved.is_some_and(|a| a.contains(&x));
            self.b
                .member(&[K::F(1), K::F(field::APPROVALS), K::B(*h)], x, yes)?;
            ok = yes;
        }
        Ok(ok)
    }

    /// `approvals.member(h)` must be true and `adopted.member(h)` false.
    fn proposed_not_adopted(&mut self, h: &Bytes32) -> Result<()> {
        let proposed = self.st.approvals.contains_key(h);
        self.b.member(&f(field::APPROVALS), *h, proposed)?;
        require(proposed, "not proposed")?;
        self.not_adopted(h)
    }

    fn not_adopted(&mut self, h: &Bytes32) -> Result<()> {
        let adopted = self.st.adopted.contains(h);
        self.b.member(&f(field::ADOPTED), *h, adopted)?;
        require(!adopted, "already adopted")
    }

    /// `remove_lead_at(id)`.
    fn remove_lead_at(&mut self, id: &Bytes32) -> Result<()> {
        self.read_leads()?;
        let leads = self.st.leads.map(|y| if y == *id { ZERO } else { y });
        self.b.set_field(field::LEADS, leads_value(&leads))?;
        self.b.remove(&f(field::LEAD_NEXT), *id)?;
        self.b.remove(&f(field::LEAD_IDENTITY), *id)?;
        self.b.remove(&f(field::LAST_SEEN), *id)?;
        self.b.increment(&f(field::EPOCH), 1)
    }

    fn last_seen(&self, id: &Bytes32) -> Result<u64> {
        self.st
            .last_seen
            .get(id)
            .copied()
            .ok_or_else(|| anyhow!("no last_seen for a lead"))
    }
}

fn check_durations(inactive: u64, notice: u64) -> Result<()> {
    require(inactive >= MIN_INACTIVE_SECS, "inactive_secs below minimum")?;
    require(notice >= MIN_NOTICE_SECS, "notice_secs below minimum")
}

/// `insert_first_empty(v, x)`; the caller checked there is an empty slot.
fn insert_first_empty(v: &[Bytes32; MAX_LEADS], x: Bytes32) -> [Bytes32; MAX_LEADS] {
    let mut out = *v;
    if let Some(slot) = out.iter_mut().find(|y| **y == ZERO) {
        *slot = x;
    }
    out
}

fn add_secs(a: u64, b: u64, c: u64) -> Result<u64> {
    a.checked_add(b)
        .and_then(|x| x.checked_add(c))
        .ok_or_else(|| anyhow!("time out of range"))
}

// ----- the circuits ----------------------------------------------------------------

/// Build the call `action` on a team contract in state `st`, for a block at
/// `block_time` (seconds since the UNIX epoch). Fails with the contract's own
/// message if the circuit would refuse it.
pub fn team_call(st: &TeamState, action: &Action, block_time: u64) -> Result<TeamCall> {
    let mut r = Run {
        st,
        b: Builder::new(),
        block_time,
    };
    let mut private = Vec::new();
    let input = match action {
        Action::Propose {
            proposal,
            now,
            lead_secret,
        }
        | Action::Approve {
            proposal,
            now,
            lead_secret,
        } => {
            let is_propose = matches!(action, Action::Propose { .. });
            r.check_now(*now)?;
            private.push(b32(lead_secret));
            let id = r.caller_lead(lead_secret)?;
            let h = proposal.hash();
            if is_propose {
                r.not_adopted(&h)?;
                let proposed = st.approvals.contains_key(&h);
                r.b.member(&f(field::APPROVALS), h, proposed)?;
                if !proposed {
                    r.b.insert(
                        &f(field::APPROVALS),
                        b32(&h),
                        StateValue::Map(midnight_storage::storage::HashMap::new()),
                    )?;
                }
            } else {
                r.proposed_not_adopted(&h)?;
            }
            let [one, n] = f(field::APPROVALS);
            r.b.set_insert(&[one, n, K::B(h)], id)?;
            r.touch(&id, *now)?;
            AlignedValue::concat(&[proposal_value(proposal), AlignedValue::from(*now)])
        }
        Action::Adopt { proposal: q } => {
            let h = q.hash();
            r.proposed_not_adopted(&h)?;
            require(
                q.kind != ProposalKind::RemoveInactive,
                "use adopt_inactive_start",
            )?;
            let skip = if q.kind == ProposalKind::RemoveLead {
                q.a
            } else {
                ZERO
            };
            let all = r.all_approved(&h, &skip)?;
            require(all, "missing approval")?;
            r.b.set_insert(&f(field::ADOPTED), h)?;
            match q.kind {
                ProposalKind::SetPolicy => {
                    check_durations(q.inactive_secs, q.notice_secs)?;
                    r.b.insert(&[K::F(0)], AlignedValue::from(0u8), cell(b32(&q.a))?)?;
                    r.b.set_field(field::PAYER, b32(&q.b))?;
                    r.b.set_field(field::INACTIVE_SECS, AlignedValue::from(q.inactive_secs))?;
                    r.b.set_field(field::NOTICE_SECS, AlignedValue::from(q.notice_secs))?;
                }
                ProposalKind::AddLead => {
                    require(q.a != ZERO, "zero lead id")?;
                    let lead = r.is_lead(&q.a)?;
                    require(!lead, "already a lead")?;
                    let count = r.lead_count()?;
                    require(count < MAX_LEADS, "at most 7 leads")?;
                    // The fold for `latest`: a last_seen read per lead.
                    r.read_leads()?;
                    let mut latest = 0u64;
                    for x in st.leads {
                        if x != ZERO {
                            let t = r.last_seen(&x)?;
                            r.b.lookup(&f(field::LAST_SEEN), x, AlignedValue::from(t))?;
                            latest = latest.max(t);
                        }
                    }
                    r.read_leads()?;
                    let leads = insert_first_empty(&st.leads, q.a);
                    r.b.set_field(field::LEADS, leads_value(&leads))?;
                    r.b.map_insert(&f(field::LEAD_NEXT), q.a, b32(&q.b))?;
                    r.b.map_insert(&f(field::LEAD_IDENTITY), q.a, b32(&q.c))?;
                    r.b.map_insert(&f(field::LAST_SEEN), q.a, AlignedValue::from(latest))?;
                }
                ProposalKind::RemoveLead => {
                    let lead = r.is_lead(&q.a)?;
                    require(lead, "not a lead")?;
                    let count = r.lead_count()?;
                    require(count > 1, "cannot remove the last lead")?;
                    r.remove_lead_at(&q.a)?;
                }
                ProposalKind::Prune => r.b.set_insert(&f(field::PRUNES), q.a)?,
                ProposalKind::RemoveInactive => unreachable!("refused above"),
            }
            proposal_value(q)
        }
        Action::AdoptInactiveStart { proposal: q, now } => {
            r.check_now(*now)?;
            let h = q.hash();
            require(
                q.kind == ProposalKind::RemoveInactive,
                "not remove_inactive",
            )?;
            r.proposed_not_adopted(&h)?;
            let lead = r.is_lead(&q.a)?;
            require(lead, "not a lead")?;
            let count = r.lead_count()?;
            require(count > 1, "cannot remove the last lead")?;
            let all = r.all_approved(&h, &q.a)?;
            require(all, "missing approval")?;
            let seen = r.last_seen(&q.a)?;
            r.b.lookup(&f(field::LAST_SEEN), q.a, AlignedValue::from(seen))?;
            r.b.read(
                &f(field::INACTIVE_SECS),
                AlignedValue::from(st.inactive_secs),
            )?;
            let inactive_until = add_secs(seen, st.inactive_secs, MAX_SKEW_SECS)?;
            let gte = block_time >= inactive_until;
            r.b.block_time_lt(inactive_until, !gte)?;
            require(gte, "lead not inactive long enough")?;
            r.b.read(&f(field::NOTICE_SECS), AlignedValue::from(st.notice_secs))?;
            let notice = Notice {
                target: q.a,
                deadline: add_secs(*now, MAX_SKEW_SECS, st.notice_secs)?,
                target_seen: seen,
            };
            r.b.map_insert(&f(field::NOTICES), h, notice_value(&notice))?;
            AlignedValue::concat(&[proposal_value(q), AlignedValue::from(*now)])
        }
        Action::AdoptInactiveFinish { proposal: q } => {
            let h = q.hash();
            let notice = st.notices.get(&h).copied();
            r.b.member(&f(field::NOTICES), h, notice.is_some())?;
            let notice = notice
                .ok_or_else(|| anyhow!("the team contract would refuse this call: no notice"))?;
            r.not_adopted(&h)?;
            r.b.lookup(&f(field::NOTICES), h, notice_value(&notice))?;
            let lead = r.is_lead(&notice.target)?;
            require(lead, "not a lead")?;
            let over = block_time >= notice.deadline;
            r.b.block_time_lt(notice.deadline, !over)?;
            require(over, "notice period not over")?;
            let seen = r.last_seen(&notice.target)?;
            r.b.lookup(
                &f(field::LAST_SEEN),
                notice.target,
                AlignedValue::from(seen),
            )?;
            require(seen == notice.target_seen, "lead acted during notice")?;
            let count = r.lead_count()?;
            require(count > 1, "cannot remove the last lead")?;
            r.b.set_insert(&f(field::ADOPTED), h)?;
            r.b.remove(&f(field::NOTICES), h)?;
            r.remove_lead_at(&notice.target)?;
            proposal_value(q)
        }
        Action::CheckIn { now, lead_secret } => {
            r.check_now(*now)?;
            private.push(b32(lead_secret));
            let id = r.caller_lead(lead_secret)?;
            r.touch(&id, *now)?;
            AlignedValue::from(*now)
        }
        Action::RotateLead {
            old_id: o,
            new_id: n,
            new_next,
            next_secret: s,
        } => {
            private.push(b32(s));
            let lead = r.is_lead(o)?;
            require(lead, "not a lead")?;
            let next = *st
                .lead_next
                .get(o)
                .ok_or_else(|| anyhow!("no lead_next for a lead"))?;
            r.b.lookup(&f(field::LEAD_NEXT), *o, b32(&next))?;
            require(next_commitment(s) == next, "wrong next secret")?;
            require(lead_id(s) == *n, "new id does not match secret")?;
            let taken = r.is_lead(n)?;
            require(!taken, "already a lead")?;
            let ident = *st
                .lead_identity
                .get(o)
                .ok_or_else(|| anyhow!("no lead_identity for a lead"))?;
            r.b.lookup(&f(field::LEAD_IDENTITY), *o, b32(&ident))?;
            let seen = r.last_seen(o)?;
            r.b.lookup(&f(field::LAST_SEEN), *o, AlignedValue::from(seen))?;
            r.read_leads()?;
            let leads = st.leads.map(|y| if y == *o { *n } else { y });
            r.b.set_field(field::LEADS, leads_value(&leads))?;
            r.b.remove(&f(field::LEAD_NEXT), *o)?;
            r.b.remove(&f(field::LEAD_IDENTITY), *o)?;
            r.b.remove(&f(field::LAST_SEEN), *o)?;
            r.b.map_insert(&f(field::LEAD_NEXT), *n, b32(new_next))?;
            r.b.map_insert(&f(field::LEAD_IDENTITY), *n, b32(&ident))?;
            r.b.map_insert(&f(field::LAST_SEEN), *n, AlignedValue::from(seen))?;
            AlignedValue::concat(&[b32(o), b32(n), b32(new_next)])
        }
        Action::RotateMember {
            old_id: o,
            new_id: n,
            new_next,
            next_secret: s,
        } => {
            private.push(b32(s));
            let next = st.members.get(o).copied();
            r.b.member(&f(field::MEMBERS), *o, next.is_some())?;
            let next = next
                .ok_or_else(|| anyhow!("the team contract would refuse this call: not a member"))?;
            r.b.lookup(&f(field::MEMBERS), *o, b32(&next))?;
            require(next_commitment(s) == next, "wrong next secret")?;
            require(member_id(s) == *n, "new id does not match secret")?;
            let taken = st.members.contains_key(n);
            r.b.member(&f(field::MEMBERS), *n, taken)?;
            require(!taken, "already a member")?;
            let ident = *st
                .member_identity
                .get(o)
                .ok_or_else(|| anyhow!("no member_identity for a member"))?;
            r.b.lookup(&f(field::MEMBER_IDENTITY), *o, b32(&ident))?;
            r.b.remove(&f(field::MEMBERS), *o)?;
            r.b.remove(&f(field::MEMBER_IDENTITY), *o)?;
            r.b.map_insert(&f(field::MEMBERS), *n, b32(new_next))?;
            r.b.map_insert(&f(field::MEMBER_IDENTITY), *n, b32(&ident))?;
            AlignedValue::concat(&[b32(o), b32(n), b32(new_next)])
        }
        Action::AddMember {
            id: m,
            next,
            identity,
            lead_secret,
        } => {
            private.push(b32(lead_secret));
            r.caller_lead(lead_secret)?;
            require(*m != ZERO, "zero member id")?;
            let taken = st.members.contains_key(m);
            r.b.member(&f(field::MEMBERS), *m, taken)?;
            require(!taken, "already a member")?;
            r.b.map_insert(&f(field::MEMBERS), *m, b32(next))?;
            r.b.map_insert(&f(field::MEMBER_IDENTITY), *m, b32(identity))?;
            AlignedValue::concat(&[b32(m), b32(next), b32(identity)])
        }
        Action::RemoveMember { id: m, lead_secret } => {
            private.push(b32(lead_secret));
            r.caller_lead(lead_secret)?;
            let member = st.members.contains_key(m);
            r.b.member(&f(field::MEMBERS), *m, member)?;
            require(member, "not a member")?;
            r.b.remove(&f(field::MEMBERS), *m)?;
            r.b.remove(&f(field::MEMBER_IDENTITY), *m)?;
            r.b.increment(&f(field::EPOCH), 1)?;
            b32(m)
        }
        Action::AnchorBatch { root, payer_secret } => {
            private.push(b32(payer_secret));
            r.b.read(&f(field::PAYER), b32(&st.payer))?;
            require(payer_id(payer_secret) == st.payer, "not the payer")?;
            let anchored = st.anchors.contains(root);
            r.b.member(&f(field::ANCHORS), *root, anchored)?;
            require(!anchored, "already anchored")?;
            r.b.set_insert(&f(field::ANCHORS), *root)?;
            b32(root)
        }
        Action::AddAnonMember { leaf, lead_secret } => {
            use anon_field::tree;
            private.push(b32(lead_secret));
            r.caller_lead(lead_secret)?;
            require(*leaf != ZERO, "zero leaf")?;
            // isFull(): !(first_free < 2^16).
            let full = st.anon_first_free >= 1u64 << ANON_TREE_HEIGHT;
            r.b.op(Op::Dup { n: 0 });
            r.b.idx(false, false, &g(anon_field::TREE))?;
            r.b.idx(false, false, &[K::F(tree::FIRST_FREE)])?;
            r.b.push(false, cell(AlignedValue::from(1u64 << ANON_TREE_HEIGHT))?);
            r.b.op(Op::Lt);
            r.b.op(Op::Neg);
            r.b.op(Op::Popeq {
                cached: true,
                result: AlignedValue::from(full),
            });
            require(!full, "anonymous member tree full")?;
            // insert(leaf): tree[first_free] = leafHash(leaf), first_free
            // += 1, then the new root into the history.
            r.b.idx(false, true, &g(anon_field::TREE))?;
            r.b.idx(false, true, &[K::F(tree::TREE)])?;
            r.b.op(Op::Dup { n: 2 });
            r.b.idx(false, false, &[K::F(tree::FIRST_FREE)])?;
            r.b.push(true, cell(AlignedValue::from(anon_tree_entry(leaf)))?);
            r.b.op(Op::Ins {
                cached: false,
                n: 1,
            });
            r.b.op(Op::Ins { cached: true, n: 1 });
            r.b.idx(false, true, &[K::F(tree::FIRST_FREE)])?;
            r.b.op(Op::Addi { immediate: 1 });
            r.b.op(Op::Ins { cached: true, n: 1 });
            r.b.record_root(3)?;
            r.b.increment(&g(anon_field::SIZE), 1)?;
            b32(leaf)
        }
        Action::RemoveAnonMember { index, lead_secret } => {
            use anon_field::tree;
            private.push(b32(lead_secret));
            r.caller_lead(lead_secret)?;
            r.b.read_as(true, &g(anon_field::SIZE), AlignedValue::from(st.anon_size))?;
            require(*index < st.anon_size, "no such slot")?;
            // insertHashIndex(0, index): tree[index] = 0, first_free =
            // max(first_free, index + 1), then the new root into the history.
            r.b.idx(false, true, &g(anon_field::TREE))?;
            r.b.idx(false, true, &[K::F(tree::TREE)])?;
            r.b.push(false, cell(AlignedValue::from(*index))?);
            r.b.push(true, cell(b32(&ZERO))?);
            r.b.op(Op::Ins {
                cached: false,
                n: 2,
            });
            r.b.idx(false, true, &[K::F(tree::FIRST_FREE)])?;
            r.b.push(false, cell(AlignedValue::from(*index))?);
            r.b.op(Op::Addi { immediate: 1 });
            r.b.op(Op::Dup { n: 1 });
            r.b.op(Op::Dup { n: 1 });
            r.b.op(Op::Lt);
            r.b.op(Op::Branch { skip: 2 });
            r.b.op(Op::Pop);
            r.b.op(Op::Jmp { skip: 2 });
            r.b.op(Op::Swap { n: 0 });
            r.b.op(Op::Pop);
            r.b.op(Op::Ins {
                cached: false,
                n: 1,
            });
            r.b.record_root(3)?;
            // resetHistory(): a history holding the current root alone.
            r.b.idx(false, true, &g(anon_field::TREE))?;
            r.b.push(false, cell(AlignedValue::from(tree::HISTORY))?);
            r.b.push(true, empty_checked_map());
            r.b.op(Op::Dup { n: 2 });
            r.b.idx(false, false, &[K::F(tree::TREE)])?;
            r.b.op(Op::Root);
            r.b.push(true, StateValue::Null);
            r.b.op(Op::Ins { cached: true, n: 4 });
            r.b.increment(&f(field::EPOCH), 1)?;
            AlignedValue::from(*index)
        }
        Action::SetAnonLimit { limit, seq } => {
            let request = anon_limit_request(*limit, *seq);
            let adopted = st.prunes.contains(&request);
            r.b.member(&f(field::PRUNES), request, adopted)?;
            require(adopted, "change not adopted")?;
            r.b.read(
                &g(anon_field::LIMIT_SEQ),
                AlignedValue::from(st.anon_limit_seq),
            )?;
            require(*seq > st.anon_limit_seq, "stale change")?;
            r.b.insert(
                &[K::F(2)],
                AlignedValue::from(anon_field::LIMIT),
                cell(AlignedValue::from(*limit))?,
            )?;
            r.b.insert(
                &[K::F(2)],
                AlignedValue::from(anon_field::LIMIT_SEQ),
                cell(AlignedValue::from(*seq))?,
            )?;
            AlignedValue::concat(&[AlignedValue::from(*limit), AlignedValue::from(*seq)])
        }
        Action::AnchorAnon {
            event_id,
            day,
            k,
            anon_secret,
            path,
        } => {
            use anon_field::tree;
            let start = u64::from(*day) * DAY_SECS;
            require(block_time >= start, "day is in the future")?;
            r.b.block_time_lt(start, false)?;
            let end = start + DAY_SECS;
            require(block_time < end, "day is over")?;
            r.b.block_time_lt(end, true)?;
            r.b.read(&g(anon_field::LIMIT), AlignedValue::from(st.anon_limit))?;
            require(*k < st.anon_limit, "daily limit reached")?;
            ensure!(
                path.path.len() == usize::from(ANON_TREE_HEIGHT),
                "an anonymous member path has {ANON_TREE_HEIGHT} levels, not {}",
                path.path.len()
            );
            private.push(b32(anon_secret));
            private.push(anon_path_value(path));
            // The circuit folds the path's siblings over the leaf of the
            // secret, whatever leaf the witness names.
            let root = MerklePath {
                leaf: anon_leaf(anon_secret),
                path: path.path.clone(),
            }
            .root();
            let member = st.anon_roots.contains(&root);
            r.b.op(Op::Dup { n: 0 });
            r.b.idx(false, false, &g(anon_field::TREE))?;
            r.b.idx(false, false, &[K::F(tree::HISTORY)])?;
            r.b.push(false, cell(AlignedValue::from(root))?);
            r.b.op(Op::Member);
            r.b.op(Op::Popeq {
                cached: true,
                result: AlignedValue::from(member),
            });
            require(member, "not an anonymous member")?;
            let n = anon_nullifier(anon_secret, *day, *k);
            let used = st.anon_nullifiers.contains(&n);
            r.b.member(&g(anon_field::NULLIFIERS), n, used)?;
            require(!used, "already posted with this k today")?;
            let anchored = st.anon_anchors.contains(event_id);
            r.b.member(&g(anon_field::ANCHORS), *event_id, anchored)?;
            require(!anchored, "already anchored")?;
            r.b.set_insert(&g(anon_field::NULLIFIERS), n)?;
            r.b.set_insert(&g(anon_field::ANCHORS), *event_id)?;
            AlignedValue::concat(&[
                b32(event_id),
                AlignedValue::from(*day),
                AlignedValue::from(*k),
            ])
        }
    };
    Ok(TeamCall {
        circuit: action.circuit(),
        program: r.b.ops,
        input,
        output: AlignedValue::from(()),
        private_outputs: private,
        block_time,
    })
}

// ----- deploy ----------------------------------------------------------------------

/// The constructor's arguments.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TeamGenesis {
    /// Hash of the policy document.
    pub policy: Bytes32,
    /// The first lead's chain id, next commitment and identity id.
    pub first_lead: Bytes32,
    pub first_next: Bytes32,
    pub first_identity: Bytes32,
    /// The fee payer's chain id.
    pub payer: Bytes32,
    pub inactive_secs: u64,
    pub notice_secs: u64,
    /// Anonymous posts per member per day; 0 turns anonymous posting off
    /// until the leads change it (`set_anon_limit`).
    pub anon_daily_limit: u8,
}

fn data_cell(value: AlignedValue) -> StateValue<Db> {
    StateValue::Cell(Sp::new(value))
}

fn empty_map() -> StateValue<Db> {
    StateValue::Map(midnight_storage::storage::HashMap::new())
}

fn empty_checked_map() -> StateValue<Db, AlignedValueChecked> {
    StateValue::Map(midnight_storage::storage::HashMap::new())
}

/// A `Field` cell holding zero (the reserved ledger fields).
fn zero_field() -> StateValue<Db> {
    data_cell(AlignedValue::from(
        midnight_transient_crypto::curve::Fr::from(0u64),
    ))
}

/// An empty `HistoricMerkleTree<16, …>`: the blank tree, slot 0 next, and
/// the blank tree's root in the history.
fn empty_anon_tree() -> Result<StateValue<Db>> {
    let tree = MerkleTree::<(), Db>::blank(ANON_TREE_HEIGHT);
    let root = tree
        .root()
        .ok_or_else(|| anyhow!("the blank Merkle tree has no root"))?;
    let history = midnight_storage::storage::HashMap::new()
        .insert(AlignedValue::from(root), StateValue::Null);
    Ok(StateValue::Array(
        vec![
            StateValue::BoundedMerkleTree(tree),
            data_cell(AlignedValue::from(0u64)),
            StateValue::Map(history),
        ]
        .into(),
    ))
}

fn one_entry(key: Bytes32, value: AlignedValue) -> StateValue<Db> {
    StateValue::Map(midnight_storage::storage::HashMap::new().insert(b32(&key), data_cell(value)))
}

/// The ledger as the compiled constructor leaves it (`index.js`,
/// `initialState`), after the constructor's own checks.
pub fn team_initial_state(g: &TeamGenesis) -> Result<StateValue<Db>> {
    check_durations(g.inactive_secs, g.notice_secs)?;
    require(g.first_lead != ZERO, "zero lead id")?;
    let mut leads = [ZERO; MAX_LEADS];
    leads[0] = g.first_lead;
    let rest = vec![
        data_cell(leads_value(&leads)),
        one_entry(g.first_lead, b32(&g.first_next)),
        one_entry(g.first_lead, b32(&g.first_identity)),
        one_entry(g.first_lead, AlignedValue::from(0u64)),
        empty_map(),
        empty_map(),
        data_cell(b32(&g.payer)),
        empty_map(),
        data_cell(AlignedValue::from(g.inactive_secs)),
        data_cell(AlignedValue::from(g.notice_secs)),
        empty_map(),
        empty_map(),
        empty_map(),
        empty_map(),
        data_cell(AlignedValue::from(0u64)),
    ];
    debug_assert_eq!(rest.len(), field::COUNT);
    let mut anon = vec![
        empty_anon_tree()?,
        data_cell(AlignedValue::from(0u64)),
        empty_map(),
        empty_map(),
        data_cell(AlignedValue::from(g.anon_daily_limit)),
        data_cell(AlignedValue::from(0u64)),
    ];
    anon.resize_with(anon_field::COUNT, zero_field);
    Ok(StateValue::Array(
        vec![
            StateValue::Array(vec![data_cell(b32(&g.policy))].into()),
            StateValue::Array(rest.into()),
            StateValue::Array(anon.into()),
        ]
        .into(),
    ))
}

/// The team contract as Metis deploys it: the initial state, the 15
/// operations with their compiled-in ZKIR v3 verifier keys, and an empty
/// maintenance authority, so that, like the notary, nobody can ever change
/// its rules (only the leads, through its own circuits).
pub fn team_contract(g: &TeamGenesis) -> Result<ContractState<Db>> {
    let mut operations = midnight_storage::storage::HashMap::new();
    for c in Circuit::ALL {
        operations = operations.insert(
            midnight_onchain_runtime::state::EntryPointBuf(c.name().as_bytes().to_vec()),
            ContractOperation::new(Some(c.verifier_key()?), None),
        );
    }
    Ok(ContractState::new(
        team_initial_state(g)?,
        operations,
        ContractMaintenanceAuthority::new(),
    ))
}

/// A deploy of a new team contract (random nonce), fees unpaid, and its
/// address.
pub fn deploy(
    rng: &mut StdRng,
    network_id: &str,
    genesis: &TeamGenesis,
    ttl: Timestamp,
) -> Result<(Stx, ContractAddress)> {
    Ok(tx::deploy_contract(
        rng,
        network_id,
        team_contract(genesis)?,
        ttl,
    ))
}

// ----- calling ---------------------------------------------------------------------

/// The circuit's operation in a deployed contract, checked against the
/// compiled-in verifier key.
pub fn team_operation(state: &ContractState<Db>, circuit: Circuit) -> Result<ContractOperation> {
    match tx::compiled_operation(state, circuit.name().as_bytes(), circuit.verifier())? {
        Ok(op) => Ok(op),
        Err(OperationMismatch::Missing) => bail!(
            "the contract has no `{}` entry point: not a Metis team contract",
            circuit.name()
        ),
        Err(OperationMismatch::WrongKey) => bail!(
            "the contract's `{}` verifier key differs from the one compiled into Metis \
             (a different build of team.compact?)",
            circuit.name()
        ),
    }
}

/// The unproven transaction with `call` alone (no fee payment yet), against
/// the deployed contract's current state.
pub fn call_tx(
    rng: &mut StdRng,
    network_id: &str,
    params: &LedgerParameters,
    address: ContractAddress,
    state: &ContractState<Db>,
    call: TeamCall,
    ttl: Timestamp,
) -> Result<Stx> {
    let spec = CallSpec {
        entry_point: call.circuit.name().as_bytes(),
        op: team_operation(state, call.circuit)?,
        program: call.program,
        input: call.input,
        output: call.output,
        private_outputs: call.private_outputs,
        key: call.circuit.name(),
        block_time: Some(Timestamp::from_secs(call.block_time)),
    };
    tx::contract_call(rng, network_id, params, address, state, spec, ttl)
}

#[cfg(test)]
mod tests;
