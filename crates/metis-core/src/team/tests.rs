//! Scenario tests for the acceptance rules (`docs/TEAMS.md` §11, T0).

use std::collections::BTreeSet;

use super::crypto::to_hex;
use super::event::{Body, Draft, Event, InviteSecret, Sealing, TaskDef, TeamKey, wrap_key};
use super::identity::{IdentityRoot, KeyGeneration};
use super::keystore::MemoryKeyStore;
use super::verify::{Evaluation, Facts, Membership, Reason, Role, Secrets, Status, evaluate};
use super::{Identity, LogPosition};

const TEAM: &str = "6f1c2b9e-0000-4000-8000-000000000001";

struct Person {
    me: Identity,
    root: IdentityRoot,
    pos: LogPosition,
    clock: u32,
}

impl Person {
    fn new(b: u8) -> Self {
        let root = IdentityRoot::from_bytes([b; 32]);
        let store = MemoryKeyStore::default();
        let me = Identity::restore(&root.phrase(), 0, &store).unwrap();
        Person {
            me,
            root,
            pos: LogPosition::default(),
            clock: 0,
        }
    }

    fn id(&self) -> [u8; 32] {
        self.me.id
    }

    fn post(&mut self, body: Body, sealing: Sealing<'_>) -> Event {
        self.clock += 1;
        let time = format!("2026-11-21T10:{:02}:00Z", self.clock);
        self.pos
            .append(TEAM, &self.me, time, &body, sealing)
            .unwrap()
    }

    fn rotate(&mut self) {
        let store = MemoryKeyStore::default();
        self.me.rotate(&self.root.phrase(), &store).unwrap();
    }

    fn secrets(&self, keys: &[TeamKey], invites: &[InviteSecret]) -> Secrets {
        Secrets {
            me: Some((self.id(), self.me.keys.generations.clone())),
            team_keys: keys.to_vec(),
            invites: invites.to_vec(),
        }
    }
}

fn facts(leads: &[&Person]) -> Facts {
    Facts {
        team: TEAM.into(),
        leads: leads.iter().map(|p| p.id()).collect(),
        membership: Membership::Roster,
        chain_members: BTreeSet::new(),
        anon_anchored: BTreeSet::new(),
    }
}

fn comment(text: &str) -> Body {
    Body::Comment {
        task: "task-1".into(),
        text: text.into(),
        reply_to: None,
        replaces: None,
    }
}

fn status(e: &Evaluation, ev: &Event) -> Status {
    e.status(&ev.id()).cloned().expect("evaluated")
}

/// A lead with a team key, and a member who joined by invite and was
/// certified and given the key.
struct World {
    lead: Person,
    member: Person,
    key: TeamKey,
    invite: InviteSecret,
    events: Vec<Event>,
}

fn world() -> World {
    let mut lead = Person::new(1);
    let mut member = Person::new(2);
    let key = TeamKey::generate(0).unwrap();
    let invite = InviteSecret::generate().unwrap();
    let mut events = vec![];
    events.push(lead.post(
        Body::Identity {
            name: "Lea".into(),
            chain: None,
        },
        Sealing::Team(&key),
    ));
    events.push(member.post(
        Body::Identity {
            name: "Max".into(),
            chain: None,
        },
        Sealing::Invite(&invite),
    ));
    events.push(lead.post(
        Body::MemberCertify {
            member: to_hex(&member.id()),
            name: "Max".into(),
        },
        Sealing::Team(&key),
    ));
    let wrap = wrap_key(
        TEAM,
        &key,
        &member.id(),
        0,
        &member.me.current().public().exchange,
    )
    .unwrap();
    events.push(lead.post(
        Body::KeyEpoch {
            epoch: 0,
            key_id: to_hex(&key.id()),
            wraps: vec![wrap],
        },
        Sealing::Plain,
    ));
    World {
        lead,
        member,
        key,
        invite,
        events,
    }
}

