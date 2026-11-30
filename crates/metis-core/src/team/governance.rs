//! Governance (`docs/TEAMS.md` §3.2, §7): proposals as the team sees them.
//!
//! The chain holds proposal hashes and who approved them; the proposal's
//! contents (the contract's `Proposal`, plus the new policy or the prune
//! request it stands for) travel to the team in a `policy.propose` event,
//! encrypted like any other. Every device matches the two, so members see
//! each step, and a lead can approve or adopt with the full proposal.

use anyhow::{Context as _, Result, anyhow, ensure};
use serde::{Deserialize, Serialize};

use super::contract::{Proposal, ProposalKind, TeamState};
use super::crypto::{from_b64, from_hex_n, hash, to_b64, to_hex};
use super::event::{Body, EventId};
use super::identity::IdentityId;
use super::policy::Policy;
use super::view::TeamView;
use crate::notary::canonical_json;

/// Which events to prune (`docs/TEAMS.md` §7).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PruneRequest {
    pub team: String,
    /// Events claimed before this date (YYYY-MM-DD) go.
    pub before: String,
}

impl PruneRequest {
    pub fn hash(&self) -> [u8; 32] {
        hash(
            "prune",
            &[&canonical_json(
                &serde_json::to_value(self).expect("serializes"),
            )],
        )
    }
}

/// What a `policy.propose` event carries.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProposalDoc {
    pub kind: u8,
    pub a: String,
    pub b: String,
    pub c: String,
    pub inactive_secs: u64,
    pub notice_secs: u64,
    pub nonce: String,
    /// set_policy: the new policy's bytes (base64).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub policy: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prune: Option<PruneRequest>,
    /// add_lead: the new lead's display name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

impl ProposalDoc {
    pub fn new(p: &Proposal) -> Self {
        Self {
            kind: p.kind as u8,
            a: to_hex(&p.a),
            b: to_hex(&p.b),
            c: to_hex(&p.c),
            inactive_secs: p.inactive_secs,
            notice_secs: p.notice_secs,
            nonce: to_hex(&p.nonce),
            policy: None,
            prune: None,
            name: None,
        }
    }

    pub fn proposal(&self) -> Result<Proposal> {
        Ok(Proposal {
            kind: ProposalKind::from_u8(self.kind)
                .ok_or_else(|| anyhow!("unknown proposal kind {}", self.kind))?,
            a: from_hex_n(&self.a)?,
            b: from_hex_n(&self.b)?,
            c: from_hex_n(&self.c)?,
            inactive_secs: self.inactive_secs,
            notice_secs: self.notice_secs,
            nonce: from_hex_n(&self.nonce)?,
        })
    }

    /// The new policy of a set_policy proposal, checked against the hash
    /// the proposal names.
    pub fn new_policy(&self) -> Result<Option<Policy>> {
        let Some(b64) = &self.policy else {
            return Ok(None);
        };
        let p = Policy::from_bytes(&from_b64(b64)?)?;
        let prop = self.proposal()?;
        ensure!(prop.a == p.hash(), "the policy doesn't match the proposal");
        ensure!(
            prop.inactive_secs == p.inactive_secs() && prop.notice_secs == p.notice_secs(),
            "durations differ from the policy"
        );
        Ok(Some(p))
    }

    pub fn body(&self) -> Body {
        Body::PolicyPropose {
            what: match ProposalKind::from_u8(self.kind) {
                Some(ProposalKind::SetPolicy) => "policy",
                Some(ProposalKind::AddLead) => "add_lead",
                Some(ProposalKind::RemoveLead) => "remove_lead",
                Some(ProposalKind::Prune) => "prune",
                Some(ProposalKind::RemoveInactive) => "remove_inactive",
                None => "unknown",
            }
            .into(),
            bytes: to_b64(serde_json::to_string(self).expect("serializes").as_bytes()),
        }
    }

