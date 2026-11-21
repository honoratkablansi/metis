//! The team contract seen from Rust (`docs/TEAMS.md` §3.3,
//! `midnight/team/team.compact`): its hashes, its proposals and its ledger,
//! decoded from a serialized contract state as an indexer returns it.
//!
//! Building and proving calls is in [`super::program`] (`native` feature).
//!
//! Chain ids are SHA-256 hashes of a domain tag padded to 32 bytes and a
//! secret, as the contract's `persistentHash<Vector<2, Bytes<32>>>` computes
//! them. The secret is per team ([`team_chain_secret`]): a person's chain
//! secret for one team says nothing about their ids in another.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Cursor;

use anyhow::{Context as _, Result, anyhow, bail, ensure};
use midnight_base_crypto::fab::{Aligned as _, AlignedValue, Alignment};
use midnight_base_crypto::hash::HashOutput;
use midnight_onchain_state::state::{ContractState, StateValue};
use midnight_serialize::{Tagged, peek_tag, tagged_deserialize};
use midnight_storage::db::InMemoryDB;
use midnight_transient_crypto::fab::ValueReprAlignedValue;
use midnight_transient_crypto::merkle_tree::{MerklePath, MerkleTree, MerkleTreeDigest, leaf_hash};
use sha2::{Digest as _, Sha256};

pub type Db = InMemoryDB;

/// A 32-byte chain id, hash or secret.
pub type Bytes32 = [u8; 32];

pub const ZERO: Bytes32 = [0; 32];

/// Leads a team can have (`Vector<7, Bytes<32>>`).
pub const MAX_LEADS: usize = 7;
/// The contract's `MIN_INACTIVE_SECS()`: 30 days.
pub const MIN_INACTIVE_SECS: u64 = 2_592_000;
/// The contract's `MIN_NOTICE_SECS()`: 7 days.
pub const MIN_NOTICE_SECS: u64 = 604_800;
/// The contract's `MAX_SKEW_SECS()`: how old a call's `now` may be, 1 hour.
pub const MAX_SKEW_SECS: u64 = 3_600;

// ----- hashes ----------------------------------------------------------------------

/// `pad(32, tag)`: the UTF-8 bytes, zero-padded on the right.
fn pad32(tag: &str) -> Bytes32 {
    let mut out = ZERO;
    out[..tag.len()].copy_from_slice(tag.as_bytes());
    out
}

/// `persistentHash<Vector<2, Bytes<32>>>([pad(32, tag), x])`: SHA-256 of the
/// 64 bytes.
fn tagged_hash(tag: &str, x: &Bytes32) -> Bytes32 {
    let mut h = Sha256::new();
    h.update(pad32(tag));
    h.update(x);
    h.finalize().into()
}

/// The contract's `lead_id(secret)`.
pub fn lead_id(secret: &Bytes32) -> Bytes32 {
    tagged_hash("metis:team:lead", secret)
}

/// The contract's `member_id(secret)`.
pub fn member_id(secret: &Bytes32) -> Bytes32 {
    tagged_hash("metis:team:member", secret)
}

/// The contract's `payer_id(secret)`.
pub fn payer_id(secret: &Bytes32) -> Bytes32 {
    tagged_hash("metis:team:payer", secret)
}

/// The contract's `next_commitment(next)`: what a lead or member stores
/// on-chain for the secret of their next key generation (pre-rotation).
pub fn next_commitment(next: &Bytes32) -> Bytes32 {
    tagged_hash("metis:team:next", next)
}

/// The chain secret of one key generation for one team. Each key generation
/// has one chain secret (`KeyGeneration::chain_secret`); using it as is in
/// every team would give a person the same ids in all of them, linkable on
/// chain. A lead's next commitment is
/// `next_commitment(team_chain_secret(gen n+1, team))`.
pub fn team_chain_secret(generation_secret: &Bytes32, team: &uuid::Uuid) -> Bytes32 {
    super::crypto::hash("chain-team", &[generation_secret, team.as_bytes()])
}

/// The contract's `anon_leaf(secret)`: an anonymous member's leaf.
pub fn anon_leaf(secret: &Bytes32) -> Bytes32 {
    tagged_hash("metis:team:anon-leaf", secret)
}

/// The contract's `anon_nullifier(secret, day, k)`: SHA-256(pad32(tag) ‖
/// secret ‖ day (4 bytes LE) ‖ k (1 byte)). One per anonymous post; the
/// contract refuses a nullifier it has seen.
pub fn anon_nullifier(secret: &Bytes32, day: u32, k: u8) -> Bytes32 {
    let mut h = Sha256::new();
    h.update(pad32("metis:team:anon-null"));
    h.update(secret);
    h.update(day.to_le_bytes());
    h.update([k]);
    h.finalize().into()
}

/// The contract's `anon_limit_request(limit, seq)`: SHA-256(pad32(tag) ‖
/// limit (1 byte) ‖ seq (8 bytes LE)). The leads adopt a daily-limit change
/// as a prune proposal of this hash; `set_anon_limit` then applies it.
pub fn anon_limit_request(limit: u8, seq: u64) -> Bytes32 {
    let mut h = Sha256::new();
    h.update(pad32("metis:team:anon-limit"));
    h.update([limit]);
    h.update(seq.to_le_bytes());
    h.finalize().into()
}

/// The anonymous-member secret of one key generation for one team, whose
/// [`anon_leaf`] a lead adds to the team's tree. Per team like
/// [`team_chain_secret`], and from another domain: an anonymous secret used
/// in two teams would give the same nullifiers there, linking a member's
/// anonymous posts across teams, and one equal to the chain secret would tie
/// them to the member's chain ids.
pub fn team_anon_secret(generation_secret: &Bytes32, team: &uuid::Uuid) -> Bytes32 {
    super::crypto::hash("anon-team", &[generation_secret, team.as_bytes()])
}

