//! What a team looks like after evaluation (`docs/TEAMS.md` §5 "Who owns
//! what", §9): tasks with their commitment, status and thread, and the
//! activity feed. A pure function of the evaluation and the events, so the
//! lead's and members' views agree whenever they hold the same events.
//!
//! Ownership rules:
//! - leads own task definitions: the latest valid publish or edit (by claimed
//!   time, then id) wins;
//! - a task has at most one person committed: the first valid commit while
//!   nobody holds it; only the holder can release it;
//! - status comes from the holder or a lead; others' status events are kept
//!   in the thread but not applied;
//! - comments are never edited; a later comment by the same author can
//!   replace an earlier one.

use std::collections::{BTreeMap, HashMap};

use super::crypto::{from_hex_n, to_hex};
use super::event::{Body, Event, EventId, TaskDef, TaskStatus};
use super::identity::IdentityId;
use super::verify::{Evaluation, Person, Role, Status};

#[derive(Clone, Debug, PartialEq)]
pub struct TaskView {
    pub uuid: String,
    pub def: TaskDef,
    pub removed: bool,
    pub committed: Option<IdentityId>,
    pub status: Option<TaskStatus>,
    pub status_reason: Option<String>,
    /// Comments, commitments, status changes, attachments and notarizations,
    /// oldest first.
    pub thread: Vec<EventId>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FeedEntry {
    pub id: EventId,
    pub time: String,
    pub author: Option<IdentityId>,
    pub kind: &'static str,
    pub task: Option<String>,
    /// For status events by someone who doesn't hold the task, commitments
    /// to a task someone else holds, and the like: shown, but not applied.
    pub applied: bool,
}

#[derive(Clone, Debug, Default)]
pub struct TeamView {
    pub tasks: BTreeMap<String, TaskView>,
    /// Newest first.
    pub feed: Vec<FeedEntry>,
    pub people: BTreeMap<IdentityId, Person>,
    /// Comment ids replaced by later comments.
    pub replaced: HashMap<EventId, EventId>,
    pub bodies: HashMap<EventId, Body>,
    pub rejected: usize,
    pub pending: usize,
}

impl TeamView {
    pub fn name_of(&self, id: &IdentityId) -> String {
        self.people
            .get(id)
            .and_then(|p| p.name.clone())
            .unwrap_or_else(|| format!("{}…", &to_hex(id)[..8]))
    }

    pub fn is_lead(&self, id: &IdentityId) -> bool {
        self.people.get(id).is_some_and(|p| p.role == Role::Lead)
    }