    pub fn from_body(body: &Body) -> Option<Self> {
        let Body::PolicyPropose { bytes, .. } = body else {
            return None;
        };
        serde_json::from_slice(&from_b64(bytes).ok()?).ok()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Stage {
    /// Proposed on-chain, waiting for approvals.
    Open {
        approved: usize,
        missing: Vec<[u8; 32]>,
    },
    /// Every lead approved; anyone can adopt it.
    Ready,
    /// remove_inactive: the notice period is running.
    Notice {
        deadline: u64,
    },
    Adopted,
    /// The event exists but the chain doesn't know the proposal (yet).
    NotOnChain,
}

#[derive(Clone, Debug)]
pub struct Pending {
    pub event: EventId,
    pub by: Option<IdentityId>,
    pub time: String,
    pub doc: ProposalDoc,
    pub proposal: Proposal,
    pub stage: Stage,
    /// Leads (identity ids) that rejected it in an event.
    pub rejected_by: Vec<IdentityId>,
}

/// Every proposal the team knows, newest first, with its stage on-chain.
pub fn proposals(view: &TeamView, state: &TeamState) -> Vec<Pending> {
    let mut out = vec![];
    for f in &view.feed {
        let Some(body) = view.bodies.get(&f.id) else {
            continue;
        };
        let Some(doc) = ProposalDoc::from_body(body) else {
            continue;
        };
        let Ok(proposal) = doc.proposal() else {
            continue;
        };
        let h = proposal.hash();
        let skip = match proposal.kind {
            ProposalKind::RemoveLead | ProposalKind::RemoveInactive => proposal.a,
            _ => [0; 32],
        };
        let stage = if state.adopted.contains(&h) {
            Stage::Adopted
        } else if let Some(n) = state.notices.get(&h) {
            Stage::Notice {
                deadline: n.deadline,
            }
        } else if let Some(approved) = state.approvals.get(&h) {
            let missing = state.missing_approvals(&h, &skip);
            if missing.is_empty() {
                Stage::Ready
            } else {
                Stage::Open {
                    approved: approved.len(),
                    missing,
                }
            }
        } else {
            Stage::NotOnChain
        };
        let hex = to_hex(&h);
        let rejected_by = view
            .feed
            .iter()
            .filter(|g| matches!(view.bodies.get(&g.id), Some(Body::PolicyReject { hash, .. }) if *hash == hex))
            .filter_map(|g| g.author)
            .collect();
        out.push(Pending {
            event: f.id,
            by: f.author,
            time: f.time.clone(),
            doc,
            proposal,
            stage,
            rejected_by,
        });
    }
    out
}

/// The adopted policy the chain points at, if the team has its bytes.
pub fn active_policy(view: &TeamView, state: &TeamState, stored: Option<&[u8]>) -> Option<Policy> {
    if let Some(bytes) = stored
        && let Ok(p) = Policy::from_bytes(bytes)
        && p.hash() == state.policy
    {
        return Some(p);
    }
    view.bodies
        .values()
        .filter_map(ProposalDoc::from_body)
        .find_map(|d| {
            d.new_policy()
                .ok()
                .flatten()
                .filter(|p| p.hash() == state.policy)
        })
}

/// The adopted prune requests the team knows.
pub fn adopted_prunes(view: &TeamView, state: &TeamState) -> Vec<PruneRequest> {
    view.bodies
        .values()
        .filter_map(ProposalDoc::from_body)
        .filter_map(|d| d.prune)
        .filter(|r| state.prunes.contains(&r.hash()))
        .collect()
}

/// A random nonce for a new proposal.
pub fn nonce() -> Result<[u8; 32]> {
    super::crypto::random32().context("no randomness for the proposal nonce")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::team::policy::Transport;

    #[test]
    fn doc_round_trip_and_policy_check() {
        let mut policy = Policy::new(
            "t",
            "n",
            &[1; 32],
            Transport {
                carrier: "folder".into(),
                folder: Some("/x".into()),
                relay: None,
            },
        );
        policy.retention.min_age_days = 30;
        let p = Proposal::set_policy(
            policy.hash(),
            [2; 32],
            policy.inactive_secs(),
            policy.notice_secs(),
            [3; 32],
        );
        let mut doc = ProposalDoc::new(&p);
        doc.policy = Some(to_b64(&policy.to_bytes()));
        let back = ProposalDoc::from_body(&doc.body()).unwrap();
        assert_eq!(back.proposal().unwrap(), p);
        assert_eq!(back.new_policy().unwrap().unwrap(), policy);
        // A policy that doesn't match the proposal's hash is refused.
        let mut other = policy.clone();
        other.retention.min_age_days = 31;
        doc.policy = Some(to_b64(&other.to_bytes()));
        assert!(doc.new_policy().is_err());
        let r = PruneRequest {
            team: "t".into(),
            before: "2026-01-01".into(),
        };
        assert_ne!(
            r.hash(),
            PruneRequest {
                team: "t".into(),
                before: "2026-01-02".into()
            }
            .hash()
        );
    }
}