/// The contract's `DAY_SECS()`: an anonymous post's `day` is the block time
/// divided by this.
pub const DAY_SECS: u64 = 86_400;

/// Slots in the anonymous member tree (`HistoricMerkleTree<16, …>`).
pub const ANON_TREE_HEIGHT: u8 = 16;

/// What the anonymous member tree stores at an anonymous member's slot: the
/// Merkle leaf hash of its [`anon_leaf`], as the compiled `insert` does
/// (`leafHash` of the `Bytes<32>` value).
pub fn anon_tree_entry(leaf: &Bytes32) -> HashOutput {
    leaf_hash(&ValueReprAlignedValue(AlignedValue::from(*leaf)))
}

// ----- proposals -------------------------------------------------------------------

/// The contract's `ProposalKind` (encoded as its index, one byte).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[repr(u8)]
pub enum ProposalKind {
    SetPolicy = 0,
    AddLead = 1,
    RemoveLead = 2,
    Prune = 3,
    RemoveInactive = 4,
}

impl ProposalKind {
    pub fn from_u8(n: u8) -> Option<Self> {
        Some(match n {
            0 => Self::SetPolicy,
            1 => Self::AddLead,
            2 => Self::RemoveLead,
            3 => Self::Prune,
            4 => Self::RemoveInactive,
            _ => return None,
        })
    }
}

/// The contract's `Proposal`. Field use depends on the kind; the
/// constructors below fill the others with zeros, as the contract expects.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Proposal {
    pub kind: ProposalKind,
    pub a: Bytes32,
    pub b: Bytes32,
    pub c: Bytes32,
    pub inactive_secs: u64,
    pub notice_secs: u64,
    /// Makes every proposal unique: an adopted one can't be replayed, and an
    /// identical change can be proposed again later with another nonce.
    pub nonce: Bytes32,
}

impl Proposal {
    fn new(kind: ProposalKind, a: Bytes32, b: Bytes32, c: Bytes32, nonce: Bytes32) -> Self {
        Self {
            kind,
            a,
            b,
            c,
            inactive_secs: 0,
            notice_secs: 0,
            nonce,
        }
    }

    /// Replace the policy document (its hash), the fee payer and the
    /// inactive-lead durations.
    pub fn set_policy(
        policy: Bytes32,
        payer: Bytes32,
        inactive_secs: u64,
        notice_secs: u64,
        nonce: Bytes32,
    ) -> Self {
        Self {
            inactive_secs,
            notice_secs,
            ..Self::new(ProposalKind::SetPolicy, policy, payer, ZERO, nonce)
        }
    }

    pub fn add_lead(id: Bytes32, next: Bytes32, identity: Bytes32, nonce: Bytes32) -> Self {
        Self::new(ProposalKind::AddLead, id, next, identity, nonce)
    }

    pub fn remove_lead(id: Bytes32, nonce: Bytes32) -> Self {
        Self::new(ProposalKind::RemoveLead, id, ZERO, ZERO, nonce)
    }

    pub fn prune(request: Bytes32, nonce: Bytes32) -> Self {
        Self::new(ProposalKind::Prune, request, ZERO, ZERO, nonce)
    }

    pub fn remove_inactive(id: Bytes32, nonce: Bytes32) -> Self {
        Self::new(ProposalKind::RemoveInactive, id, ZERO, ZERO, nonce)
    }

    /// The contract's `proposal_hash(p)`:
    /// SHA-256(pad32("metis:team:proposal") ‖ kind ‖ a ‖ b ‖ c ‖
    /// inactive_secs (8 bytes LE) ‖ notice_secs (8 bytes LE) ‖ nonce).
    pub fn hash(&self) -> Bytes32 {
        let mut h = Sha256::new();
        h.update(pad32("metis:team:proposal"));
        h.update([self.kind as u8]);
        h.update(self.a);
        h.update(self.b);
        h.update(self.c);
        h.update(self.inactive_secs.to_le_bytes());
        h.update(self.notice_secs.to_le_bytes());
        h.update(self.nonce);
        h.finalize().into()
    }
}

// ----- ledger ----------------------------------------------------------------------

/// A running inactive-lead removal (`adopt_inactive_start`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Notice {
    pub target: Bytes32,
    /// Block time (seconds) from which `adopt_inactive_finish` may run.
    pub deadline: u64,
    /// The target's `last_seen` when the notice started; any later action by
    /// the target changes it and cancels the notice.
    pub target_seen: u64,
}

