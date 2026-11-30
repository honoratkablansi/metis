//! Batch anchoring (`docs/TEAMS.md` §6.3): the fee payer collects the ids
//! of events the policy anchors, builds a SHA-256 Merkle tree of them and
//! records only the root on-chain (`anchor_batch`). Each event then gets a
//! receipt anyone can check: recompute the root from the event id and the
//! path, and find the root in the contract.
//!
//! Leaves and inner nodes use different hash domains, so a leaf can never
//! pass for a node. An odd node at the end of a level moves up unchanged.

use anyhow::{Result, anyhow, ensure};
use serde::{Deserialize, Serialize};

use super::crypto::{from_hex_n, hash, to_hex};
use super::event::EventId;

fn leaf(id: &EventId) -> [u8; 32] {
    hash("anchor-leaf", &[id])
}

fn node(l: &[u8; 32], r: &[u8; 32]) -> [u8; 32] {
    hash("anchor-node", &[l, r])
}

/// The root of a batch (ids in the order given).
pub fn root(ids: &[EventId]) -> Result<[u8; 32]> {
    ensure!(!ids.is_empty(), "an empty batch has no root");
    let mut level: Vec<[u8; 32]> = ids.iter().map(leaf).collect();
    while level.len() > 1 {
        level = level
            .chunks(2)
            .map(|p| {
                if p.len() == 2 {
                    node(&p[0], &p[1])
                } else {
                    p[0]
                }
            })
            .collect();
    }
    Ok(level[0])
}

/// A step of a path: the sibling, and whether it sits on the left.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Step {
    pub sibling: String,
    pub left: bool,
}

/// Proof that an event id is in an anchored batch.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Receipt {
    pub event: String,
    pub root: String,
    pub path: Vec<Step>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tx_hash: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub block_height: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub block_time_ms: Option<u64>,
}

/// Receipts for every id in a batch, all with the same root.
pub fn receipts(ids: &[EventId]) -> Result<Vec<Receipt>> {
    let r = root(ids)?;
    let mut levels: Vec<Vec<[u8; 32]>> = vec![ids.iter().map(leaf).collect()];
    while levels.last().expect("never empty").len() > 1 {
        let next = levels
            .last()
            .expect("never empty")
            .chunks(2)
            .map(|p| {
                if p.len() == 2 {
                    node(&p[0], &p[1])
                } else {
                    p[0]
                }
            })
            .collect();
        levels.push(next);
    }
    Ok(ids
        .iter()
        .enumerate()
        .map(|(i, id)| {
            let mut path = vec![];
            let mut idx = i;
            for level in &levels[..levels.len() - 1] {
                let sib = idx ^ 1;
                if sib < level.len() {
                    path.push(Step {
                        sibling: to_hex(&level[sib]),
                        left: sib < idx,
                    });
                }
                idx /= 2;
            }
            Receipt {
                event: to_hex(id),
                root: to_hex(&r),
                path,
                tx_hash: None,
                block_height: None,
                block_time_ms: None,
            }
        })
        .collect())
}

impl Receipt {
    /// The root this receipt leads to for `event`, or an error if the
    /// receipt is for another event or damaged.
    pub fn verify(&self, event: &EventId) -> Result<[u8; 32]> {
        ensure!(
            self.event == to_hex(event),
            "the receipt is for another event"
        );
        let mut cur = leaf(event);
        for step in &self.path {
            let sib: [u8; 32] =
                from_hex_n(&step.sibling).map_err(|_| anyhow!("damaged receipt"))?;
            cur = if step.left {
                node(&sib, &cur)
            } else {
                node(&cur, &sib)
            };
        }
        let claimed: [u8; 32] = from_hex_n(&self.root).map_err(|_| anyhow!("damaged receipt"))?;
        ensure!(
            cur == claimed,
            "the receipt's path doesn't lead to its root"
        );
        Ok(claimed)
    }
}

/// Where each event was anchored: receipts from `anchor.receipts` events
/// whose path leads to a root the contract holds. Event id → (block height,
/// block time in ms).
///
/// Only receipts posted by the policy's fee payer count (the block height
/// and time in them are the payer's claim; the root itself is checked
/// against the contract), and the earliest block wins, so the result
/// doesn't depend on map order.
pub fn verified(
    view: &super::view::TeamView,
    state: &super::contract::TeamState,
    policy: &super::policy::Policy,
) -> std::collections::HashMap<EventId, (i64, i64)> {
    let mut out: std::collections::HashMap<EventId, (i64, i64)> = std::collections::HashMap::new();
    let payer: Option<[u8; 32]> = from_hex_n(&policy.fee_payer.who).ok();
    for f in &view.feed {
        if f.author.is_none() || f.author != payer {
            continue;
        }
        let Some(super::event::Body::AnchorReceipts {
            block_height,
            block_time_ms,
            receipts,
            ..
        }) = view.bodies.get(&f.id)
        else {
            continue;
        };
        for r in receipts {
            let Ok(event) = from_hex_n::<32>(&r.event) else {
                continue;
            };
            if let Ok(root) = r.verify(&event)
                && state.anchors.contains(&root)
            {
                let entry = out.entry(event).or_insert((*block_height, *block_time_ms));
                if *block_height < entry.0 {
                    *entry = (*block_height, *block_time_ms);
                }
            }
        }
    }
    out
}

