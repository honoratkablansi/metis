//! The habit stake contract seen from Rust (`docs/HABITS.md` §9.4,
//! `midnight/stake/habit_stake.compact`): its two builds, its circuits, its
//! hashes and its ledger, decoded from a contract state as an indexer
//! returns it.
//!
//! Building and proving calls is in [`super::program`].

use std::collections::BTreeMap;

use anyhow::{Result, anyhow, bail, ensure};
use midnight_base_crypto::fab::{Aligned as _, AlignedValue, Alignment, ValueAtom};
use midnight_onchain_runtime::state::StateValue;
use midnight_serialize::tagged_deserialize;
use midnight_storage::db::InMemoryDB;
use midnight_transient_crypto::proofs::VerifierKey;
use sha2::{Digest as _, Sha256};

pub type Db = InMemoryDB;

/// A 32-byte id, hash, secret or address.
pub type Bytes32 = [u8; 32];

pub const ZERO: Bytes32 = [0; 32];

/// The contract's `MAX_WEEKS()`.
pub const MAX_WEEKS: u8 = 52;
/// The contract's `MAX_GRACE_SECS()`: 14 days.
pub const MAX_GRACE_SECS: u32 = 1_209_600;
/// The contract's `MAX_LEAD_SECS()`: a stake starts at most 8 weeks ahead.
pub const MAX_LEAD_SECS: u64 = 4_838_400;
/// The contract's `MAX_START()`: 2^40 seconds.
pub const MAX_START: u64 = 1 << 40;
/// The client's default grace period: 2 days.
pub const DEFAULT_GRACE_SECS: u32 = 172_800;

// ----- the two builds --------------------------------------------------------------

/// Which build of `habit_stake.compact` a contract is. Both come from the
/// same source; the devnet build (`./build.sh --dev`) has a 180 s week and a
/// 240 s minimum grace period so that a local devnet can pay weeks out in
/// minutes. It must never be used anywhere else: [`Variant::check_network`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Variant {
    /// `midnight/stake/managed/habit_stake`: 7-day weeks. What the app uses.
    Production,
    /// `midnight/stake/managed/habit_stake_dev`: 180 s weeks, local devnet only.
    DevnetShortWeek,
}

/// The network id of the local devnet, the only one the devnet build may use.
pub const DEVNET_NETWORK_ID: &str = "undeployed";

impl Variant {
    pub const ALL: [Variant; 2] = [Variant::Production, Variant::DevnetShortWeek];

    /// The managed directory's name (also the prefix of the prover's key names).
    pub fn name(self) -> &'static str {
        match self {
            Variant::Production => "habit_stake",
            Variant::DevnetShortWeek => "habit_stake_dev",
        }
    }

    /// The contract's `WEEK_SECS()`.
    pub fn week_secs(self) -> u64 {
        match self {
            Variant::Production => 604_800,
            Variant::DevnetShortWeek => 180,
        }
    }

    /// The contract's `MIN_GRACE_SECS()`.
    pub fn min_grace_secs(self) -> u32 {
        match self {
            Variant::Production => 3_600,
            Variant::DevnetShortWeek => 240,
        }
    }

    /// Refuse the devnet build on any network but the local devnet.
    pub fn check_network(self, network_id: &str) -> Result<()> {
        ensure!(
            self == Variant::Production || network_id == DEVNET_NETWORK_ID,
            "the short-week stake contract is for the local devnet only (network \
             {DEVNET_NETWORK_ID:?}), not {network_id:?}"
        );
        Ok(())
    }

    /// `sha256sum` output for this build's prover keys.
    pub fn pinned_provers(self) -> &'static str {
        match self {
            Variant::Production => {
                include_str!("../../../../midnight/stake/managed/habit_stake/keys/provers.sha256")
            }
            Variant::DevnetShortWeek => {
                include_str!(
                    "../../../../midnight/stake/managed/habit_stake_dev/keys/provers.sha256"
                )
            }
        }
    }
}

macro_rules! circuit_files {
    ($variant:expr, $circuit:expr, $kind:literal, $ext:literal) => {
        match ($variant, $circuit) {
            (Variant::Production, Circuit::Stake) => include_bytes!(concat!(
                "../../../../midnight/stake/managed/habit_stake/",
                $kind,
                "/stake",
                $ext
            ))
            .as_slice(),
            (Variant::Production, Circuit::Settle) => include_bytes!(concat!(
                "../../../../midnight/stake/managed/habit_stake/",
                $kind,
                "/settle",
                $ext
            ))
            .as_slice(),
            (Variant::Production, Circuit::Expire) => include_bytes!(concat!(
                "../../../../midnight/stake/managed/habit_stake/",
                $kind,
                "/expire",
                $ext
            ))
            .as_slice(),
            (Variant::DevnetShortWeek, Circuit::Stake) => include_bytes!(concat!(
                "../../../../midnight/stake/managed/habit_stake_dev/",
                $kind,
                "/stake",
                $ext
            ))
            .as_slice(),
            (Variant::DevnetShortWeek, Circuit::Settle) => include_bytes!(concat!(
                "../../../../midnight/stake/managed/habit_stake_dev/",
                $kind,
                "/settle",
                $ext
            ))
            .as_slice(),
            (Variant::DevnetShortWeek, Circuit::Expire) => include_bytes!(concat!(
                "../../../../midnight/stake/managed/habit_stake_dev/",
                $kind,
                "/expire",
                $ext
            ))
            .as_slice(),
        }
    };
}