/// The team contract's ledger. The compiled contract keeps its 31 fields as
/// `[[policy], [leads, lead_next, …, epoch], [anon_tree, …, reserved_30]]`:
/// the first ledger field alone in an array, the next fifteen in a second
/// one ([`field`]), the last fifteen in a third ([`anon_field`]), in
/// declaration order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TeamState {
    /// Hash of the active policy document.
    pub policy: Bytes32,
    /// Lead chain ids by slot; zero is an empty slot.
    pub leads: [Bytes32; MAX_LEADS],
    /// Lead chain id → next commitment.
    pub lead_next: BTreeMap<Bytes32, Bytes32>,
    /// Lead chain id → identity id.
    pub lead_identity: BTreeMap<Bytes32, Bytes32>,
    /// Lead chain id → lower bound (block time, seconds) of its last action.
    pub last_seen: BTreeMap<Bytes32, u64>,
    /// Member chain id → next commitment (membership mode "chain").
    pub members: BTreeMap<Bytes32, Bytes32>,
    /// Member chain id → identity id.
    pub member_identity: BTreeMap<Bytes32, Bytes32>,
    /// The fee payer's chain id.
    pub payer: Bytes32,
    /// Anchored batch roots.
    pub anchors: BTreeSet<Bytes32>,
    pub inactive_secs: u64,
    pub notice_secs: u64,
    /// Proposal hash → ids of the leads that approved it (proposed ones only).
    pub approvals: BTreeMap<Bytes32, BTreeSet<Bytes32>>,
    /// Adopted proposal hashes.
    pub adopted: BTreeSet<Bytes32>,
    /// Adopted prune request hashes.
    pub prunes: BTreeSet<Bytes32>,
    /// Running inactive-lead notices, by proposal hash.
    pub notices: BTreeMap<Bytes32, Notice>,
    /// Bumped on every member or lead removal (anonymous ones included).
    pub epoch: u64,
    /// The anonymous member tree (`anon_tree`): slot `i` holds
    /// [`anon_tree_entry`] of the leaf a lead added as the `i`-th, or the
    /// zero hash once removed. Rehashed, so paths and roots can be taken.
    pub anon_tree: MerkleTree<(), Db>,
    /// The tree's next free slot (its `HistoricMerkleTree` counter).
    pub anon_first_free: u64,
    /// The roots `checkRoot` accepts: every root since the last removal.
    pub anon_roots: BTreeSet<MerkleTreeDigest>,
    /// Slots used in `anon_tree` (`anon_size`): the next leaf's index.
    pub anon_size: u64,
    /// Nullifiers of anonymous posts.
    pub anon_nullifiers: BTreeSet<Bytes32>,
    /// Event ids anchored anonymously.
    pub anon_anchors: BTreeSet<Bytes32>,
    /// Anonymous posts per member per day; 0 is anonymous posting off.
    pub anon_limit: u8,
    /// Sequence number of the last applied `anon_limit` change.
    pub anon_limit_seq: u64,
}

/// Fields of the second ledger array, in order.
pub mod field {
    pub const LEADS: u8 = 0;
    pub const LEAD_NEXT: u8 = 1;
    pub const LEAD_IDENTITY: u8 = 2;
    pub const LAST_SEEN: u8 = 3;
    pub const MEMBERS: u8 = 4;
    pub const MEMBER_IDENTITY: u8 = 5;
    pub const PAYER: u8 = 6;
    pub const ANCHORS: u8 = 7;
    pub const INACTIVE_SECS: u8 = 8;
    pub const NOTICE_SECS: u8 = 9;
    pub const APPROVALS: u8 = 10;
    pub const ADOPTED: u8 = 11;
    pub const PRUNES: u8 = 12;
    pub const NOTICES: u8 = 13;
    pub const EPOCH: u8 = 14;
    /// Fields in the second array.
    pub const COUNT: usize = 15;
}

/// Fields of the third ledger array, in order; the last nine are reserved.
pub mod anon_field {
    pub const TREE: u8 = 0;
    pub const SIZE: u8 = 1;
    pub const NULLIFIERS: u8 = 2;
    pub const ANCHORS: u8 = 3;
    pub const LIMIT: u8 = 4;
    pub const LIMIT_SEQ: u8 = 5;
    /// Fields in the third array.
    pub const COUNT: usize = 15;

    /// A `HistoricMerkleTree` is an array of the tree, its next free slot
    /// and its root history (a map of roots to nulls).
    pub mod tree {
        pub const TREE: u8 = 0;
        pub const FIRST_FREE: u8 = 1;
        pub const HISTORY: u8 = 2;
        pub const COUNT: usize = 3;
    }
}

fn alignment_of(parts: &[Alignment]) -> Alignment {
    Alignment::concat(parts)
}

fn expect_alignment(v: &AlignedValue, want: &Alignment, what: &str) -> Result<()> {
    ensure!(
        &v.alignment == want,
        "{what}: alignment {:?}, expected {:?}",
        v.alignment,
        want
    );
    Ok(())
}

/// A `Bytes<32>` value.
pub fn to_bytes32(v: &AlignedValue, what: &str) -> Result<Bytes32> {
    expect_alignment(v, &Bytes32::alignment(), what)?;
    let [atom] = v.value.0.as_slice() else {
        bail!("{what}: not one atom");
    };
    atom_bytes32(atom, what)
}

/// A `Uint<64>` value.
pub fn to_u64(v: &AlignedValue, what: &str) -> Result<u64> {
    expect_alignment(v, &u64::alignment(), what)?;
    let [atom] = v.value.0.as_slice() else {
        bail!("{what}: not one atom");
    };
    atom_u64(atom, what)
}

/// A `Uint<8>` value.
pub fn to_u8(v: &AlignedValue, what: &str) -> Result<u8> {
    expect_alignment(v, &u8::alignment(), what)?;
    let [atom] = v.value.0.as_slice() else {
        bail!("{what}: not one atom");
    };
    let n = atom_u64(atom, what)?;
    u8::try_from(n).map_err(|_| anyhow!("{what}: {n} is not a Uint<8>"))
}

/// A `MerkleTreeDigest` value (a field element).
fn to_digest(v: &AlignedValue, what: &str) -> Result<MerkleTreeDigest> {
    expect_alignment(v, &MerkleTreeDigest::alignment(), what)?;
    MerkleTreeDigest::try_from(&*v.value).map_err(|e| anyhow!("{what}: {e}"))
}

fn atom_bytes32(atom: &midnight_base_crypto::fab::ValueAtom, what: &str) -> Result<Bytes32> {
    ensure!(atom.0.len() <= 32, "{what}: {} bytes", atom.0.len());
    let mut out = ZERO;
    out[..atom.0.len()].copy_from_slice(&atom.0);
    Ok(out)
}

fn atom_u64(atom: &midnight_base_crypto::fab::ValueAtom, what: &str) -> Result<u64> {
    ensure!(atom.0.len() <= 8, "{what}: {} bytes", atom.0.len());
    let mut out = [0u8; 8];
    out[..atom.0.len()].copy_from_slice(&atom.0);
    Ok(u64::from_le_bytes(out))
}

