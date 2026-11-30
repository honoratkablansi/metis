//! Which events to believe (`docs/TEAMS.md` §2.2, §4, §5).
//!
//! [`evaluate`] is a pure function of the team's facts (leads and membership
//! mode, read from the team contract), the secrets this device holds, and
//! every event received so far, in any order. It is re-run whenever
//! something new arrives, so a late rotation or revocation can turn events
//! that looked valid into rejected ones. Nothing is ever shown as real until
//! it comes out [`Status::Valid`].

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use super::crypto::{from_hex_n, to_hex};
use super::event::{Author, Body, Enc, Event, EventId, InviteSecret, TeamKey, ZERO, unwrap_key};
use super::identity::{Establishment, IdentityId, KeyGeneration};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Membership {
    /// Leads certify members by signed events (§4.1).
    Roster,
    /// Members are listed in the team contract (§4.2).
    Chain,
    /// Merkle membership proofs (§4.3).
    Anonymous,
}

/// What the chain says about the team.
#[derive(Clone, Debug)]
pub struct Facts {
    pub team: String,
    pub leads: BTreeSet<IdentityId>,
    pub membership: Membership,
    /// Mode `Chain`: identities listed in the contract.
    pub chain_members: BTreeSet<IdentityId>,
    /// Ids of anonymous events anchored with a valid membership proof.
    pub anon_anchored: BTreeSet<EventId>,
}

/// What this device can decrypt with.
#[derive(Default)]
pub struct Secrets {
    /// Our identity and every key generation we still have (for unwrapping
    /// team keys sent to an older generation).
    pub me: Option<(IdentityId, Vec<KeyGeneration>)>,
    pub team_keys: Vec<TeamKey>,
    pub invites: Vec<InviteSecret>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reason {
    WrongTeam,
    KeyLog(String),
    /// No key log for the author yet (their identity event hasn't arrived).
    UnknownAuthor,
    /// Signed with a key generation we don't know yet.
    UnknownKeyGeneration(u32),
    BadSignature,
    /// We hold no key that opens the body (yet).
    NoKey,
    UnreadableBody,
    /// Signed with a replaced key after the owner's last good event.
    ReplacedKey {
        generation: u32,
        after_seq: u64,
    },
    /// Signed with a replaced key, not on the chain the owner vouched for.
    NotOnGoodChain,
    /// Waiting for an earlier event of this author.
    Gap {
        missing_seq: u64,
    },
    /// Its predecessor isn't the author's accepted event before it.
    BrokenChain,
    /// Two different events with the same sequence number.
    Fork {
        seq: u64,
    },
    /// A join request no lead has certified (yet).
    AwaitingCertification,
    NotMember,
    Revoked {
        after_seq: u64,
    },
    LeadOnly,
    /// Anonymous event without an anchored membership proof (yet).
    AwaitingAnchor,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    Valid,
    /// Might become valid when more arrives.
    Pending(Reason),
    Rejected(Reason),
}

#[derive(Clone, Debug)]
pub struct Evaluated {
    pub status: Status,
    pub body: Option<Body>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Lead,
    Member,
    /// Has sent a join request.
    Requested,
    Removed,
}

#[derive(Clone, Debug)]
pub struct Person {
    pub id: IdentityId,
    pub name: Option<String>,
    pub role: Role,
    pub generations: Vec<Establishment>,
    pub forked_at: Option<u64>,
    pub revoked_after: Option<u64>,
    /// The author's last accepted event.
    pub tip: Option<(u64, EventId)>,
}

impl Person {
    pub fn current(&self) -> Option<&Establishment> {
        self.generations.last()
    }
}

#[derive(Debug, Default)]
pub struct Evaluation {
    pub events: HashMap<EventId, Evaluated>,
    pub people: BTreeMap<IdentityId, Person>,
    /// Team keys unwrapped from `key.epoch` events, with the ones we had.
    pub keys: Vec<TeamKey>,
}

impl Evaluation {
    pub fn status(&self, id: &EventId) -> Option<&Status> {
        self.events.get(id).map(|e| &e.status)
    }

    pub fn valid(&self) -> impl Iterator<Item = (&EventId, &Body)> {
        self.events
            .iter()
            .filter_map(|(id, e)| match (&e.status, &e.body) {
                (Status::Valid, Some(b)) => Some((id, b)),
                _ => None,
            })
    }