#[test]
fn join_certify_and_key_delivery() {
    let mut w = world();
    let c = w.member.post(comment("on it"), Sealing::Team(&w.key));
    w.events.push(c.clone());

    // The lead's view: everything valid, Max is a member.
    let e = evaluate(
        &facts(&[&w.lead]),
        &w.lead.secrets(&[w.key.clone()], &[w.invite.clone()]),
        &w.events,
    );
    for ev in &w.events {
        assert_eq!(status(&e, ev), Status::Valid, "{:?}", ev.seq);
    }
    let max = &e.people[&w.member.id()];
    assert_eq!(max.role, Role::Member);
    assert_eq!(max.name.as_deref(), Some("Max"));
    assert_eq!(e.people[&w.lead.id()].role, Role::Lead);

    // The member's view, holding only the invite: the team key is learned
    // from the lead's key.epoch, and then everything opens.
    let e = evaluate(
        &facts(&[&w.lead]),
        &w.member.secrets(&[], &[w.invite.clone()]),
        &w.events,
    );
    assert_eq!(e.keys, vec![w.key.clone()]);
    assert_eq!(status(&e, &c), Status::Valid);
    assert_eq!(e.current_key(), Some(&w.key));

    // An outsider with nothing can't read anything.
    let outsider = Person::new(9);
    let e = evaluate(&facts(&[&w.lead]), &outsider.secrets(&[], &[]), &w.events);
    assert_eq!(status(&e, &c), Status::Pending(Reason::NoKey));
}

#[test]
fn uncertified_join_waits_and_members_cant_lead() {
    let mut lead = Person::new(1);
    let mut stranger = Person::new(3);
    let key = TeamKey::generate(0).unwrap();
    let invite = InviteSecret::generate().unwrap();
    let a = lead.post(
        Body::Identity {
            name: "Lea".into(),
            chain: None,
        },
        Sealing::Team(&key),
    );
    let j = stranger.post(
        Body::Identity {
            name: "Sam".into(),
            chain: None,
        },
        Sealing::Invite(&invite),
    );
    let c = stranger.post(comment("hi"), Sealing::Team(&key));
    let e = evaluate(
        &facts(&[&lead]),
        &lead.secrets(std::slice::from_ref(&key), std::slice::from_ref(&invite)),
        &[a, j.clone(), c.clone()],
    );
    assert_eq!(
        status(&e, &j),
        Status::Pending(Reason::AwaitingCertification)
    );
    assert_eq!(status(&e, &c), Status::Pending(Reason::NotMember));
    assert_eq!(e.people[&stranger.id()].role, Role::Requested);
    assert_eq!(e.people[&stranger.id()].name.as_deref(), Some("Sam"));

    // A certified member still can't publish tasks.
    let mut w = world();
    let p = w.member.post(
        Body::TaskPublish {
            task: "t".into(),
            def: TaskDef {
                title: "x".into(),
                ..Default::default()
            },
        },
        Sealing::Team(&w.key),
    );
    w.events.push(p.clone());
    let e = evaluate(
        &facts(&[&w.lead]),
        &w.lead.secrets(&[w.key.clone()], &[w.invite.clone()]),
        &w.events,
    );
    assert_eq!(status(&e, &p), Status::Rejected(Reason::LeadOnly));
}

#[test]
fn tampering_gaps_and_forks() {
    let mut w = world();
    let c2 = w.member.post(comment("two"), Sealing::Team(&w.key));
    let c3 = w.member.post(comment("three"), Sealing::Team(&w.key));
    let secrets = w.lead.secrets(&[w.key.clone()], &[w.invite.clone()]);
    let f = facts(&[&w.lead]);

    // c3 without c2: waits.
    let mut evs = w.events.clone();
    evs.push(c3.clone());
    let e = evaluate(&f, &secrets, &evs);
    assert_eq!(
        status(&e, &c3),
        Status::Pending(Reason::Gap { missing_seq: 2 })
    );
    // c2 arrives: both valid.
    evs.push(c2.clone());
    let e = evaluate(&f, &secrets, &evs);
    assert_eq!(status(&e, &c2), Status::Valid);
    assert_eq!(status(&e, &c3), Status::Valid);

    // A changed byte: the signature fails.
    let mut bytes = c3.to_bytes();
    let pos = bytes.windows(6).position(|w| w == b"\"time\"").unwrap();
    bytes[pos + 20] ^= 1; // inside the time value
    if let Ok(t) = Event::from_bytes(&bytes) {
        let mut evs2 = w.events.clone();
        evs2.extend([c2.clone(), t.clone()]);
        let e = evaluate(&f, &secrets, &evs2);
        assert_eq!(status(&e, &t), Status::Rejected(Reason::BadSignature));
    }

    // Two different events at seq 2 (same key): a fork, both rejected.
    let mut other = Person::new(2);
    other.pos = LogPosition {
        seq: 1,
        tip: Some(w.events[1].id()),
    };
    let alt = other.post(comment("alternative two"), Sealing::Team(&w.key));
    assert_eq!(alt.seq, 2);
    let mut evs3 = w.events.clone();
    evs3.extend([c2.clone(), alt.clone(), c3.clone()]);
    let e = evaluate(&f, &secrets, &evs3);
    assert_eq!(status(&e, &c2), Status::Rejected(Reason::Fork { seq: 2 }));
    assert_eq!(status(&e, &alt), Status::Rejected(Reason::Fork { seq: 2 }));
    assert_eq!(status(&e, &c3), Status::Rejected(Reason::Fork { seq: 2 }));
    assert_eq!(e.people[&w.member.id()].forked_at, Some(2));
}