fn cell<'a>(v: &'a StateValue<Db>, what: &str) -> Result<&'a AlignedValue> {
    match v {
        StateValue::Cell(c) => Ok(c),
        _ => bail!("{what} is not a cell"),
    }
}

fn map<'a>(
    v: &'a StateValue<Db>,
    what: &str,
) -> Result<&'a midnight_storage::storage::HashMap<AlignedValue, StateValue<Db>, Db>> {
    match v {
        StateValue::Map(m) => Ok(m),
        _ => bail!("{what} is not a map"),
    }
}

fn bytes_map(v: &StateValue<Db>, what: &str) -> Result<BTreeMap<Bytes32, Bytes32>> {
    map(v, what)?
        .iter()
        .map(|kv| {
            Ok((
                to_bytes32(&kv.0, what)?,
                to_bytes32(cell(&kv.1, what)?, what)?,
            ))
        })
        .collect()
}

fn u64_map(v: &StateValue<Db>, what: &str) -> Result<BTreeMap<Bytes32, u64>> {
    map(v, what)?
        .iter()
        .map(|kv| Ok((to_bytes32(&kv.0, what)?, to_u64(cell(&kv.1, what)?, what)?)))
        .collect()
}

/// A Compact `Set<Bytes<32>>`: a map to nulls.
fn bytes_set(v: &StateValue<Db>, what: &str) -> Result<BTreeSet<Bytes32>> {
    map(v, what)?
        .iter()
        .map(|kv| {
            ensure!(
                matches!(&*kv.1, StateValue::Null),
                "{what}: a set entry with a value"
            );
            to_bytes32(&kv.0, what)
        })
        .collect()
}

/// The `Notice` struct: `Bytes<32>`, `Uint<64>`, `Uint<64>`.
pub fn notice_alignment() -> Alignment {
    alignment_of(&[Bytes32::alignment(), u64::alignment(), u64::alignment()])
}

pub fn to_notice(v: &AlignedValue, what: &str) -> Result<Notice> {
    expect_alignment(v, &notice_alignment(), what)?;
    let [t, d, s] = v.value.0.as_slice() else {
        bail!("{what}: not three atoms");
    };
    Ok(Notice {
        target: atom_bytes32(t, what)?,
        deadline: atom_u64(d, what)?,
        target_seen: atom_u64(s, what)?,
    })
}

/// `Vector<7, Bytes<32>>`.
pub fn leads_alignment() -> Alignment {
    alignment_of(&std::array::from_fn::<_, MAX_LEADS, _>(|_| {
        Bytes32::alignment()
    }))
}

pub fn to_leads(v: &AlignedValue, what: &str) -> Result<[Bytes32; MAX_LEADS]> {
    expect_alignment(v, &leads_alignment(), what)?;
    ensure!(
        v.value.0.len() == MAX_LEADS,
        "{what}: not {MAX_LEADS} atoms"
    );
    let mut out = [ZERO; MAX_LEADS];
    for (slot, atom) in out.iter_mut().zip(&v.value.0) {
        *slot = atom_bytes32(atom, what)?;
    }
    Ok(out)
}

impl TeamState {
    /// Decode a serialized `ContractState` (an indexer's `state`).
    pub fn decode(bytes: &[u8]) -> Result<Self> {
        let expected = <ContractState<Db> as Tagged>::tag();
        let tag = peek_tag(&mut Cursor::new(bytes)).context("no serialization tag")?;
        ensure!(tag == expected, "found {tag:?}, expected {expected:?}");
        let state: ContractState<Db> = tagged_deserialize(bytes)
            .map_err(|e| anyhow!("can't decode the contract state: {e}"))?;
        Self::from_data(state.data.get_ref())
    }

    /// Decode the contract's ledger (`ContractState::data`).
    pub fn from_data(data: &StateValue<Db>) -> Result<Self> {
        let not_team = |why: &str| anyhow!("not a Metis team contract: {why}");
        let StateValue::Array(top) = data else {
            return Err(not_team("its ledger is not an array"));
        };
        let (
            Some(StateValue::Array(first)),
            Some(StateValue::Array(rest)),
            Some(StateValue::Array(anon)),
            3,
        ) = (top.get(0), top.get(1), top.get(2), top.len())
        else {
            return Err(not_team("its ledger is not three arrays"));
        };
        ensure!(
            first.len() == 1,
            not_team("the first ledger array has not 1 field")
        );
        ensure!(
            rest.len() == field::COUNT,
            not_team("the second ledger array has not 15 fields")
        );
        ensure!(
            anon.len() == anon_field::COUNT,
            not_team("the third ledger array has not 15 fields")
        );
        let f = |n: u8| -> Result<&StateValue<Db>> {
            rest.get(usize::from(n))
                .ok_or_else(|| anyhow!("missing field {n}"))
        };
        let policy = to_bytes32(
            cell(first.get(0).context("no policy")?, "policy")?,
            "policy",
        )?;
        let approvals = map(f(field::APPROVALS)?, "approvals")?
            .iter()
            .map(|kv| {
                Ok((
                    to_bytes32(&kv.0, "approvals")?,
                    bytes_set(&kv.1, "approvals")?,
                ))
            })
            .collect::<Result<_>>()?;
        let g = |n: u8| -> Result<&StateValue<Db>> {
            anon.get(usize::from(n))
                .ok_or_else(|| anyhow!("missing anonymous-mode field {n}"))
        };
        let (anon_tree, anon_first_free, anon_roots) = Self::anon_tree(g(anon_field::TREE)?)?;
        let notices = map(f(field::NOTICES)?, "notices")?
            .iter()
            .map(|kv| {
                Ok((
                    to_bytes32(&kv.0, "notices")?,
                    to_notice(cell(&kv.1, "notices")?, "notices")?,
                ))
            })
            .collect::<Result<_>>()?;
        Ok(Self {
            policy,
            leads: to_leads(cell(f(field::LEADS)?, "leads")?, "leads")?,
            lead_next: bytes_map(f(field::LEAD_NEXT)?, "lead_next")?,
            lead_identity: bytes_map(f(field::LEAD_IDENTITY)?, "lead_identity")?,
            last_seen: u64_map(f(field::LAST_SEEN)?, "last_seen")?,
            members: bytes_map(f(field::MEMBERS)?, "members")?,
            member_identity: bytes_map(f(field::MEMBER_IDENTITY)?, "member_identity")?,
            payer: to_bytes32(cell(f(field::PAYER)?, "payer")?, "payer")?,
            anchors: bytes_set(f(field::ANCHORS)?, "anchors")?,
            inactive_secs: to_u64(
                cell(f(field::INACTIVE_SECS)?, "inactive_secs")?,
                "inactive_secs",
            )?,
            notice_secs: to_u64(cell(f(field::NOTICE_SECS)?, "notice_secs")?, "notice_secs")?,
            approvals,
            adopted: bytes_set(f(field::ADOPTED)?, "adopted")?,
            prunes: bytes_set(f(field::PRUNES)?, "prunes")?,
            notices,
            epoch: to_u64(cell(f(field::EPOCH)?, "epoch")?, "epoch")?,
            anon_tree,
            anon_first_free,
            anon_roots,
            anon_size: to_u64(cell(g(anon_field::SIZE)?, "anon_size")?, "anon_size")?,
            anon_nullifiers: bytes_set(g(anon_field::NULLIFIERS)?, "anon_nullifiers")?,
            anon_anchors: bytes_set(g(anon_field::ANCHORS)?, "anon_anchors")?,
            anon_limit: to_u8(cell(g(anon_field::LIMIT)?, "anon_limit")?, "anon_limit")?,
            anon_limit_seq: to_u64(
                cell(g(anon_field::LIMIT_SEQ)?, "anon_limit_seq")?,
                "anon_limit_seq",
            )?,
        })
    }