    pub fn tasks_of(&self, person: &IdentityId) -> impl Iterator<Item = &TaskView> {
        self.tasks
            .values()
            .filter(move |t| t.committed.as_ref() == Some(person) && !t.removed)
    }
}

pub fn build(eval: &Evaluation, events: &[Event]) -> TeamView {
    let mut view = TeamView {
        people: eval.people.clone(),
        ..Default::default()
    };
    let mut valid: Vec<(&Event, EventId, &Body)> = vec![];
    for ev in events {
        let id = ev.id();
        match eval.events.get(&id) {
            Some(e) => match (&e.status, &e.body) {
                (Status::Valid, Some(body)) => valid.push((ev, id, body)),
                (Status::Rejected(_), _) => view.rejected += 1,
                _ => view.pending += 1,
            },
            None => view.pending += 1,
        }
    }
    // Claimed time, then author and their own sequence (so one author's
    // events keep their order even within the same millisecond).
    valid.sort_by(|a, b| {
        a.0.time
            .cmp(&b.0.time)
            .then(a.0.author.cmp(&b.0.author))
            .then(a.0.seq.cmp(&b.0.seq))
            .then(a.1.cmp(&b.1))
    });
    valid.dedup_by_key(|v| v.1);
    // Task definitions first, so a commitment or comment that claims an
    // earlier time than the task's publication (clocks differ) still finds it.
    // A commitment, release or status claiming a time before the task was
    // first published is backdated: it isn't applied (it can't take a task
    // from whoever really committed first).
    let mut published_at: HashMap<String, String> = HashMap::new();
    for (ev, _, body) in &valid {
        if let Body::TaskPublish { task, .. } | Body::TaskEdit { task, .. } = body {
            published_at
                .entry(task.clone())
                .or_insert_with(|| ev.time.clone());
        }
    }
    for (_, _, body) in &valid {
        match body {
            Body::TaskPublish { task, def } | Body::TaskEdit { task, def } => {
                let t = view.tasks.entry(task.clone()).or_insert_with(|| TaskView {
                    uuid: task.clone(),
                    def: def.clone(),
                    removed: false,
                    committed: None,
                    status: None,
                    status_reason: None,
                    thread: vec![],
                });
                t.def = def.clone();
                t.removed = false;
            }
            Body::TaskRemove { task } => {
                if let Some(t) = view.tasks.get_mut(task) {
                    t.removed = true;
                }
            }
            _ => {}
        }
    }
    let lead = |a: Option<IdentityId>| {
        a.is_some_and(|a| eval.people.get(&a).is_some_and(|p| p.role == Role::Lead))
    };

    for (ev, id, body) in &valid {
        let author = ev.author.id();
        let mut applied = true;
        let backdated = body
            .task()
            .and_then(|t| published_at.get(t))
            .is_some_and(|p| ev.time < *p)
            && matches!(
                body,
                Body::TaskCommit { .. } | Body::TaskRelease { .. } | Body::TaskStatusChange { .. }
            );
        if backdated {
            if let Some(t) = body.task().and_then(|t| view.tasks.get_mut(t)) {
                t.thread.push(*id);
            }
            view.feed.push(FeedEntry {
                id: *id,
                time: ev.time.clone(),
                author,
                kind: body.kind(),
                task: body.task().map(String::from),
                applied: false,
            });
            view.bodies.insert(*id, (*body).clone());
            continue;
        }
        match body {
            Body::TaskCommit { task } => {
                applied = view.tasks.contains_key(task);
                if let Some(t) = view.tasks.get_mut(task) {
                    match t.committed {
                        None => t.committed = author,
                        Some(holder) if Some(holder) == author => {}
                        Some(_) => applied = false,
                    }
                    t.thread.push(*id);
                }
            }
            Body::TaskRelease { task } => {
                applied = false;
                if let Some(t) = view.tasks.get_mut(task) {
                    if t.committed.is_some() && (t.committed == author || lead(author)) {
                        t.committed = None;
                        applied = true;
                    }
                    t.thread.push(*id);
                }
            }
            Body::TaskStatusChange {
                task,
                status,
                reason,
            } => {
                applied = false;
                if let Some(t) = view.tasks.get_mut(task) {
                    if (t.committed.is_some() && t.committed == author) || lead(author) {
                        t.status = Some(*status);
                        t.status_reason = reason.clone();
                        applied = true;
                    }
                    t.thread.push(*id);
                }
            }
            Body::Comment { task, replaces, .. } => {
                if let Some(old) = replaces.as_deref().and_then(|h| from_hex_n::<32>(h).ok())
                    && valid.iter().any(|(e, oid, b)| {
                        *oid == old && e.author.id() == author && matches!(b, Body::Comment { .. })
                    })
                {
                    view.replaced.insert(old, *id);
                }
                if let Some(t) = view.tasks.get_mut(task) {
                    t.thread.push(*id);
                } else {
                    applied = false;
                }
            }
            // Applied only for a shared week that exists, by someone else.
            Body::HabitVouch { week, .. } => {
                applied = from_hex_n::<32>(week).ok().is_some_and(|w| {
                    valid.iter().any(|(e, oid, b)| {
                        *oid == w && matches!(b, Body::HabitWeek { .. }) && e.author.id() != author
                    })
                });
            }
            Body::Attachment { task, .. } | Body::Notarized { task, .. } => {
                if let Some(t) = view.tasks.get_mut(task) {
                    t.thread.push(*id);
                } else {
                    applied = false;
                }
            }
            _ => {}
        }
        if !matches!(body, Body::KeyEpoch { .. }) {
            view.feed.push(FeedEntry {
                id: *id,
                time: ev.time.clone(),
                author,
                kind: body.kind(),
                task: body.task().map(String::from),
                applied,
            });
        }
        view.bodies.insert(*id, (*body).clone());
    }
    view.feed.reverse();
    view
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;
    use crate::team::event::{InviteSecret, Sealing, TeamKey, wrap_key};
    use crate::team::identity::IdentityRoot;
    use crate::team::keystore::MemoryKeyStore;
    use crate::team::verify::{Facts, Membership, Secrets, evaluate};
    use crate::team::{Identity, LogPosition};

    const TEAM: &str = "team";

    struct P {
        me: Identity,
        pos: LogPosition,
        t: u32,
    }

    impl P {
        fn new(b: u8) -> Self {
            let me = Identity::restore(
                &IdentityRoot::from_bytes([b; 32]).phrase(),
                0,
                &MemoryKeyStore::default(),
            )
            .unwrap();
            P {
                me,
                pos: LogPosition::default(),
                t: 0,
            }
        }
        fn post(&mut self, clock: &mut u32, body: Body, s: Sealing<'_>) -> Event {
            *clock += 1;
            self.t = *clock;
            self.pos
                .append(
                    TEAM,
                    &self.me,
                    format!("2026-11-21T10:{:02}:00Z", clock),
                    &body,
                    s,
                )
                .unwrap()
        }
    }

    #[test]
    fn tasks_commitments_status_and_feed() {
        let mut clock = 0;
        let key = TeamKey::generate(0).unwrap();
        let invite = InviteSecret::generate().unwrap();
        let mut lead = P::new(1);
        let mut max = P::new(2);
        let mut ada = P::new(3);
        let mut evs = vec![lead.post(
            &mut clock,
            Body::Identity {
                name: "Lea".into(),
                chain: None,
            },
            Sealing::Team(&key),
        )];
        for p in [&mut max, &mut ada] {
            let name = if p.me.id == IdentityRoot::from_bytes([2; 32]).id() {
                "Max"
            } else {
                "Ada"
            };
            evs.push(p.post(
                &mut clock,
                Body::Identity {
                    name: name.into(),
                    chain: None,
                },
                Sealing::Invite(&invite),
            ));
            let cert = Body::MemberCertify {
                member: to_hex(&p.me.id),
                name: name.into(),
            };
            evs.push(lead.post(&mut clock, cert, Sealing::Team(&key)));
        }
        let wraps = [&max, &ada]
            .iter()
            .map(|p| wrap_key(TEAM, &key, &p.me.id, 0, &p.me.current().public().exchange).unwrap())
            .collect();
        evs.push(lead.post(
            &mut clock,
            Body::KeyEpoch {
                epoch: 0,
                key_id: to_hex(&key.id()),
                wraps,
            },
            Sealing::Plain,
        ));
        let def = TaskDef {
            title: "Write spec".into(),
            priority: 2,
            ..Default::default()
        };
        evs.push(lead.post(
            &mut clock,
            Body::TaskPublish {
                task: "t1".into(),
                def,
            },
            Sealing::Team(&key),
        ));
        evs.push(max.post(
            &mut clock,
            Body::TaskCommit { task: "t1".into() },
            Sealing::Team(&key),
        ));
        // Ada tries to take it too: shown, not applied.
        evs.push(ada.post(
            &mut clock,
            Body::TaskCommit { task: "t1".into() },
            Sealing::Team(&key),
        ));
        // Ada can't set its status either.
        evs.push(ada.post(
            &mut clock,
            Body::TaskStatusChange {
                task: "t1".into(),
                status: TaskStatus::Done,
                reason: None,
            },
            Sealing::Team(&key),
        ));
        let blocked = Body::TaskStatusChange {
            task: "t1".into(),
            status: TaskStatus::Blocked,
            reason: Some("waiting for API".into()),
        };
        evs.push(max.post(&mut clock, blocked, Sealing::Team(&key)));
        let c1 = max.post(
            &mut clock,
            Body::Comment {
                task: "t1".into(),
                text: "typo".into(),
                reply_to: None,
                replaces: None,
            },
            Sealing::Team(&key),
        );
        evs.push(c1.clone());
        let fix = Body::Comment {
            task: "t1".into(),
            text: "fixed".into(),
            reply_to: None,
            replaces: Some(to_hex(&c1.id())),
        };
        let c2 = max.post(&mut clock, fix, Sealing::Team(&key));
        evs.push(c2.clone());
        // The lead edits the definition.
        let def2 = TaskDef {
            title: "Write the spec".into(),
            priority: 1,
            ..Default::default()
        };
        evs.push(lead.post(
            &mut clock,
            Body::TaskEdit {
                task: "t1".into(),
                def: def2,
            },
            Sealing::Team(&key),
        ));

        let facts = Facts {
            team: TEAM.into(),
            leads: BTreeSet::from([lead.me.id]),
            membership: Membership::Roster,
            chain_members: BTreeSet::new(),
            anon_anchored: BTreeSet::new(),
        };
        let secrets = Secrets {
            me: Some((lead.me.id, lead.me.keys.generations.clone())),
            team_keys: vec![key.clone()],
            invites: vec![invite],
        };
        let eval = evaluate(&facts, &secrets, &evs);
        let view = build(&eval, &evs);
        assert_eq!(view.rejected + view.pending, 0);
        let t = &view.tasks["t1"];
        assert_eq!(t.def.title, "Write the spec");
        assert_eq!(t.committed, Some(max.me.id));
        assert_eq!(t.status, Some(TaskStatus::Blocked));
        assert_eq!(t.status_reason.as_deref(), Some("waiting for API"));
        assert_eq!(t.thread.len(), 6);
        assert_eq!(view.replaced.get(&c1.id()), Some(&c2.id()));
        assert_eq!(view.name_of(&max.me.id), "Max");
        assert_eq!(view.tasks_of(&max.me.id).count(), 1);
        // Feed: newest first, key.epoch left out, unapplied events flagged.
        assert_eq!(view.feed[0].kind, "task.edit");
        assert!(view.feed.iter().all(|f| f.kind != "key.epoch"));
        let unapplied: Vec<_> = view
            .feed
            .iter()
            .filter(|f| !f.applied)
            .map(|f| f.kind)
            .collect();
        assert_eq!(unapplied, vec!["task.status", "task.commit"]);

        // Max releases; then Ada can take it.
        let mut evs2 = evs.clone();
        evs2.push(max.post(
            &mut clock,
            Body::TaskRelease { task: "t1".into() },
            Sealing::Team(&key),
        ));
        evs2.push(ada.post(
            &mut clock,
            Body::TaskCommit { task: "t1".into() },
            Sealing::Team(&key),
        ));
        let view = build(&evaluate(&facts, &secrets, &evs2), &evs2);
        assert_eq!(view.tasks["t1"].committed, Some(ada.me.id));

        // Habits (docs/HABITS.md §9.3): Max shares a week; Ada vouches,
        // Max can't vouch for himself, and a vouch for no week isn't applied.
        let mut evs3 = evs2.clone();
        let week = max.post(
            &mut clock,
            Body::HabitWeek {
                habit: "h1".into(),
                name: "Run".into(),
                week_start: "2026-11-16".into(),
                ticks: 3,
                target: 3,
            },
            Sealing::Team(&key),
        );
        evs3.push(week.clone());
        let w = to_hex(&week.id());
        evs3.push(ada.post(
            &mut clock,
            Body::HabitVouch {
                week: w.clone(),
                met: true,
            },
            Sealing::Team(&key),
        ));
        evs3.push(max.post(
            &mut clock,
            Body::HabitVouch { week: w, met: true },
            Sealing::Team(&key),
        ));
        evs3.push(lead.post(
            &mut clock,
            Body::HabitVouch {
                week: to_hex(&[9u8; 32]),
                met: false,
            },
            Sealing::Team(&key),
        ));
        let view = build(&evaluate(&facts, &secrets, &evs3), &evs3);
        assert_eq!(view.rejected + view.pending, 0);
        let vouches: Vec<(bool, Option<IdentityId>)> = view
            .feed
            .iter()
            .filter(|f| f.kind == "habit.vouch")
            .map(|f| (f.applied, f.author))
            .collect();
        assert_eq!(
            vouches,
            vec![
                (false, Some(lead.me.id)),
                (false, Some(max.me.id)),
                (true, Some(ada.me.id))
            ]
        );
        assert!(
            view.feed
                .iter()
                .any(|f| f.kind == "habit.week" && f.applied)
        );
    }
}