/// The contract's circuits (its entry points).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Circuit {
    Stake,
    Settle,
    Expire,
}

impl Circuit {
    pub const ALL: [Circuit; 3] = [Circuit::Stake, Circuit::Settle, Circuit::Expire];

    /// The entry point's name.
    pub fn name(self) -> &'static str {
        match self {
            Circuit::Stake => "stake",
            Circuit::Settle => "settle",
            Circuit::Expire => "expire",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.name() == name)
    }

    /// The compiled verifier key of this circuit in build `v` (tagged).
    pub fn verifier(self, v: Variant) -> &'static [u8] {
        circuit_files!(v, self, "keys", ".verifier")
    }

    /// The compiled circuit (`.bzkir`, ZKIR v3).
    pub fn ir(self, v: Variant) -> &'static [u8] {
        circuit_files!(v, self, "zkir", ".bzkir")
    }

    pub fn verifier_key(self, v: Variant) -> Result<VerifierKey> {
        tagged_deserialize(self.verifier(v)).map_err(|e| {
            anyhow!(
                "the compiled-in {}/{} verifier key doesn't decode: {e}",
                v.name(),
                self.name()
            )
        })
    }

    /// The prover's key name: `<build>/<circuit>`, so the two builds' keys
    /// never mix (and no name clashes with the notary's or the team's).
    pub fn key_name(self, v: Variant) -> &'static str {
        match (v, self) {
            (Variant::Production, Circuit::Stake) => "habit_stake/stake",
            (Variant::Production, Circuit::Settle) => "habit_stake/settle",
            (Variant::Production, Circuit::Expire) => "habit_stake/expire",
            (Variant::DevnetShortWeek, Circuit::Stake) => "habit_stake_dev/stake",
            (Variant::DevnetShortWeek, Circuit::Settle) => "habit_stake_dev/settle",
            (Variant::DevnetShortWeek, Circuit::Expire) => "habit_stake_dev/expire",
        }
    }

    /// The build and circuit of a prover key name ([`Circuit::key_name`]).
    pub fn from_key_name(key: &str) -> Option<(Variant, Circuit)> {
        Variant::ALL.into_iter().find_map(|v| {
            Circuit::ALL
                .into_iter()
                .find(|c| c.key_name(v) == key)
                .map(|c| (v, c))
        })
    }
}

// ----- hashes ----------------------------------------------------------------------

/// The contract's `referee_id(secret)`:
/// `persistentHash<Vector<2, Bytes<32>>>([pad(32, "metis:stake:referee"), secret])`,
/// SHA-256 of the 64 bytes.
pub fn referee_id(secret: &Bytes32) -> Bytes32 {
    const TAG: &[u8] = b"metis:stake:referee";
    let mut pad = ZERO;
    pad[..TAG.len()].copy_from_slice(TAG);
    let mut h = Sha256::new();
    h.update(pad);
    h.update(secret);
    h.finalize().into()
}

// ----- the ledger ------------------------------------------------------------------

/// Ledger field indices.
pub mod field {
    pub const STAKES: u8 = 0;
    pub const OUTCOMES: u8 = 1;
    pub const COUNT: usize = 2;
}

/// `SettleMode`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettleMode {
    Referee = 0,
    SelfSettle = 1,
}

/// `Forfeit`: where a missed week's NIGHT goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Forfeit {
    Address = 0,
    Lock = 1,
}

/// `Outcome` of a paid week.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Met = 0,
    Missed = 1,
    Expired = 2,
}

impl SettleMode {
    pub fn from_u8(n: u8) -> Option<Self> {
        match n {
            0 => Some(Self::Referee),
            1 => Some(Self::SelfSettle),
            _ => None,
        }
    }
}

impl Forfeit {
    pub fn from_u8(n: u8) -> Option<Self> {
        match n {
            0 => Some(Self::Address),
            1 => Some(Self::Lock),
            _ => None,
        }
    }
}

