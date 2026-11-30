//! A person's ids in a team contract, and the team's facts as the contract
//! states them (`docs/TEAMS.md` §3, §4.2).
//!
//! Chain secrets are per team (`contract::team_chain_secret`), so the same
//! person isn't linkable across teams on-chain. The *next* commitment needs
//! the next key generation's secret, which only the recovery phrase gives:
//! creating an on-chain team, or being added as a co-lead or on-chain member,
//! asks for the phrase once.

use std::collections::BTreeSet;

use anyhow::{Result, ensure};

use super::Identity;
use super::contract::{self, TeamState, lead_id, member_id, next_commitment, payer_id};
use super::identity::{IdentityId, IdentityRoot, KeyGeneration};
use super::verify::{Facts, Membership};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChainRole {
    Lead,
    Member,
}

/// What the contract needs to know about one person, for one team.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct ChainIds {
    pub id: [u8; 32],
    pub next: [u8; 32],
    pub identity: IdentityId,
}

impl std::fmt::Debug for ChainIds {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "ChainIds({})", super::crypto::to_hex(&self.id))
    }
}

fn team_secret(generation: &KeyGeneration, team: &uuid::Uuid) -> [u8; 32] {
    contract::team_chain_secret(generation.chain_secret(), team)
}

fn id_for(role: ChainRole, secret: &[u8; 32]) -> [u8; 32] {
    match role {
        ChainRole::Lead => lead_id(secret),
        ChainRole::Member => member_id(secret),
    }
}

/// Ids for generation `gen` of the identity behind `root` (needs the phrase).
pub fn ids_from_root(
    root: &IdentityRoot,
    generation: u32,
    team: &uuid::Uuid,
    role: ChainRole,
) -> ChainIds {
    let now = team_secret(&root.generation(generation), team);
    let next = team_secret(&root.generation(generation + 1), team);
    ChainIds {
        id: id_for(role, &now),
        next: next_commitment(&next),
        identity: root.id(),
    }
}

/// The current per-team secret, from the keys this device holds.
pub fn current_secret(me: &Identity, team: &uuid::Uuid) -> [u8; 32] {
    team_secret(me.current(), team)
}

/// The secret of a given generation (the device keeps old ones).
pub fn secret_of(me: &Identity, generation: u32, team: &uuid::Uuid) -> Option<[u8; 32]> {
    me.keys
        .generations
        .iter()
        .find(|g| g.generation == generation)
        .map(|g| team_secret(g, team))
}

/// The team wallet's payer secret when a lead's device pays: stable across
/// that lead's key rotations (derived from generation 0, which the device
/// keeps), so the policy's payer id doesn't change with every rotation.
pub fn payer_secret(me: &Identity, team: &uuid::Uuid) -> Result<[u8; 32]> {
    let g0 = secret_of(me, 0, team)
        .ok_or_else(|| anyhow::anyhow!("this device doesn't hold its first key generation"))?;
    Ok(super::crypto::hash("team-payer", &[&g0]))
}

pub fn payer_chain_id(me: &Identity, team: &uuid::Uuid) -> Result<[u8; 32]> {
    Ok(payer_id(&payer_secret(me, team)?))
}

/// The team's facts from the contract: leads and on-chain members by
/// identity id.
pub fn facts(team: &str, membership: Membership, state: &TeamState) -> Facts {
    let leads: BTreeSet<IdentityId> = state
        .current_leads()
        .filter_map(|id| state.lead_identity.get(id).copied())
        .collect();
    let chain_members: BTreeSet<IdentityId> = state.member_identity.values().copied().collect();
    Facts {
        team: team.to_string(),
        leads,
        membership,
        chain_members,
        anon_anchored: state.anon_anchors.clone(),
    }
}

/// Our anonymous secret in a team (stable: derived from generation 0, which
/// the device keeps), and the leaf the contract stores for it.
pub fn anon_secret(me: &Identity, team: &uuid::Uuid) -> Result<[u8; 32]> {
    let g0 = me
        .keys
        .generations
        .iter()
        .find(|g| g.generation == 0)
        .ok_or_else(|| anyhow::anyhow!("this device doesn't hold its first key generation"))?;
    Ok(contract::team_anon_secret(g0.chain_secret(), team))
}

pub fn anon_leaf(me: &Identity, team: &uuid::Uuid) -> Result<[u8; 32]> {
    Ok(contract::anon_leaf(&anon_secret(me, team)?))
}

/// Which of our generations' ids is a lead (or member) now, if any.
pub fn my_generation(
    me: &Identity,
    team: &uuid::Uuid,
    state: &TeamState,
    role: ChainRole,
) -> Option<u32> {
    me.keys.generations.iter().rev().find_map(|g| {
        let id = id_for(role, &team_secret(g, team));
        let present = match role {
            ChainRole::Lead => state.is_lead(&id),
            ChainRole::Member => state.members.contains_key(&id),
        };
        present.then_some(g.generation)
    })
}

/// `(old_id, new_id, new_next_commitment, next_secret)` for an on-chain rotation.
pub type RotationArgs = ([u8; 32], [u8; 32], [u8; 32], [u8; 32]);

/// The arguments of a rotation on-chain for generation `from` → `from + 1`
/// (needs the phrase for the commitment to `from + 2`).
pub fn rotation(
    root: &IdentityRoot,
    from: u32,
    team: &uuid::Uuid,
    role: ChainRole,
) -> Result<RotationArgs> {
    let old = ids_from_root(root, from, team, role);
    let new = ids_from_root(root, from + 1, team, role);
    let next_secret = team_secret(&root.generation(from + 1), team);
    ensure!(
        next_commitment(&next_secret) == old.next,
        "internal: commitment mismatch"
    );
    Ok((old.id, new.id, new.next, next_secret))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::team::keystore::MemoryKeyStore;

    #[test]
    fn device_and_phrase_agree_and_teams_are_unlinkable() {
        let root = IdentityRoot::from_bytes([4; 32]);
        let me = Identity::restore(&root.phrase(), 1, &MemoryKeyStore::default()).unwrap();
        let t1 = uuid::Uuid::from_bytes([1; 16]);
        let t2 = uuid::Uuid::from_bytes([2; 16]);
        let from_root = ids_from_root(&root, 1, &t1, ChainRole::Lead);
        assert_eq!(from_root.id, lead_id(&current_secret(&me, &t1)));
        assert_ne!(
            ids_from_root(&root, 1, &t2, ChainRole::Lead).id,
            from_root.id,
            "per-team ids"
        );
        assert_ne!(
            ids_from_root(&root, 1, &t1, ChainRole::Member).id,
            from_root.id,
            "lead and member ids differ"
        );
        // The next commitment can't be computed from what the device holds:
        // it matches generation 2's secret, which the device doesn't have.
        assert!(secret_of(&me, 2, &t1).is_none());
        let (old, new, _, next_secret) = rotation(&root, 1, &t1, ChainRole::Lead).unwrap();
        assert_eq!(old, from_root.id);
        assert_eq!(new, lead_id(&next_secret));
        assert_eq!(
            payer_chain_id(&me, &t1).unwrap(),
            payer_chain_id(&me, &t1).unwrap()
        );
    }
}