    /// Decode a `HistoricMerkleTree` (`[tree, first_free, history]`).
    fn anon_tree(
        v: &StateValue<Db>,
    ) -> Result<(MerkleTree<(), Db>, u64, BTreeSet<MerkleTreeDigest>)> {
        use anon_field::tree;
        let what = "anon_tree";
        let StateValue::Array(parts) = v else {
            bail!("{what} is not an array");
        };
        ensure!(parts.len() == tree::COUNT, "{what}: not 3 parts");
        let part = |n: u8| {
            parts
                .get(usize::from(n))
                .ok_or_else(|| anyhow!("{what}: no part {n}"))
        };
        let StateValue::BoundedMerkleTree(t) = part(tree::TREE)? else {
            bail!("{what}: not a Merkle tree");
        };
        ensure!(
            t.height() == ANON_TREE_HEIGHT,
            "{what}: height {}, expected {ANON_TREE_HEIGHT}",
            t.height()
        );
        let first_free = to_u64(cell(part(tree::FIRST_FREE)?, what)?, what)?;
        let history = map(part(tree::HISTORY)?, what)?
            .iter()
            .map(|kv| {
                ensure!(
                    matches!(&*kv.1, StateValue::Null),
                    "{what}: a root history entry with a value"
                );
                to_digest(&kv.0, what)
            })
            .collect::<Result<_>>()?;
        Ok((t.rehash(), first_free, history))
    }

    /// Whether `id` holds a lead slot (the contract's `is_lead`).
    pub fn is_lead(&self, id: &Bytes32) -> bool {
        *id != ZERO && self.leads.contains(id)
    }

    /// The contract's `lead_count()`.
    pub fn lead_count(&self) -> usize {
        self.leads.iter().filter(|x| **x != ZERO).count()
    }

    /// Current leads, by slot.
    pub fn current_leads(&self) -> impl Iterator<Item = &Bytes32> {
        self.leads.iter().filter(|x| **x != ZERO)
    }

    /// The slot of an anonymous member's leaf, if it is in the tree.
    pub fn anon_slot(&self, leaf: &Bytes32) -> Option<u64> {
        let entry = anon_tree_entry(leaf);
        self.anon_tree
            .iter()
            .find(|(_, h)| *h == entry)
            .map(|(i, _)| i)
    }

    /// Anonymous members in the tree (slots not removed).
    pub fn anon_member_count(&self) -> usize {
        self.anon_tree
            .iter()
            .filter(|(_, h)| *h != HashOutput(ZERO))
            .count()
    }

    /// The `anon_path(leaf)` witness: the Merkle path of `leaf` in the
    /// current tree, which `anchor_anon` folds into a root and checks
    /// against [`Self::anon_roots`]. It stays valid while leaves are added
    /// (each addition keeps the earlier roots), until the next removal.
    pub fn anon_path(&self, leaf: &Bytes32) -> Result<MerklePath<Bytes32>> {
        let slot = self
            .anon_slot(leaf)
            .ok_or_else(|| anyhow!("not an anonymous member of this team"))?;
        let path = self
            .anon_tree
            .path_for_leaf(slot, *leaf)
            .map_err(|e| anyhow!("no Merkle path for anonymous slot {slot}: {e}"))?;
        ensure!(
            path.path.len() == usize::from(ANON_TREE_HEIGHT),
            "a Merkle path of {} levels, expected {ANON_TREE_HEIGHT}",
            path.path.len()
        );
        ensure!(
            self.anon_roots.contains(&path.root()),
            "the anonymous member tree's root isn't in its own history"
        );
        Ok(path)
    }