#[test]
fn stolen_key_rotation() {
    let mut w = world();
    let good = w.member.post(comment("real"), Sealing::Team(&w.key));
    // A thief copies the member's device keys (generation 0) and position.
    let mut thief = Person::new(2);
    thief.pos = w.member.pos;
    let t1 = thief.post(comment("fake one"), Sealing::Team(&w.key));
    let t2 = thief.post(comment("fake two"), Sealing::Team(&w.key));
    // The thief also tries to rewrite history before the theft.
    let mut thief_alt = Person::new(2);
    thief_alt.pos = LogPosition {
        seq: 1,
        tip: Some(w.events[1].id()),
    };
    let rewrite = thief_alt.post(comment("rewritten"), Sealing::Team(&w.key));

    // The owner rotates with their phrase and vouches for `good`.
    w.member.rotate();
    let body = w.member.pos.rotation_body();
    let rot = w.member.post(body, Sealing::Team(&w.key));
    assert_eq!(rot.key_gen, 1);
    let after = w
        .member
        .post(comment("after rotation"), Sealing::Team(&w.key));

    let mut evs = w.events.clone();
    evs.extend([
        good.clone(),
        t1.clone(),
        t2.clone(),
        rewrite.clone(),
        rot.clone(),
        after.clone(),
    ]);
    let e = evaluate(
        &facts(&[&w.lead]),
        &w.lead.secrets(&[w.key.clone()], &[w.invite.clone()]),
        &evs,
    );
    assert_eq!(status(&e, &good), Status::Valid);
    assert_eq!(status(&e, &rot), Status::Valid);
    assert_eq!(status(&e, &after), Status::Valid);
    assert_eq!(
        status(&e, &t1),
        Status::Rejected(Reason::ReplacedKey {
            generation: 0,
            after_seq: 2
        })
    );
    assert_eq!(
        status(&e, &t2),
        Status::Rejected(Reason::ReplacedKey {
            generation: 0,
            after_seq: 2
        })
    );
    assert_eq!(
        status(&e, &rewrite),
        Status::Rejected(Reason::NotOnGoodChain)
    );
    assert_eq!(e.people[&w.member.id()].generations.len(), 2);

    // The thief can't rotate: a generation-1 key from anything but the
    // owner's root doesn't match the commitment, so the key log is refused.
    let impostor = IdentityRoot::from_bytes([77; 32]);
    let mut forged_log = w.member.root.key_log(0);
    forged_log.rotations.push(super::identity::Rotation::sign(
        &w.member.id(),
        impostor.establishment(1),
        &impostor.generation(1),
    ));
    let forged = Draft {
        team: TEAM,
        author: w.member.id(),
        seq: 3,
        prev: good.id(),
        time: "x".into(),
        body: &Body::KeyRotate {
            last_good_seq: 3,
            last_good_id: Some(to_hex(&t1.id())),
        },
        sealing: Sealing::Team(&w.key),
        key_log: Some(forged_log),
    }
    .sign(&impostor.generation(1))
    .unwrap();
    let mut evs2 = w.events.clone();
    evs2.extend([good.clone(), t1.clone(), forged.clone()]);
    let e = evaluate(
        &facts(&[&w.lead]),
        &w.lead.secrets(&[w.key.clone()], &[w.invite.clone()]),
        &evs2,
    );
    assert!(matches!(
        status(&e, &forged),
        Status::Rejected(Reason::KeyLog(_))
    ));
    assert_eq!(
        status(&e, &t1),
        Status::Valid,
        "without the owner's rotation the thief's event stands"
    );
}