impl Outcome {
    pub fn from_u8(n: u8) -> Option<Self> {
        match n {
            0 => Some(Self::Met),
            1 => Some(Self::Missed),
            2 => Some(Self::Expired),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Outcome::Met => "met",
            Outcome::Missed => "missed",
            Outcome::Expired => "expired",
        }
    }
}

/// The `Stake` struct, as stored under its id.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stake {
    /// The staker's `UserAddress` (refund address).
    pub staker: Bytes32,
    pub referee: Bytes32,
    pub mode: SettleMode,
    pub forfeit: Forfeit,
    /// The forfeit address's `UserAddress`; zero in lock mode.
    pub forfeit_to: Bytes32,
    /// STAR per week.
    pub per_week: u64,
    /// Start of week 0, UNIX seconds.
    pub start: u64,
    pub weeks: u8,
    pub grace: u32,
}

impl Stake {
    /// The NIGHT (STAR) the stake locks: `per_week × weeks`.
    pub fn total(&self) -> u128 {
        u128::from(self.per_week) * u128::from(self.weeks)
    }

    /// End of week `k` (exclusive) in build `v`.
    pub fn week_end(&self, v: Variant, k: u8) -> Result<u64> {
        (u64::from(k) + 1)
            .checked_mul(v.week_secs())
            .and_then(|d| self.start.checked_add(d))
            .ok_or_else(|| anyhow!("week {k}'s end is out of range"))
    }

    /// End of week `k`'s grace period in build `v`.
    pub fn grace_end(&self, v: Variant, k: u8) -> Result<u64> {
        self.week_end(v, k)?
            .checked_add(u64::from(self.grace))
            .ok_or_else(|| anyhow!("week {k}'s grace end is out of range"))
    }

    /// Who week `k` pays and how much, if settled `met` (or expired): the
    /// staker, the forfeit address, or nobody (a missed week in lock mode).
    pub fn payee(&self, met: bool) -> Option<Bytes32> {
        if met {
            Some(self.staker)
        } else if self.forfeit == Forfeit::Address {
            Some(self.forfeit_to)
        } else {
            None
        }
    }
}

/// `Stake`'s alignment: staker, referee, mode, forfeit, forfeit_to,
/// per_week, start, weeks, grace.
pub fn stake_alignment() -> Alignment {
    Alignment::concat(&[
        Bytes32::alignment(),
        Bytes32::alignment(),
        u8::alignment(),
        u8::alignment(),
        Bytes32::alignment(),
        u64::alignment(),
        u64::alignment(),
        u8::alignment(),
        u32::alignment(),
    ])
}

/// A `Stake` as the contract stores it (`_descriptor_9.toValue`).
pub fn stake_value(s: &Stake) -> AlignedValue {
    AlignedValue::concat(&[
        AlignedValue::from(s.staker),
        AlignedValue::from(s.referee),
        AlignedValue::from(s.mode as u8),
        AlignedValue::from(s.forfeit as u8),
        AlignedValue::from(s.forfeit_to),
        AlignedValue::from(s.per_week),
        AlignedValue::from(s.start),
        AlignedValue::from(s.weeks),
        AlignedValue::from(s.grace),
    ])
}

fn atom_le(atom: &ValueAtom, max: usize, what: &str) -> Result<u128> {
    ensure!(atom.0.len() <= max, "{what}: {} bytes", atom.0.len());
    let mut out = [0u8; 16];
    out[..atom.0.len()].copy_from_slice(&atom.0);
    Ok(u128::from_le_bytes(out))
}

fn atom_bytes32(atom: &ValueAtom, what: &str) -> Result<Bytes32> {
    ensure!(atom.0.len() <= 32, "{what}: {} bytes", atom.0.len());
    let mut out = ZERO;
    out[..atom.0.len()].copy_from_slice(&atom.0);
    Ok(out)
}

fn small<T: TryFrom<u128>>(atom: &ValueAtom, max: usize, what: &str) -> Result<T> {
    let n = atom_le(atom, max, what)?;
    T::try_from(n).map_err(|_| anyhow!("{what}: {n} out of range"))
}

/// Decode a stored `Stake`.
pub fn to_stake(v: &AlignedValue) -> Result<Stake> {
    ensure!(
        v.alignment == stake_alignment(),
        "a stake with alignment {:?}",
        v.alignment
    );
    let [
        staker,
        referee,
        mode,
        forfeit,
        forfeit_to,
        per_week,
        start,
        weeks,
        grace,
    ] = v.value.0.as_slice()
    else {
        bail!("a stake of {} atoms, not 9", v.value.0.len());
    };
    let mode: u8 = small(mode, 1, "mode")?;
    let forfeit: u8 = small(forfeit, 1, "forfeit")?;
    Ok(Stake {
        staker: atom_bytes32(staker, "staker")?,
        referee: atom_bytes32(referee, "referee")?,
        mode: SettleMode::from_u8(mode).ok_or_else(|| anyhow!("settle mode {mode}"))?,
        forfeit: Forfeit::from_u8(forfeit).ok_or_else(|| anyhow!("forfeit kind {forfeit}"))?,
        forfeit_to: atom_bytes32(forfeit_to, "forfeit_to")?,
        per_week: small(per_week, 8, "per_week")?,
        start: small(start, 8, "start")?,
        weeks: small(weeks, 1, "weeks")?,
        grace: small(grace, 4, "grace")?,
    })
}