    /// Leads (other than `skip`) that haven't approved proposal `hash` yet.
    pub fn missing_approvals(&self, hash: &Bytes32, skip: &Bytes32) -> Vec<Bytes32> {
        let approved = self.approvals.get(hash);
        self.current_leads()
            .filter(|x| *x != skip && approved.is_none_or(|a| !a.contains(*x)))
            .copied()
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::team::crypto::{from_hex_n, to_hex};
    use serde_json::Value;

    const STEPS: &str = include_str!("fixtures/team_steps.json");

    pub(crate) fn fixture() -> Value {
        serde_json::from_str(STEPS).unwrap()
    }

    fn h(s: &str) -> Bytes32 {
        from_hex_n(s).unwrap()
    }

    /// Golden vectors from the compiled contract's pure circuits, cross-checked
    /// there with SHA-256 (`midnight/team/test/vectors.mjs`).
    #[test]
    fn golden_hashes() {
        assert_eq!(
            to_hex(&lead_id(&[1; 32])),
            "e025c2a86e57c7731434ace00bc6bc0a6a0457930ed446cc26f67c04ea7b7c43"
        );
        assert_eq!(
            to_hex(&member_id(&[1; 32])),
            "ae2d0a428f271de2861237929426dc4e88ebf9246f45b430e8fe123bf9b765ab"
        );
        assert_eq!(
            to_hex(&payer_id(&[1; 32])),
            "d01fac0f51a2cfd6a5a1483a35f306b80125ec434a2bdbaa574a205ea61954f0"
        );
        assert_eq!(
            to_hex(&next_commitment(&[2; 32])),
            "98b1beb1483a4268eec67a9a2355c08860fdb212c9bfb9f6335325471ba7044c"
        );
        let p = Proposal::set_policy([0x11; 32], [0x22; 32], 7_776_000, 2_592_000, [0x33; 32]);
        assert_eq!(
            to_hex(&p.hash()),
            "9c1091560d610fe0bd7a9429689a7b8f9e093d5914801bd26e2ebff14ec8d5fe"
        );
        let p2 = Proposal {
            kind: ProposalKind::RemoveInactive,
            inactive_secs: 0x0102_0304_0506_0708,
            notice_secs: 0xf1f2_f3f4_f5f6_f7f8,
            ..p
        };
        assert_eq!(
            to_hex(&p2.hash()),
            "cecf3daa58f4074ff60e11d693c7568d71354b50339eb7420048f81404dd8a8b"
        );
    }

    #[test]
    fn team_chain_secret_is_per_team_and_per_generation() {
        let t1 = uuid::Uuid::from_bytes([1; 16]);
        let t2 = uuid::Uuid::from_bytes([2; 16]);
        let s = team_chain_secret(&[7; 32], &t1);
        assert_ne!(s, team_chain_secret(&[7; 32], &t2));
        assert_ne!(s, team_chain_secret(&[8; 32], &t1));
        assert_ne!(s, [7; 32]);
        // Pinned: hash("chain-team", [secret, 16 uuid bytes]).
        assert_eq!(
            s,
            crate::team::crypto::hash("chain-team", &[&[7u8; 32], &[1u8; 16]])
        );
    }

    #[test]
    fn proposal_kinds_round_trip() {
        for n in 0..5u8 {
            assert_eq!(ProposalKind::from_u8(n).map(|k| k as u8), Some(n));
        }
        assert_eq!(ProposalKind::from_u8(5), None);
        let p = Proposal::remove_lead([9; 32], [1; 32]);
        assert_eq!(
            (p.b, p.c, p.inactive_secs, p.notice_secs),
            (ZERO, ZERO, 0, 0)
        );
    }

    fn state(n: usize) -> TeamState {
        let f = fixture();
        let hex = f["states"][n].as_str().unwrap();
        TeamState::decode(&crate::notary::from_hex(hex).unwrap()).unwrap()
    }

    fn step_after(name: &str) -> TeamState {
        let f = fixture();
        let s = f["steps"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["name"] == name)
            .unwrap_or_else(|| panic!("no step {name}"));
        state(s["after"].as_u64().unwrap() as usize)
    }

    fn step_named_before(name: &str) -> TeamState {
        let f = fixture();
        let s = f["steps"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["name"] == name)
            .unwrap_or_else(|| panic!("no step {name}"));
        state(s["before"].as_u64().unwrap() as usize)
    }

    /// The deployed contract (`initialState`, `midnight/team/test/fixtures.mjs`).
    #[test]
    fn decodes_the_constructed_state() {
        let f = fixture();
        let c = &f["constructor"];
        let s = state(0);
        let lead = h(c["first_lead"].as_str().unwrap());
        assert_eq!(s.policy, h(c["policy"].as_str().unwrap()));
        assert_eq!(s.leads[0], lead);
        assert!(s.leads[1..].iter().all(|x| *x == ZERO));
        assert_eq!(s.lead_next[&lead], h(c["first_next"].as_str().unwrap()));
        assert_eq!(
            s.lead_identity[&lead],
            h(c["first_identity"].as_str().unwrap())
        );
        assert_eq!(s.last_seen[&lead], 0);
        assert_eq!(s.payer, h(c["payer"].as_str().unwrap()));
        assert_eq!(
            (s.inactive_secs, s.notice_secs),
            (MIN_INACTIVE_SECS, MIN_NOTICE_SECS)
        );
        assert!(s.members.is_empty() && s.anchors.is_empty() && s.approvals.is_empty());
        assert!(s.adopted.is_empty() && s.prunes.is_empty() && s.notices.is_empty());
        assert_eq!(s.epoch, 0);
        assert!(s.is_lead(&lead) && !s.is_lead(&ZERO) && s.lead_count() == 1);
    }

    /// The people of the fixture scenario, as the harness makes them:
    /// generation n of person `tag` is the secret `(tag * 16 + n) & 0xff`
    /// repeated.
    fn secret(tag: u8, n: u8) -> Bytes32 {
        [tag.wrapping_mul(16).wrapping_add(n); 32]
    }

    #[test]
    fn decodes_states_along_the_scenario() {
        let a = lead_id(&secret(1, 0));
        let b = lead_id(&secret(2, 0));
        let c = lead_id(&secret(3, 0));
        let t0 = 1_800_000_000;

        // Propose then adopt add_lead B: approvals recorded, then adopted,
        // B in slot 1 with its clock at A's last action.
        let s = step_after("add_lead B (1 lead): propose");
        assert_eq!(s.approvals.len(), 1);
        let (hash, approved) = s.approvals.iter().next().unwrap();
        assert_eq!(approved.iter().collect::<Vec<_>>(), [&a]);
        assert_eq!(s.last_seen[&a], t0 + 70);
        assert_eq!(s.missing_approvals(hash, &ZERO), Vec::<Bytes32>::new());
        let s = step_after("add_lead B (1 lead): adopt");
        assert!(s.adopted.contains(hash));
        assert_eq!(&s.leads[..2], &[a, b]);
        assert_eq!(s.lead_next[&b], next_commitment(&secret(2, 1)));
        assert_eq!(s.lead_identity[&b], [0xa2; 32]);
        assert_eq!(s.last_seen[&b], s.last_seen[&a]);

        // A partly approved proposal: C hasn't approved yet.
        let s = step_after("set_policy (3 leads): approve 2/3");
        let p = s
            .approvals
            .iter()
            .find(|(k, _)| !s.adopted.contains(*k))
            .map(|(k, _)| *k)
            .unwrap();
        assert_eq!(s.missing_approvals(&p, &ZERO), vec![c]);
        let s = step_after("set_policy (3 leads): adopt");
        assert_eq!(s.policy, [0x51; 32]);
        assert_eq!(s.payer, payer_id(&[0xef; 32]));
        assert_eq!((s.inactive_secs, s.notice_secs), (90 * 86_400, 30 * 86_400));

        let s = step_after("prune: adopt");
        assert_eq!(s.prunes.iter().collect::<Vec<_>>(), [&[0x61; 32]]);

        // A member, rotated once; another added and removed (epoch 1).
        let s = step_after("remove_member M2 by C");
        let m = member_id(&secret(11, 1));
        assert_eq!(s.members.keys().collect::<Vec<_>>(), [&m]);
        assert_eq!(s.members[&m], next_commitment(&secret(11, 2)));
        assert_eq!(s.member_identity[&m], [0xab; 32]);
        assert_eq!(s.epoch, 1);

        let s = step_after("anchor_batch by the new payer");
        assert!(s.anchors.contains(&[0x77; 32]));

        // C rotated: new id, old one gone, slot kept.
        let s = step_after("rotate_lead C");
        let c1 = lead_id(&secret(3, 1));
        assert_eq!(s.leads[2], c1);
        assert!(!s.lead_next.contains_key(&c) && !s.last_seen.contains_key(&c));
        assert_eq!(s.lead_next[&c1], next_commitment(&secret(3, 2)));
        assert_eq!(s.lead_identity[&c1], [0xa3; 32]);

        let s = step_after("remove_lead C: adopt");
        assert_eq!(s.leads[2], ZERO);
        assert_eq!(s.lead_count(), 2);
        assert_eq!(s.epoch, 2);

        // A running notice.
        let s = step_after("adopt_inactive_start B");
        assert_eq!(s.notices.len(), 1);
        let n = s.notices.values().next().unwrap();
        assert_eq!(n.target, b);
        assert_eq!(n.target_seen, s.last_seen[&b]);
        let now = t0 + 91 * 86_400 - 100;
        assert_eq!(n.deadline, now + MAX_SKEW_SECS + 30 * 86_400);
        let s = step_after("adopt_inactive_finish B");
        assert!(s.notices.is_empty() && !s.is_lead(&b));

        let s = step_after("add_lead I (6 leads): adopt");
        assert_eq!(s.lead_count(), 7);
        assert!(s.leads.iter().all(|x| *x != ZERO));
    }

    /// Golden vectors of the anonymous-mode hashes, from the compiled
    /// contract's pure circuits cross-checked with SHA-256
    /// (`midnight/team/test/vectors.mjs`, `npm run vectors`).
    #[test]
    fn golden_anon_hashes() {
        assert_eq!(
            to_hex(&anon_leaf(&[1; 32])),
            "3c2d2df93fad437ca57b71d6cefa1840efc91babbe587d83580db1b25e6ac24c"
        );
        assert_eq!(
            to_hex(&anon_nullifier(&[1; 32], 20833, 0)),
            "858d651b1a2ebe2be55ece1b62b69725463eea943154a620898400e4365b1a3c"
        );
        assert_eq!(
            to_hex(&anon_nullifier(&[2; 32], 0x0102_0304, 0xab)),
            "668b8900df3ba8738b7a47186bf9ab2f21b4b512b6636b972700ab04ff7d1e12"
        );
        assert_eq!(
            to_hex(&anon_limit_request(5, 0x0102_0304_0506_0708)),
            "f488eb1088ff32a4c7700020a4b4956cd23a13b4edcf0178ce40fd2954a0d8dd"
        );
    }

    #[test]
    fn team_anon_secret_is_per_team_and_not_the_chain_secret() {
        let t1 = uuid::Uuid::from_bytes([1; 16]);
        let t2 = uuid::Uuid::from_bytes([2; 16]);
        let s = team_anon_secret(&[7; 32], &t1);
        assert_ne!(s, team_anon_secret(&[7; 32], &t2));
        assert_ne!(s, team_anon_secret(&[8; 32], &t1));
        assert_ne!(s, team_chain_secret(&[7; 32], &t1));
        assert_ne!(s, [7; 32]);
        // Pinned: hash("anon-team", [secret, 16 uuid bytes]).
        assert_eq!(
            s,
            crate::team::crypto::hash("anon-team", &[&[7u8; 32], &[1u8; 16]])
        );
    }

    /// The anonymous members of the fixture scenario: member n's secret is
    /// `0xc0 + n` repeated.
    fn anon_member(n: u8) -> Bytes32 {
        anon_leaf(&[0xc0 + n; 32])
    }

    #[test]
    fn decodes_anonymous_mode() {
        let f = fixture();
        let s = state(0);
        let limit: u8 = f["constructor"]["anon_daily_limit"]
            .as_str()
            .unwrap()
            .parse()
            .unwrap();
        assert_eq!((s.anon_limit, s.anon_limit_seq), (limit, 0));
        assert_eq!((s.anon_size, s.anon_first_free), (0, 0));
        assert_eq!(s.anon_tree.iter().count(), 0);
        assert!(s.anon_nullifiers.is_empty() && s.anon_anchors.is_empty());
        // The empty tree's root is in the history from the start.
        assert_eq!(s.anon_roots.len(), 1);
        assert!(s.anon_roots.contains(&s.anon_tree.root().unwrap()));

        let s = step_after("add_anon_member N3 by I");
        assert_eq!((s.anon_size, s.anon_first_free), (3, 3));
        for n in 1..=3 {
            assert_eq!(s.anon_slot(&anon_member(n)), Some(u64::from(n) - 1));
        }
        assert_eq!(s.anon_slot(&anon_member(4)), None);
        assert_eq!(s.anon_member_count(), 3);
        // Each addition keeps the earlier roots.
        assert_eq!(s.anon_roots.len(), 4);

        let s = step_after("anchor_anon N1 k=0");
        assert!(s.anon_anchors.contains(&[0x81; 32]));
        assert!(
            s.anon_nullifiers
                .contains(&anon_nullifier(&[0xc1; 32], 20955, 0))
        );

        let before = step_after("anchor_anon N3 k=0 (path from before N4)");
        let s = step_after("remove_anon_member slot 1 (N2) by F");
        assert_eq!(s.anon_slot(&anon_member(2)), None);
        assert_eq!(s.anon_slot(&anon_member(4)), Some(3));
        assert_eq!((s.anon_size, s.anon_member_count()), (4, 3));
        assert_eq!(s.epoch, before.epoch + 1);
        // The history holds the new root alone.
        assert_eq!(s.anon_roots.len(), 1);
        assert!(s.anon_roots.contains(&s.anon_tree.root().unwrap()));
        assert!(before.anon_roots.is_disjoint(&s.anon_roots));

        let s = step_after("set_anon_limit 3 seq 1");
        assert_eq!((s.anon_limit, s.anon_limit_seq), (3, 1));
        assert!(s.prunes.contains(&anon_limit_request(3, 1)));
    }

    /// A decimal field element as 32 little-endian bytes.
    fn decimal_le(s: &str) -> Bytes32 {
        let mut out = ZERO;
        for d in s.bytes() {
            let mut carry = u32::from(d - b'0');
            for b in &mut out {
                let x = u32::from(*b) * 10 + carry;
                *b = (x & 0xff) as u8;
                carry = x >> 8;
            }
            assert_eq!(carry, 0, "{s} overflows 32 bytes");
        }
        out
    }

    fn digest_le(d: MerkleTreeDigest) -> Bytes32 {
        let v = AlignedValue::from(d);
        atom_bytes32(&v.value.0[0], "digest").unwrap()
    }

    /// The `anon_path` witness computed from the decoded tree is the one the
    /// reference witness (`findPathForLeaf` in the JS harness) gave, level
    /// for level, for every anonymous post of the scenario.
    #[test]
    fn anon_paths_are_the_reference_witnesses() {
        let f = fixture();
        let steps = f["steps"].as_array().unwrap();
        let mut checked = 0;
        for step in steps.iter().filter(|s| s["circuit"] == "anchor_anon") {
            let name = step["name"].as_str().unwrap();
            let w = &step["witness"];
            let leaf = anon_leaf(&h(w["anon"].as_str().unwrap()));
            // The stale path was taken before N4 was added.
            let at = if name.contains("path from before N4") {
                step_named_before("add_anon_member N4 by E")
            } else {
                state(step["before"].as_u64().unwrap() as usize)
            };
            let path = at.anon_path(&leaf).unwrap();
            let js = &w["anonPath"];
            assert_eq!(path.leaf, h(js["leaf"].as_str().unwrap()), "{name}");
            let levels = js["path"].as_array().unwrap();
            assert_eq!(path.path.len(), levels.len(), "{name}");
            for (ours, theirs) in path.path.iter().zip(levels) {
                assert_eq!(ours.goes_left, theirs["goes_left"].as_bool().unwrap());
                assert_eq!(
                    digest_le(ours.sibling),
                    decimal_le(theirs["sibling"]["field"].as_str().unwrap()),
                    "{name}"
                );
            }
            // Its root is one the contract accepts when the post is made.
            let now = state(step["before"].as_u64().unwrap() as usize);
            assert!(now.anon_roots.contains(&path.root()), "{name}");
            checked += 1;
        }
        assert_eq!(checked, 6);
    }

    #[test]
    fn anon_path_needs_a_current_member() {
        let s = step_after("remove_anon_member slot 1 (N2) by F");
        let err = s.anon_path(&anon_member(2)).unwrap_err().to_string();
        assert!(err.contains("not an anonymous member"), "{err}");
        assert!(s.anon_path(&anon_member(1)).is_ok());
        // The zero hash of a removed slot is nobody's leaf.
        assert_eq!(s.anon_slot(&ZERO), None);
    }

    #[test]
    fn refuses_other_states() {
        assert!(TeamState::decode(b"garbage").is_err());
        // The notary's state: a contract state, but not a team.
        let notary =
            crate::notary::from_hex(include_str!("../fixtures/state_known.hex").trim()).unwrap();
        let err = TeamState::decode(&notary).unwrap_err().to_string();
        assert!(err.contains("not a Metis team contract"), "{err}");
    }
}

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