#[test]
fn rotated_member_still_receives_keys_sent_to_old_generation() {
    let mut w = world();
    w.member.rotate();
    // Old generation's secrets are kept, so the key.epoch wrapped for
    // generation 0 still opens.
    let e = evaluate(
        &facts(&[&w.lead]),
        &w.member.secrets(&[], &[w.invite.clone()]),
        &w.events,
    );
    assert_eq!(e.keys, vec![w.key.clone()]);
    let _: &KeyGeneration = w.member.me.current();
}

#[test]
fn revocation_cuts_off_later_events() {
    let mut w = world();
    let c2 = w.member.post(comment("before"), Sealing::Team(&w.key));
    let c3 = w.member.post(comment("after"), Sealing::Team(&w.key));
    let r = w.lead.post(
        Body::MemberRevoke {
            member: to_hex(&w.member.id()),
            last_seq: 2,
            reason: None,
        },
        Sealing::Team(&w.key),
    );
    let mut evs = w.events.clone();
    evs.extend([c2.clone(), c3.clone(), r]);
    let e = evaluate(
        &facts(&[&w.lead]),
        &w.lead.secrets(&[w.key.clone()], &[w.invite.clone()]),
        &evs,
    );
    assert_eq!(status(&e, &c2), Status::Valid);
    assert_eq!(
        status(&e, &c3),
        Status::Rejected(Reason::Revoked { after_seq: 2 })
    );
    assert_eq!(e.people[&w.member.id()].role, Role::Removed);
}

#[test]
fn revocation_by_a_non_lead_is_ignored() {
    let mut w = world();
    let mut other = Person::new(4);
    let r = other.post(
        Body::MemberRevoke {
            member: to_hex(&w.member.id()),
            last_seq: 0,
            reason: None,
        },
        Sealing::Team(&w.key),
    );
    let c = w.member.post(comment("still here"), Sealing::Team(&w.key));
    let mut evs = w.events.clone();
    evs.extend([r, c.clone()]);
    let e = evaluate(
        &facts(&[&w.lead]),
        &w.lead.secrets(&[w.key.clone()], &[w.invite.clone()]),
        &evs,
    );
    assert_eq!(status(&e, &c), Status::Valid);
}

#[test]
fn co_leads_and_key_races() {
    let mut a = Person::new(1);
    let mut b = Person::new(5);
    let k1 = TeamKey::generate(1).unwrap();
    let k2 = TeamKey::generate(1).unwrap();
    let k0 = TeamKey::generate(0).unwrap();
    let ea = a.post(
        Body::Identity {
            name: "A".into(),
            chain: None,
        },
        Sealing::Team(&k0),
    );
    let eb = b.post(
        Body::Identity {
            name: "B".into(),
            chain: None,
        },
        Sealing::Team(&k0),
    );
    // Both leads publish tasks.
    let def = TaskDef {
        title: "T".into(),
        ..Default::default()
    };
    let pa = a.post(
        Body::TaskPublish {
            task: "t".into(),
            def: def.clone(),
        },
        Sealing::Team(&k1),
    );
    let pb = b.post(
        Body::TaskEdit {
            task: "t".into(),
            def,
        },
        Sealing::Team(&k2),
    );
    let f = facts(&[&a, &b]);
    let e = evaluate(
        &f,
        &a.secrets(&[k0.clone(), k1.clone(), k2.clone()], &[]),
        &[ea, eb, pa.clone(), pb.clone()],
    );
    assert_eq!(status(&e, &pa), Status::Valid);
    assert_eq!(status(&e, &pb), Status::Valid);
    // Two keys for epoch 1: everyone picks the same one.
    let pick = e.current_key().unwrap().clone();
    assert_eq!(pick.epoch, 1);
    assert_eq!(pick.id(), k1.id().min(k2.id()));
}