    /// The key to encrypt new events with: the highest epoch, then the
    /// lowest key id (so co-leads racing on an epoch converge).
    pub fn current_key(&self) -> Option<&TeamKey> {
        self.keys
            .iter()
            .max_by(|a, b| a.epoch.cmp(&b.epoch).then(b.id().cmp(&a.id())))
    }
}

/// Keys only come from `key.epoch` events that end up Valid (a rejected
/// event, e.g. one signed with a lead's replaced key, must not plant a
/// key), so evaluation runs to a fixed point: evaluate with the keys known
/// so far, learn keys from the Valid `key.epoch` events, repeat.
pub fn evaluate(facts: &Facts, secrets: &Secrets, events: &[Event]) -> Evaluation {
    let mut known: Vec<TeamKey> = secrets.team_keys.clone();
    for _ in 0..32 {
        let e = evaluate_with(facts, secrets, events, &known);
        let mut ids: Vec<_> = known.iter().map(TeamKey::id).collect();
        ids.sort();
        let mut new_ids: Vec<_> = e.keys.iter().map(TeamKey::id).collect();
        new_ids.sort();
        if ids == new_ids {
            return e;
        }
        known = e.keys.clone();
    }
    evaluate_with(facts, secrets, events, &known)
}

fn evaluate_with(
    facts: &Facts,
    secrets: &Secrets,
    events: &[Event],
    known: &[TeamKey],
) -> Evaluation {
    let mut out = Evaluation::default();
    let mut by_id: HashMap<EventId, &Event> = HashMap::new();
    for ev in events {
        by_id.entry(ev.id()).or_insert(ev);
    }
    let set = |out: &mut Evaluation, id: EventId, status: Status| {
        out.events
            .entry(id)
            .or_insert(Evaluated {
                status: Status::Valid,
                body: None,
            })
            .status = status;
    };

    // 1. Team, author, key logs, signatures.
    let mut authors: BTreeMap<IdentityId, Vec<EventId>> = BTreeMap::new();
    let mut anon: Vec<EventId> = vec![];
    for (id, ev) in &by_id {
        out.events.insert(
            *id,
            Evaluated {
                status: Status::Valid,
                body: None,
            },
        );
        if ev.team != facts.team {
            set(&mut out, *id, Status::Rejected(Reason::WrongTeam));
            continue;
        }
        match ev.author {
            Author::Id(a) => authors.entry(a).or_default().push(*id),
            Author::Anon => anon.push(*id),
        }
    }
    let mut generations: HashMap<IdentityId, Vec<Establishment>> = HashMap::new();
    let mut sig_ok: HashSet<EventId> = HashSet::new();
    for (author, ids) in &authors {
        let mut best: Option<Vec<Establishment>> = None;
        for id in ids {
            if let Some(log) = &by_id[id].key_log {
                match log.verify(author) {
                    Ok(gens) => {
                        if best.as_ref().is_none_or(|b| gens.len() > b.len()) {
                            best = Some(gens);
                        }
                    }
                    Err(e) => set(
                        &mut out,
                        *id,
                        Status::Rejected(Reason::KeyLog(e.to_string())),
                    ),
                }
            }
        }
        let Some(gens) = best else {
            for id in ids {
                if out.events[id].status == Status::Valid {
                    set(&mut out, *id, Status::Pending(Reason::UnknownAuthor));
                }
            }
            continue;
        };
        for id in ids {
            if out.events[id].status != Status::Valid {
                continue;
            }
            let ev = by_id[id];
            match gens.get(ev.key_gen as usize) {
                None => set(
                    &mut out,
                    *id,
                    Status::Pending(Reason::UnknownKeyGeneration(ev.key_gen)),
                ),
                Some(e) if ev.signature_valid(&e.sign) => {
                    sig_ok.insert(*id);
                }
                Some(_) => set(&mut out, *id, Status::Rejected(Reason::BadSignature)),
            }
        }
        generations.insert(*author, gens);
    }

    // 2. Decrypt with the keys known so far (see `evaluate`).
    let keys: HashMap<[u8; 8], TeamKey> = known.iter().map(|k| (k.id(), k.clone())).collect();
    let invites: HashMap<[u8; 16], [u8; 32]> =
        secrets.invites.iter().map(|i| (i.id(), i.key())).collect();
    let mut bodies: HashMap<EventId, Body> = HashMap::new();
    loop {
        let mut progress = false;
        for id in &sig_ok {
            if bodies.contains_key(id) {
                continue;
            }
            let ev = by_id[id];
            let body = match ev.enc {
                Enc::Plain => ev.open(None),
                Enc::Team(kid) => keys
                    .get(&kid)
                    .filter(|k| k.epoch == ev.epoch)
                    .and_then(|k| ev.open(Some(&k.key))),
                Enc::Invite(iid) => invites.get(&iid).and_then(|k| ev.open(Some(k))),
            };
            let Some(body) = body else { continue };
            progress = true;
            bodies.insert(*id, body);
        }
        if !progress {
            break;
        }
    }
    for id in &sig_ok {
        if !bodies.contains_key(id) && by_id[id].enc == Enc::Plain {
            set(&mut out, *id, Status::Rejected(Reason::UnreadableBody));
        }
    }

    // 3. Each author's chain: rotations, gaps, forks.
    let mut accepted: HashSet<EventId> = HashSet::new();
    let mut people: BTreeMap<IdentityId, Person> = BTreeMap::new();
    for (author, ids) in &authors {
        let Some(gens) = generations.get(author) else {
            continue;
        };
        let mut person = Person {
            id: *author,
            name: None,
            role: Role::Requested,
            generations: gens.clone(),
            forked_at: None,
            revoked_after: None,
            tip: None,
        };
        let mine: Vec<EventId> = ids
            .iter()
            .filter(|id| sig_ok.contains(*id) && out.events[*id].status == Status::Valid)
            .copied()
            .collect();
        // Rotations: (new generation, last good seq, last good id).
        let rotations: Vec<(u32, u64, Option<EventId>)> = mine
            .iter()
            .filter_map(|id| match bodies.get(id) {
                Some(Body::KeyRotate {
                    last_good_seq,
                    last_good_id,
                }) => Some((
                    by_id[id].key_gen,
                    *last_good_seq,
                    last_good_id.as_deref().and_then(|h| from_hex_n(h).ok()),
                )),
                _ => None,
            })
            .collect();
        let ancestors = |tip: EventId| -> HashSet<EventId> {
            let mut set = HashSet::new();
            let mut cur = tip;
            while let Some(ev) = by_id.get(&cur) {
                if ev.author != Author::Id(*author) || !set.insert(cur) {
                    break;
                }
                cur = ev.prev;
            }
            set
        };
        let mut live: Vec<EventId> = vec![];
        for id in &mine {
            let ev = by_id[id];
            let mut verdict = None;
            for (g, last_seq, last_id) in &rotations {
                if *g <= ev.key_gen {
                    continue;
                }
                if ev.seq > *last_seq {
                    verdict = Some(Reason::ReplacedKey {
                        generation: ev.key_gen,
                        after_seq: *last_seq,
                    });
                    break;
                }
                if let Some(tip) = last_id
                    && !ancestors(*tip).contains(id)
                {
                    verdict = Some(Reason::NotOnGoodChain);
                    break;
                }
            }
            match verdict {
                Some(r) => set(&mut out, *id, Status::Rejected(r)),
                None => live.push(*id),
            }
        }
        live.sort_by_key(|id| by_id[id].seq);
        let mut expected_prev = ZERO;
        let mut seq = 1u64;
        let mut i = 0;
        while i < live.len() {
            let group: Vec<EventId> = live[i..]
                .iter()
                .take_while(|id| by_id[*id].seq == seq)
                .copied()
                .collect();
            if group.is_empty() {
                for id in &live[i..] {
                    set(
                        &mut out,
                        *id,
                        Status::Pending(Reason::Gap { missing_seq: seq }),
                    );
                }
                break;
            }
            let (matching, broken): (Vec<_>, Vec<_>) = group
                .iter()
                .partition(|id| by_id[*id].prev == expected_prev);
            for id in broken {
                set(&mut out, id, Status::Rejected(Reason::BrokenChain));
            }
            match matching.len() {
                0 => {
                    for id in &live[i + group.len()..] {
                        set(
                            &mut out,
                            *id,
                            Status::Pending(Reason::Gap { missing_seq: seq }),
                        );
                    }
                    break;
                }
                1 => {
                    accepted.insert(matching[0]);
                    person.tip = Some((seq, matching[0]));
                    expected_prev = matching[0];
                    seq += 1;
                    i += group.len();
                }
                _ => {
                    person.forked_at = Some(seq);
                    for id in &live[i..] {
                        set(&mut out, *id, Status::Rejected(Reason::Fork { seq }));
                    }
                    break;
                }
            }
        }
        people.insert(*author, person);
    }

    // 4. Membership and roles.
    let is_lead = |a: &IdentityId| facts.leads.contains(a);
    let mut certified: BTreeMap<IdentityId, String> = BTreeMap::new();
    let mut revoked: BTreeMap<IdentityId, u64> = BTreeMap::new();
    for id in &accepted {
        let Some(author) = by_id[id].author.id() else {
            continue;
        };
        if !is_lead(&author) {
            continue;
        }
        match bodies.get(id) {
            Some(Body::MemberCertify { member, name }) => {
                if let Ok(m) = from_hex_n::<32>(member) {
                    certified.insert(m, name.clone());
                }
            }
            Some(Body::MemberRevoke {
                member, last_seq, ..
            }) => {
                if let Ok(m) = from_hex_n::<32>(member) {
                    let e = revoked.entry(m).or_insert(*last_seq);
                    *e = (*e).min(*last_seq);
                }
            }
            _ => {}
        }
    }
    let member = |a: &IdentityId| match facts.membership {
        Membership::Roster => certified.contains_key(a),
        Membership::Chain => facts.chain_members.contains(a),
        // Signed updates in an anonymous team come from certified members,
        // as in a roster team; anonymous ones are checked on-chain (step 5).
        Membership::Anonymous => certified.contains_key(a),
    };
    for (author, person) in people.iter_mut() {
        person.role = if is_lead(author) {
            Role::Lead
        } else if revoked.contains_key(author) {
            Role::Removed
        } else if member(author) {
            Role::Member
        } else {
            Role::Requested
        };
        person.revoked_after = revoked.get(author).copied();
        if let Some(name) = certified.get(author) {
            person.name = Some(name.clone());
        }
    }
    for id in &accepted {
        let ev = by_id[id];
        let Some(author) = ev.author.id() else {
            continue;
        };
        let body = bodies.get(id);
        let lead = is_lead(&author);
        let status = if let (Some(after), false) = (revoked.get(&author), lead) {
            if ev.seq > *after {
                Some(Status::Rejected(Reason::Revoked { after_seq: *after }))
            } else {
                None
            }
        } else {
            None
        };
        let status = status.unwrap_or_else(|| {
            if body.is_none() {
                Status::Pending(Reason::NoKey)
            } else if !lead && !member(&author) && !revoked.contains_key(&author) {
                match body {
                    Some(Body::Identity { .. }) => Status::Pending(Reason::AwaitingCertification),
                    _ => Status::Pending(Reason::NotMember),
                }
            } else if body.is_some_and(|b| b.lead_only()) && !lead {
                Status::Rejected(Reason::LeadOnly)
            } else {
                Status::Valid
            }
        });
        if let (
            Status::Valid | Status::Pending(Reason::AwaitingCertification),
            Some(Body::Identity { name, .. }),
        ) = (&status, body)
            && let Some(p) = people.get_mut(&author)
            && (p.name.is_none() || !certified.contains_key(&author))
        {
            p.name = Some(name.clone());
        }
        set(&mut out, *id, status);
    }
    // Events still marked Valid but never accepted were cut off by a gap,
    // fork or rotation above; anything else left Valid without a chain
    // position is not trusted.
    for (id, e) in out.events.iter_mut() {
        if e.status == Status::Valid && !accepted.contains(id) && by_id[id].author != Author::Anon {
            e.status = Status::Pending(Reason::BrokenChain);
        }
    }

    // 5. Anonymous events: valid only when anchored with a proof.
    for id in anon {
        let status = if facts.membership != Membership::Anonymous {
            Status::Rejected(Reason::NotMember)
        } else if !facts.anon_anchored.contains(&id) {
            Status::Pending(Reason::AwaitingAnchor)
        } else {
            let ev = by_id[&id];
            let body = match ev.enc {
                Enc::Team(kid) => keys
                    .get(&kid)
                    .filter(|k| k.epoch == ev.epoch)
                    .and_then(|k| ev.open(Some(&k.key))),
                _ => None,
            };
            match body {
                Some(b)
                    if b.lead_only()
                        || matches!(b, Body::Identity { .. } | Body::KeyRotate { .. }) =>
                {
                    Status::Rejected(Reason::LeadOnly)
                }
                Some(b) => {
                    bodies.insert(id, b);
                    Status::Valid
                }
                None => Status::Pending(Reason::NoKey),
            }
        };
        set(&mut out, id, status);
    }

    // Learn keys from Valid key.epoch events by leads only, whose header
    // epoch matches the body's. The result is rebuilt from scratch each
    // round (the device's own keys plus what Valid events give), so a key
    // learned from an event that a later round rejects is dropped again.
    let mut keys: HashMap<[u8; 8], TeamKey> = secrets
        .team_keys
        .iter()
        .map(|k| (k.id(), k.clone()))
        .collect();
    if let Some((me, my_gens)) = &secrets.me {
        for (id, e) in &out.events {
            if e.status != Status::Valid {
                continue;
            }
            let ev = by_id[id];
            let Some(Body::KeyEpoch {
                epoch,
                key_id,
                wraps,
            }) = bodies.get(id)
            else {
                continue;
            };
            if ev.epoch != *epoch || !ev.author.id().is_some_and(|a| facts.leads.contains(&a)) {
                continue;
            }
            for w in wraps {
                for g in my_gens {
                    if let Some(k) = unwrap_key(&facts.team, *epoch, me, g, w)
                        && to_hex(&k.id()) == *key_id
                    {
                        keys.insert(k.id(), k);
                    }
                }
            }
        }
    }
    for (id, e) in out.events.iter_mut() {
        e.body = bodies.remove(id);
    }
    out.people = people;
    out.keys = keys.into_values().collect();
    out.keys.sort_by_key(|k| (k.epoch, k.id()));
    out
}