/// Valid events the policy anchors that no verified receipt covers yet,
/// oldest first, with their claimed times.
pub fn unanchored(
    view: &super::view::TeamView,
    state: &super::contract::TeamState,
    policy: &super::policy::Policy,
) -> Vec<(EventId, String)> {
    let done = verified(view, state, policy);
    let mut out: Vec<(EventId, String)> = view
        .feed
        .iter()
        .filter(|f| policy.anchor.covers(f.kind) && !done.contains_key(&f.id))
        .map(|f| (f.id, f.time.clone()))
        .collect();
    out.sort_by(|a, b| a.1.cmp(&b.1));
    out
}

/// When to send a batch (the policy's `anchor_batch`).
pub struct Batcher {
    pub max_ids: usize,
    pub every: std::time::Duration,
    pending: Vec<EventId>,
    since: Option<std::time::Instant>,
}

impl Batcher {
    pub fn new(max_ids: usize, every: std::time::Duration) -> Self {
        Self {
            max_ids: max_ids.clamp(1, 256),
            every,
            pending: vec![],
            since: None,
        }
    }

    pub fn add(&mut self, id: EventId) {
        if !self.pending.contains(&id) {
            self.since.get_or_insert_with(std::time::Instant::now);
            self.pending.push(id);
        }
    }

    pub fn pending(&self) -> usize {
        self.pending.len()
    }

    /// A batch to send now, if one is due: full, or the oldest id waited
    /// long enough. Taken ids are removed; put them back with
    /// [`Batcher::put_back`] if sending fails.
    pub fn take_due(&mut self, now: std::time::Instant) -> Option<Vec<EventId>> {
        let due = self.pending.len() >= self.max_ids
            || self
                .since
                .is_some_and(|s| now.duration_since(s) >= self.every);
        if !due || self.pending.is_empty() {
            return None;
        }
        let n = self.pending.len().min(self.max_ids);
        let batch: Vec<EventId> = self.pending.drain(..n).collect();
        self.since = (!self.pending.is_empty()).then_some(now);
        Some(batch)
    }

    pub fn put_back(&mut self, batch: Vec<EventId>) {
        let mut b = batch;
        b.append(&mut self.pending);
        self.pending = b;
        self.since.get_or_insert_with(std::time::Instant::now);
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;

    fn ids(n: u8) -> Vec<EventId> {
        (0..n).map(|i| [i; 32]).collect()
    }

    #[test]
    fn every_receipt_verifies_for_every_size() {
        for n in 1..=17u8 {
            let batch = ids(n);
            let r = root(&batch).unwrap();
            let rs = receipts(&batch).unwrap();
            for (id, rc) in batch.iter().zip(&rs) {
                assert_eq!(rc.verify(id).unwrap(), r, "n={n}");
            }
        }
        assert!(root(&[]).is_err());
    }

    #[test]
    fn forged_receipts_fail() {
        let batch = ids(5);
        let rs = receipts(&batch).unwrap();
        assert!(rs[0].verify(&batch[1]).is_err(), "another event's receipt");
        let mut bad = rs[2].clone();
        bad.path[0].left = !bad.path[0].left;
        assert!(bad.verify(&batch[2]).is_err());
        let mut bad = rs[2].clone();
        bad.root = to_hex(&[0; 32]);
        assert!(bad.verify(&batch[2]).is_err());
        // An inner node can't pass for a leaf.
        let r4 = root(&batch[..4]).unwrap();
        let pair = root(&batch[..2]).unwrap();
        assert_ne!(root(&[pair]).unwrap(), pair);
        let _ = r4;
    }

    #[test]
    fn batcher_sends_when_full_or_late() {
        let t0 = Instant::now();
        let mut b = Batcher::new(3, Duration::from_secs(600));
        b.add([1; 32]);
        b.add([1; 32]);
        b.add([2; 32]);
        assert_eq!(b.pending(), 2);
        assert!(b.take_due(t0).is_none());
        b.add([3; 32]);
        b.add([4; 32]);
        assert_eq!(b.take_due(t0).unwrap(), vec![[1; 32], [2; 32], [3; 32]]);
        assert!(b.take_due(t0).is_none());
        assert_eq!(
            b.take_due(t0 + Duration::from_secs(601)).unwrap(),
            vec![[4; 32]]
        );
        b.put_back(vec![[4; 32]]);
        assert_eq!(b.pending(), 1);
    }
}