#[test]
fn wrong_team_unknown_author_and_anonymous() {
    let w = world();
    let mut lead2 = Person::new(1);
    lead2.pos = w.lead.pos;
    let other_team = {
        lead2.clock += 1;
        lead2
            .pos
            .append(
                "another-team",
                &lead2.me,
                "x".into(),
                &comment("x"),
                Sealing::Team(&w.key),
            )
            .unwrap()
    };
    // A member whose identity event we never got.
    let mut ghost = Person::new(6);
    ghost.pos = LogPosition {
        seq: 1,
        tip: Some([1; 32]),
    };
    let g = ghost.post(comment("boo"), Sealing::Team(&w.key));

    let mut evs = w.events.clone();
    evs.extend([other_team.clone(), g.clone()]);
    let f = facts(&[&w.lead]);
    let e = evaluate(
        &f,
        &w.lead.secrets(std::slice::from_ref(&w.key), std::slice::from_ref(&w.invite)),
        &evs,
    );
    assert_eq!(status(&e, &other_team), Status::Rejected(Reason::WrongTeam));
    assert_eq!(status(&e, &g), Status::Pending(Reason::UnknownAuthor));

    // Anonymous events: refused outside anonymous mode, waiting for an
    // anchored proof inside it, valid once anchored.
    let mut anon = w.events[0].clone();
    anon.author = super::event::Author::Anon;
    let e = evaluate(&f, &w.lead.secrets(std::slice::from_ref(&w.key), &[]), &[anon.clone()]);
    assert_eq!(status(&e, &anon), Status::Rejected(Reason::NotMember));
    let mut fa = f.clone();
    fa.membership = Membership::Anonymous;
    let e = evaluate(&fa, &w.lead.secrets(std::slice::from_ref(&w.key), &[]), &[anon.clone()]);
    assert_eq!(status(&e, &anon), Status::Pending(Reason::AwaitingAnchor));
}

#[test]
fn chain_membership_mode() {
    let mut w = world();
    let c = w.member.post(comment("hi"), Sealing::Team(&w.key));
    let mut evs = w.events.clone();
    evs.push(c.clone());
    let mut f = facts(&[&w.lead]);
    f.membership = Membership::Chain;
    // Certified by a signed event but not in the contract: not a member.
    let e = evaluate(
        &f,
        &w.lead.secrets(&[w.key.clone()], &[w.invite.clone()]),
        &evs,
    );
    assert_eq!(status(&e, &c), Status::Pending(Reason::NotMember));
    f.chain_members.insert(w.member.id());
    let e = evaluate(
        &f,
        &w.lead.secrets(&[w.key.clone()], &[w.invite.clone()]),
        &evs,
    );
    assert_eq!(status(&e, &c), Status::Valid);
}

#[test]
fn identity_create_and_rotate_with_store() {
    let store = MemoryKeyStore::default();
    let (mut me, root) = Identity::create(&store).unwrap();
    assert!(Identity::create(&store).is_err(), "one identity per device");
    let phrase = root.phrase();
    drop(root);
    let before = me.current().public();
    assert!(
        me.rotate(&IdentityRoot::from_bytes([3; 32]).phrase(), &store)
            .is_err()
    );
    me.rotate(&phrase, &store).unwrap();
    assert_ne!(me.current().public(), before);
    assert_eq!(me.key_log.verify(&me.id).unwrap().len(), 2);
    let stored = store.keys.lock().unwrap().clone().unwrap();
    assert_eq!(stored.generations.len(), 2);
    // A new computer: the phrase alone rebuilds the same identity.
    let other = MemoryKeyStore::default();
    let again = Identity::restore(&phrase, 1, &other).unwrap();
    assert_eq!(again.id, me.id);
    assert_eq!(again.current().public(), me.current().public());
}