fn one_atom<'a>(v: &'a AlignedValue, want: &Alignment, what: &str) -> Result<&'a ValueAtom> {
    ensure!(&v.alignment == want, "{what}: alignment {:?}", v.alignment);
    let [atom] = v.value.0.as_slice() else {
        bail!("{what}: not one atom");
    };
    Ok(atom)
}

fn to_bytes32(v: &AlignedValue, what: &str) -> Result<Bytes32> {
    atom_bytes32(one_atom(v, &Bytes32::alignment(), what)?, what)
}

fn to_u8(v: &AlignedValue, what: &str) -> Result<u8> {
    small(one_atom(v, &u8::alignment(), what)?, 1, what)
}

fn cell<'a>(v: &'a StateValue<Db>, what: &str) -> Result<&'a AlignedValue> {
    match v {
        StateValue::Cell(c) => Ok(c),
        _ => bail!("{what} is not a cell"),
    }
}

type StateMap = midnight_storage::storage::HashMap<AlignedValue, StateValue<Db>, Db>;

fn map<'a>(v: &'a StateValue<Db>, what: &str) -> Result<&'a StateMap> {
    match v {
        StateValue::Map(m) => Ok(m),
        _ => bail!("{what} is not a map"),
    }
}

/// The stake contract's ledger: every stake and every paid week.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StakeLedger {
    pub stakes: BTreeMap<Bytes32, Stake>,
    /// stake id → week → outcome; a week is here once paid.
    pub outcomes: BTreeMap<Bytes32, BTreeMap<u8, Outcome>>,
}

impl StakeLedger {
    /// Decode the contract's ledger (`ContractState::data`).
    pub fn from_data(data: &StateValue<Db>) -> Result<Self> {
        let not_stake = |why: &str| anyhow!("not a Metis stake contract: {why}");
        let StateValue::Array(top) = data else {
            return Err(not_stake("its ledger is not an array"));
        };
        let (Some(stakes), Some(outcomes), field::COUNT) = (top.get(0), top.get(1), top.len())
        else {
            return Err(not_stake("its ledger doesn't have two fields"));
        };
        let stakes = map(stakes, "stakes")?
            .iter()
            .map(|kv| {
                Ok((
                    to_bytes32(&kv.0, "stake id")?,
                    to_stake(cell(&kv.1, "stake")?)?,
                ))
            })
            .collect::<Result<BTreeMap<_, _>>>()?;
        let outcomes = map(outcomes, "outcomes")?
            .iter()
            .map(|kv| {
                let id = to_bytes32(&kv.0, "outcomes id")?;
                let weeks = map(&kv.1, "a stake's outcomes")?
                    .iter()
                    .map(|w| {
                        let k = to_u8(&w.0, "week")?;
                        let o = to_u8(cell(&w.1, "outcome")?, "outcome")?;
                        Ok((
                            k,
                            Outcome::from_u8(o).ok_or_else(|| anyhow!("outcome {o}"))?,
                        ))
                    })
                    .collect::<Result<BTreeMap<_, _>>>()?;
                Ok((id, weeks))
            })
            .collect::<Result<BTreeMap<_, _>>>()?;
        Ok(Self { stakes, outcomes })
    }

    pub fn stake(&self, id: &Bytes32) -> Option<&Stake> {
        self.stakes.get(id)
    }

    /// Week `k` of stake `id`'s outcome, if paid.
    pub fn outcome(&self, id: &Bytes32, k: u8) -> Option<Outcome> {
        self.outcomes.get(id).and_then(|w| w.get(&k)).copied()
    }

    /// NIGHT (STAR) stake `id` still holds for weeks not paid yet, and what
    /// it keeps for good (missed weeks in lock mode).
    pub fn held(&self, id: &Bytes32) -> Option<(u128, u128)> {
        let s = self.stakes.get(id)?;
        let paid = self.outcomes.get(id);
        let unpaid = (0..s.weeks)
            .filter(|k| paid.is_none_or(|p| !p.contains_key(k)))
            .count();
        let locked = paid.map_or(0, |p| {
            p.values()
                .filter(|o| **o == Outcome::Missed && s.forfeit == Forfeit::Lock)
                .count()
        });
        let per = u128::from(s.per_week);
        Some((per * unpaid as u128, per * locked as u128))
    }
}