#[test]
/// Security review (2026-11-21): a key.epoch signed with a lead's replaced
/// key is rejected, and its key must not be installed.
fn stolen_lead_key_cannot_plant_a_team_key() {
    let lead_root = IdentityRoot::from_bytes([1; 32]);
    let member_root = IdentityRoot::from_bytes([2; 32]);
    let (lead, member) = (lead_root.id(), member_root.id());
    let k0 = TeamKey::generate(0).unwrap();
    let inv = InviteSecret::generate().unwrap();
    let t = |n: u32| format!("2026-11-21T10:{n:02}:00Z");
    let g0 = lead_root.generation(0);
    let e1 = Draft {
        team: TEAM,
        author: lead,
        seq: 1,
        prev: super::event::ZERO,
        time: t(1),
        body: &Body::Identity {
            name: "L".into(),
            chain: None,
        },
        sealing: Sealing::Team(&k0),
        key_log: Some(lead_root.key_log(0)),
    }
    .sign(&g0)
    .unwrap();
    let e2 = Draft {
        team: TEAM,
        author: lead,
        seq: 2,
        prev: e1.id(),
        time: t(2),
        body: &Body::MemberCertify {
            member: to_hex(&member),
            name: "M".into(),
        },
        sealing: Sealing::Team(&k0),
        key_log: None,
    }
    .sign(&g0)
    .unwrap();
    let w = wrap_key(
        TEAM,
        &k0,
        &member,
        0,
        &member_root.generation(0).public().exchange,
    )
    .unwrap();
    let e3 = Draft {
        team: TEAM,
        author: lead,
        seq: 3,
        prev: e2.id(),
        time: t(3),
        body: &Body::KeyEpoch {
            epoch: 0,
            key_id: to_hex(&k0.id()),
            wraps: vec![w],
        },
        sealing: Sealing::Plain,
        key_log: None,
    }
    .sign(&g0)
    .unwrap();
    // Owner rotates to gen 1 and vouches for e1..e3.
    let e4 = Draft {
        team: TEAM,
        author: lead,
        seq: 4,
        prev: e3.id(),
        time: t(4),
        body: &Body::KeyRotate {
            last_good_seq: 3,
            last_good_id: Some(to_hex(&e3.id())),
        },
        sealing: Sealing::Team(&k0),
        key_log: Some(lead_root.key_log(1)),
    }
    .sign(&lead_root.generation(1))
    .unwrap();
    // Member's join request.
    let m1 = Draft {
        team: TEAM,
        author: member,
        seq: 1,
        prev: super::event::ZERO,
        time: t(1),
        body: &Body::Identity {
            name: "M".into(),
            chain: None,
        },
        sealing: Sealing::Invite(&inv),
        key_log: Some(member_root.key_log(0)),
    }
    .sign(&member_root.generation(0))
    .unwrap();
    // Thief with the lead's replaced gen-0 key injects a team key it knows.
    let evil = TeamKey {
        epoch: u32::MAX,
        key: [0x66; 32],
    };
    let w = wrap_key(
        TEAM,
        &evil,
        &member,
        0,
        &member_root.generation(0).public().exchange,
    )
    .unwrap();
    let thief = Draft {
        team: TEAM,
        author: lead,
        seq: 5,
        prev: e4.id(),
        time: t(5),
        body: &Body::KeyEpoch {
            epoch: evil.epoch,
            key_id: to_hex(&evil.id()),
            wraps: vec![w],
        },
        sealing: Sealing::Plain,
        key_log: None,
    }
    .sign(&g0)
    .unwrap();
    let facts = Facts {
        team: TEAM.into(),
        leads: BTreeSet::from([lead]),
        membership: Membership::Roster,
        chain_members: BTreeSet::new(),
        anon_anchored: BTreeSet::new(),
    };
    let secrets = Secrets {
        me: Some((member, vec![member_root.generation(0)])),
        team_keys: vec![],
        invites: vec![inv],
    };
    let ev = evaluate(
        &facts,
        &secrets,
        &[e1, e2, e3, e4.clone(), m1, thief.clone()],
    );
    assert!(matches!(ev.status(&thief.id()), Some(Status::Rejected(_))));
    assert_eq!(ev.status(&e4.id()), Some(&Status::Valid));
    assert_eq!(
        ev.current_key().map(|k| k.key),
        Some(k0.key),
        "only the real lead's key is used"
    );
    assert!(ev.keys.iter().all(|k| k.key != [0x66; 32]));
}

#[test]
fn anonymous_posts_count_once_anchored() {
    let w = world();
    let mut f = facts(&[&w.lead]);
    f.membership = Membership::Anonymous;
    let body = comment("someone on the team says hi");
    let anon =
        super::event::Event::anonymous(TEAM, &w.key, "2026-11-21T11:00:00Z".into(), &body).unwrap();
    let back = super::event::Event::from_bytes(&anon.to_bytes()).unwrap();
    assert_eq!(back, anon);
    let mut evs = w.events.clone();
    evs.push(anon.clone());
    // Certified members still post signed updates in an anonymous team.
    let e = evaluate(
        &f,
        &w.lead.secrets(std::slice::from_ref(&w.key), std::slice::from_ref(&w.invite)),
        &evs,
    );
    assert_eq!(e.people[&w.member.id()].role, Role::Member);
    assert_eq!(status(&e, &anon), Status::Pending(Reason::AwaitingAnchor));
    f.anon_anchored.insert(anon.id());
    let e = evaluate(
        &f,
        &w.lead.secrets(std::slice::from_ref(&w.key), std::slice::from_ref(&w.invite)),
        &evs,
    );
    assert_eq!(status(&e, &anon), Status::Valid);
    assert_eq!(e.events[&anon.id()].body, Some(body));
    // Lead-only and identity kinds can't be anonymous.
    assert!(
        super::event::Event::anonymous(
            TEAM,
            &w.key,
            "t".into(),
            &Body::TaskRemove { task: "x".into() }
        )
        .is_err()
    );
}
