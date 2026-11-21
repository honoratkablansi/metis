//! One team on this device (`docs/TEAMS.md` §11, T2 step 2): publish our
//! events, pull others' through the carrier, evaluate everything, keep the
//! keys we learn, and mirror the leads' tasks into the team's project so the
//! usual list and board views show them.
//!
//! The facts (leads, membership mode) come from the team contract; this
//! module takes them as an argument so it can run without a network.

use anyhow::{Context as _, Result, anyhow, bail};
use chrono::NaiveDate;
use serde_json::{Value, json};

use super::carrier::Carrier;
use super::crypto::{from_hex_n, to_hex};
use super::db::TeamRow;
use super::event::{Body, Event, InviteSecret, Sealing, TaskDef, TaskStatus, TeamKey, wrap_key};
use super::identity::IdentityId;
use super::verify::{Evaluation, Facts, Reason, Role, Secrets, Status, evaluate};
use super::view::{self, TeamView};
use super::Identity;
use crate::store::{Id, NewItem, Store, now_string};

/// What an invite file holds (`invite.metis-team.json`). The secret lets the
/// holder send a join request the leads can read; it doesn't make them a
/// member. Treat the file like a password until it's used.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Invite {
    pub team: String,
    pub name: String,
    pub secret: [u8; 32],
    pub network: String,
    pub contract: String,
    /// Where the team's events travel (`{"folder": "…"}` or `{"relay": "…"}`).
    pub carrier: Value,
}

impl Invite {
    pub fn to_json(&self) -> Value {
        json!({"format": "metis.team-invite.v1", "team": self.team, "name": self.name,
               "secret": to_hex(&self.secret), "network": self.network, "contract": self.contract,
               "carrier": self.carrier})
    }

    pub fn from_json(v: &Value) -> Result<Self> {
        if v.get("format").and_then(Value::as_str) != Some("metis.team-invite.v1") {
            bail!("not a Metis team invite");
        }
        let s = |k: &str| v.get(k).and_then(Value::as_str).map(String::from).ok_or_else(|| anyhow!("invite has no {k}"));
        Ok(Self {
            team: s("team")?,
            name: s("name")?,
            secret: from_hex_n(&s("secret")?)?,
            network: s("network").unwrap_or_default(),
            contract: s("contract").unwrap_or_default(),
            carrier: v.get("carrier").cloned().unwrap_or(Value::Null),
        })
    }
}

/// Create a team as its first lead: the team row, the first team key, and our
/// identity event. Returns the team's database id.
pub fn create_team(store: &mut Store, me: &Identity, my_name: &str, project: Id, name: &str) -> Result<Id> {
    if store.team_of_project(project)?.is_some() {
        bail!("this project is already a team project");
    }
    let uuid = uuid::Uuid::new_v4().to_string();
    let team = store.add_team(&uuid, Some(project), name, "lead")?;
    let key = TeamKey::generate(0)?;
    store.add_team_key(team, &key)?;
    let mut s = Session::open(store, team, me)?;
    s.append(&Body::Identity { name: my_name.into() }, None)?;
    Ok(team)
}

/// Make an invite for a team we lead.
pub fn invite(store: &mut Store, team: Id, carrier: Value) -> Result<Invite> {
    let row = store.team(team)?.context("no such team")?;
    let secret = InviteSecret::generate()?;
    store.add_team_invite(team, &secret)?;
    Ok(Invite {
        team: row.uuid,
        name: row.name,
        secret: secret.0,
        network: row.network,
        contract: row.contract_address,
        carrier,
    })
}

/// Join from an invite: a team row and project of our own, and a join request
/// (our identity event, readable by the leads through the invite key).
pub fn join(store: &mut Store, me: &Identity, my_name: &str, invite: &Invite) -> Result<Id> {
    if store.team_by_uuid(&invite.team)?.is_some() {
        bail!("you're already in this team");
    }
    let project = store.add_project(&invite.name, "", "blue")?;
    let team = store.add_team(&invite.team, Some(project), &invite.name, "member")?;
    store.set_team_chain(team, &invite.network, &invite.contract)?;
    let secret = InviteSecret(invite.secret);
    store.add_team_invite(team, &secret)?;
    let mut s = Session::open(store, team, me)?;
    s.append(&Body::Identity { name: my_name.into() }, Some(Sealing::Invite(&secret)))?;
    Ok(team)
}

/// What a sync did.
#[derive(Debug, Default)]
pub struct Synced {
    pub received: usize,
    pub unreadable: usize,
    pub view: TeamView,
    pub join_requests: Vec<(IdentityId, String)>,
}

pub struct Session<'a> {
    pub store: &'a mut Store,
    pub team: TeamRow,
    pub me: &'a Identity,
}

impl<'a> Session<'a> {
    pub fn open(store: &'a mut Store, team: Id, me: &'a Identity) -> Result<Self> {
        let team = store.team(team)?.context("no such team")?;
        Ok(Self { store, team, me })
    }

    pub fn events(&self) -> Result<Vec<Event>> {
        Ok(self
            .store
            .team_events(self.team.id)?
            .into_iter()
            .filter_map(|e| Event::from_bytes(&e.raw).ok())
            .collect())
    }

    pub fn secrets(&self) -> Result<Secrets> {
        Ok(Secrets {
            me: Some((self.me.id, self.me.keys.generations.clone())),
            team_keys: self.store.team_keys(self.team.id)?,
            invites: self.store.team_invites(self.team.id)?,
        })
    }

    pub fn evaluate(&mut self, facts: &Facts) -> Result<(Evaluation, Vec<Event>)> {
        let events = self.events()?;
        let eval = evaluate(facts, &self.secrets()?, &events);
        for k in &eval.keys {
            self.store.add_team_key(self.team.id, k)?;
        }
        for ev in &events {
            let id = ev.id();
            if let Some(e) = eval.events.get(&id) {
                let (state, reason) = match &e.status {
                    Status::Valid => ("valid", None),
                    Status::Pending(r) => ("pending", Some(format!("{r:?}"))),
                    Status::Rejected(r) => ("rejected", Some(format!("{r:?}"))),
                };
                let kind = e.body.as_ref().map(|b| b.kind());
                let task = e.body.as_ref().and_then(|b| b.task()).map(String::from);
                self.store.set_team_event_state(&id, state, reason.as_deref(), kind, task.as_deref())?;
            }
        }
        Ok((eval, events))
    }

    /// Sign and store an event of ours (sent by the next [`Session::flush`]).
    /// `sealing` defaults to the current team key.
    pub fn append(&mut self, body: &Body, sealing: Option<Sealing<'_>>) -> Result<Event> {
        let key;
        let sealing = match sealing {
            Some(s) => s,
            None if matches!(body, Body::KeyEpoch { .. }) => Sealing::Plain,
            None => {
                let keys = self.store.team_keys(self.team.id)?;
                key = keys
                    .into_iter()
                    .max_by(|a, b| a.epoch.cmp(&b.epoch).then(b.id().cmp(&a.id())))
                    .context("no team key yet: a lead hasn't accepted you")?;
                Sealing::Team(&key)
            }
        };
        let mut pos = self.team.position;
        let ev = pos.append(&self.team.uuid, self.me, now_string_utc(), body, sealing)?;
        self.store.add_own_team_event(self.team.id, &ev)?;
        self.team.position = pos;
        Ok(ev)
    }

    /// Send what we appended, then pull, evaluate and mirror tasks.
    pub fn sync(&mut self, carrier: &mut dyn Carrier, facts: &Facts) -> Result<Synced> {
        self.flush(carrier)?;
        let mut out = Synced::default();
        for raw in carrier.fetch_new()? {
            match Event::from_bytes(&raw) {
                Ok(ev) if ev.team == self.team.uuid => {
                    if self.store.add_team_event(self.team.id, &ev)? {
                        out.received += 1;
                    }
                }
                _ => out.unreadable += 1,
            }
        }
        let (eval, events) = self.evaluate(facts)?;
        out.join_requests = events
            .iter()
            .filter(|ev| eval.status(&ev.id()) == Some(&Status::Pending(Reason::AwaitingCertification)))
            .filter_map(|ev| {
                let a = ev.author.id()?;
                let name = eval.people.get(&a).and_then(|p| p.name.clone()).unwrap_or_default();
                Some((a, name))
            })
            .collect();
        out.view = view::build(&eval, &events);
        self.mirror(&out.view)?;
        Ok(out)
    }

    /// Publish our events the carrier hasn't taken yet. They're marked in
    /// the database, so nothing is lost if Metis stops before a sync.
    pub fn flush(&mut self, carrier: &mut dyn Carrier) -> Result<()> {
        for raw in self.store.unpublished_team_events(self.team.id)? {
            let ev = Event::from_bytes(&raw)?;
            carrier.publish(&ev)?;
            self.store.mark_team_event_published(&ev.id())?;
        }
        Ok(())
    }

    /// Publish every event of ours (after switching carrier, or if a sync
    /// tool lost files).
    pub fn republish_all(&mut self, carrier: &mut dyn Carrier) -> Result<usize> {
        let mine: Vec<Event> = self.events()?.into_iter().filter(|e| e.author.id() == Some(self.me.id)).collect();
        for ev in &mine {
            carrier.publish(ev)?;
        }
        Ok(mine.len())
    }

    // ----- lead actions -----

    /// Accept a join request: certify, and give them the current team key.
    pub fn accept(&mut self, facts: &Facts, member: &IdentityId, name: &str) -> Result<()> {
        let (eval, _) = self.evaluate(facts)?;
        let person = eval.people.get(member).context("no join request from them")?;
        let est = person.current().context("their keys are unknown")?;
        let (gen_n, exchange) = (est.generation, est.exchange);
        self.append(&Body::MemberCertify { member: to_hex(member), name: name.into() }, None)?;
        let key = eval.current_key().cloned().context("no team key")?;
        let wrap = wrap_key(&self.team.uuid, &key, member, gen_n, &exchange)?;
        self.append(&Body::KeyEpoch { epoch: key.epoch, key_id: to_hex(&key.id()), wraps: vec![wrap] }, None)?;
        Ok(())
    }

    /// Remove a member: revoke after their last accepted event, and move
    /// everyone else to a new team key.
    pub fn remove(&mut self, facts: &Facts, member: &IdentityId, reason: Option<String>) -> Result<()> {
        let (eval, _) = self.evaluate(facts)?;
        let last = eval.people.get(member).and_then(|p| p.tip).map_or(0, |t| t.0);
        self.append(&Body::MemberRevoke { member: to_hex(member), last_seq: last, reason }, None)?;
        self.new_epoch(facts, Some(member))
    }

    /// A new team key for everyone still in the team (after a removal or a
    /// key rotation).
    pub fn new_epoch(&mut self, facts: &Facts, except: Option<&IdentityId>) -> Result<()> {
        let (eval, _) = self.evaluate(facts)?;
        let epoch = eval.keys.iter().map(|k| k.epoch).max().map_or(0, |e| e + 1);
        let key = TeamKey::generate(epoch)?;
        let mut wraps = vec![];
        for (id, p) in &eval.people {
            if Some(id) == except || !matches!(p.role, Role::Lead | Role::Member) || *id == self.me.id {
                continue;
            }
            if let Some(est) = p.current() {
                wraps.push(wrap_key(&self.team.uuid, &key, id, est.generation, &est.exchange)?);
            }
        }
        self.store.add_team_key(self.team.id, &key)?;
        self.append(&Body::KeyEpoch { epoch, key_id: to_hex(&key.id()), wraps }, Some(Sealing::Plain))?;
        Ok(())
    }

    /// Publish (or re-publish) a local task of the team project.
    pub fn publish_task(&mut self, item: Id) -> Result<String> {
        let it = self.store.item(item).context("no such task")?.clone();
        let uuid = match self.store.item_team_uuid(item)? {
            Some(u) => u,
            None => {
                let u = uuid::Uuid::new_v4().to_string();
                self.store.set_item_team_uuid(item, Some(&u))?;
                u
            }
        };
        let def = TaskDef {
            title: it.content.clone(),
            description: it.description.clone(),
            priority: it.priority,
            due: it.due.map(|d| d.format("%Y-%m-%d").to_string()),
            deadline: it.deadline.map(|d| d.format("%Y-%m-%d").to_string()),
            labels: it.labels.iter().filter_map(|l| self.store.label(*l)).map(|l| l.name.clone()).collect(),
            section: it.section_id.and_then(|s| self.store.section(s)).map(|s| s.name.clone()),
            parent: it.parent_id.and_then(|p| self.store.item_team_uuid(p).ok().flatten()),
        };
        self.append(&Body::TaskPublish { task: uuid.clone(), def }, None)?;
        Ok(uuid)
    }

    // ----- member actions -----

    pub fn commit(&mut self, task: &str) -> Result<()> {
        self.append(&Body::TaskCommit { task: task.into() }, None).map(drop)
    }

    pub fn release(&mut self, task: &str) -> Result<()> {
        self.append(&Body::TaskRelease { task: task.into() }, None).map(drop)
    }

    pub fn set_status(&mut self, task: &str, status: TaskStatus, reason: Option<String>) -> Result<()> {
        self.append(&Body::TaskStatusChange { task: task.into(), status, reason }, None).map(drop)
    }

    pub fn comment(&mut self, task: &str, text: &str, reply_to: Option<String>) -> Result<Event> {
        self.append(&Body::Comment { task: task.into(), text: text.into(), reply_to, replaces: None }, None)
    }

    /// After our key was rotated: vouch for our events in this team.
    pub fn announce_rotation(&mut self) -> Result<()> {
        let body = self.team.position.rotation_body();
        self.append(&body, None).map(drop)
    }

    // ----- mirroring -----

    /// Keep the team project's tasks in line with the leads' definitions.
    /// Tasks that aren't published (a lead's drafts, a member's own notes)
    /// are left alone.
    fn mirror(&mut self, view: &TeamView) -> Result<()> {
        let Some(project) = self.team.project_id else { return Ok(()) };
        for t in view.tasks.values() {
            let existing = self.store.item_by_team_uuid(&t.uuid)?;
            if t.removed {
                if let Some(id) = existing {
                    self.store.delete_item(id)?;
                }
                continue;
            }
            let section = match &t.def.section {
                Some(name) => {
                    let found = self.store.sections_of(project).iter().find(|s| &s.name == name).map(|s| s.id);
                    Some(match found {
                        Some(id) => id,
                        None => self.store.add_section(project, name)?,
                    })
                }
                None => None,
            };
            let mut labels = vec![];
            for name in &t.def.labels {
                let found = self.store.labels.iter().find(|l| &l.name == name).map(|l| l.id);
                labels.push(match found {
                    Some(id) => id,
                    None => self.store.add_label(name)?,
                });
            }
            let date = |s: &Option<String>| s.as_deref().and_then(|d| NaiveDate::parse_from_str(d.get(..10)?, "%Y-%m-%d").ok());
            let id = match existing {
                Some(id) => id,
                None => {
                    let id = self.store.add_item(NewItem {
                        project_id: project,
                        section_id: section,
                        parent_id: None,
                        content: &t.def.title,
                        priority: t.def.priority,
                        due: date(&t.def.due),
                        due_time: None,
                        labels: &labels,
                        at_start: false,
                    })?;
                    self.store.set_item_team_uuid(id, Some(&t.uuid))?;
                    id
                }
            };
            let mut item = self.store.item(id).context("mirrored task vanished")?.clone();
            let parent = t.def.parent.as_deref().and_then(|p| self.store.item_by_team_uuid(p).ok().flatten());
            let changed = item.content != t.def.title
                || item.description != t.def.description
                || item.priority != t.def.priority
                || item.due != date(&t.def.due)
                || item.deadline != date(&t.def.deadline)
                || item.section_id != section
                || item.labels != labels;
            if changed {
                item.content = t.def.title.clone();
                item.description = t.def.description.clone();
                item.priority = t.def.priority.clamp(1, 4);
                item.due = date(&t.def.due);
                item.deadline = date(&t.def.deadline);
                item.section_id = section;
                item.labels = labels;
                self.store.update_item(&item)?;
            }
            if parent.is_some() && item.parent_id != parent {
                self.store.conn.execute("UPDATE items SET parent_id = ?2 WHERE id = ?1", rusqlite::params![id, parent])?;
                self.store.reload()?;
            }
            let done = t.status == Some(TaskStatus::Done);
            if item.checked != done {
                self.store.set_checked(id, done)?;
            }
        }
        Ok(())
    }
}

fn now_string_utc() -> String {
    chrono::Utc::now().format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string()
}

#[allow(dead_code)]
fn local_now() -> String {
    now_string()
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;
    use crate::team::carrier::FolderCarrier;
    use crate::team::identity::IdentityRoot;
    use crate::team::keystore::MemoryKeyStore;
    use crate::team::verify::Membership;

    fn person(b: u8) -> (Store, Identity) {
        let me = Identity::restore(&IdentityRoot::from_bytes([b; 32]).phrase(), 0, &MemoryKeyStore::default()).unwrap();
        (crate::store::tests::store(), me)
    }

    #[test]
    fn lead_and_member_through_a_shared_folder() {
        let shared = std::env::temp_dir().join(format!("metis-session-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&shared).unwrap();

        // The lead makes a team project with one task.
        let (mut ls, lead) = person(1);
        let project = ls.add_project("Launch", "", "blue").unwrap();
        let team = create_team(&mut ls, &lead, "Lea", project, "Launch").unwrap();
        let uuid = ls.team(team).unwrap().unwrap().uuid;
        let facts = Facts {
            team: uuid.clone(),
            leads: BTreeSet::from([lead.id]),
            membership: Membership::Roster,
            chain_members: BTreeSet::new(),
            anon_anchored: BTreeSet::new(),
        };
        let section = ls.add_section(project, "Docs").unwrap();
        let task = ls
            .add_item(NewItem { project_id: project, section_id: Some(section), parent_id: None, content: "Write spec", priority: 2, due: None, due_time: None, labels: &[], at_start: false })
            .unwrap();
        let carrier_json = json!({"folder": shared.display().to_string()});
        let inv = invite(&mut ls, team, carrier_json).unwrap();
        let inv = Invite::from_json(&inv.to_json()).unwrap();
        let task_uuid;
        {
            let mut s = Session::open(&mut ls, team, &lead).unwrap();
            task_uuid = s.publish_task(task).unwrap();
            let mut c = FolderCarrier::new(&shared, &uuid).unwrap();
            s.sync(&mut c, &facts).unwrap();
        }

        // The member joins from the invite.
        let (mut ms, member) = person(2);
        let mteam = join(&mut ms, &member, "Max", &inv).unwrap();
        let mut mc = FolderCarrier::new(&shared, &uuid).unwrap();
        {
            let mut s = Session::open(&mut ms, mteam, &member).unwrap();
            let out = s.sync(&mut mc, &facts).unwrap();
            assert!(out.view.tasks.is_empty(), "nothing readable before being accepted");
            assert!(s.commit(&task_uuid).is_err(), "no team key yet");
        }

        // The lead sees the join request and accepts it.
        let mut lc = FolderCarrier::new(&shared, &uuid).unwrap();
        {
            let mut s = Session::open(&mut ls, team, &lead).unwrap();
            let out = s.sync(&mut lc, &facts).unwrap();
            assert_eq!(out.join_requests, vec![(member.id, "Max".to_string())]);
            s.accept(&facts, &member.id, "Max").unwrap();
            s.sync(&mut lc, &facts).unwrap();
        }

        // The member now gets the task mirrored, commits and comments.
        {
            let mut s = Session::open(&mut ms, mteam, &member).unwrap();
            let out = s.sync(&mut mc, &facts).unwrap();
            assert_eq!(out.view.tasks[&task_uuid].def.title, "Write spec");
            s.commit(&task_uuid).unwrap();
            s.set_status(&task_uuid, TaskStatus::InProgress, None).unwrap();
            s.comment(&task_uuid, "Draft by Friday", None).unwrap();
            s.sync(&mut mc, &facts).unwrap();
        }
        let mirrored = ms.item_by_team_uuid(&task_uuid).unwrap().unwrap();
        let mp = ms.team(mteam).unwrap().unwrap().project_id.unwrap();
        let it = ms.item(mirrored).unwrap();
        assert_eq!((it.content.as_str(), it.priority, it.project_id), ("Write spec", 2, mp));
        assert_eq!(ms.section(it.section_id.unwrap()).unwrap().name, "Docs");

        // The lead's feed shows it all, verified.
        {
            let mut s = Session::open(&mut ls, team, &lead).unwrap();
            let out = s.sync(&mut lc, &facts).unwrap();
            let t = &out.view.tasks[&task_uuid];
            assert_eq!(t.committed, Some(member.id));
            assert_eq!(t.status, Some(TaskStatus::InProgress));
            let kinds: Vec<_> = out.view.feed.iter().map(|f| f.kind).collect();
            assert_eq!(&kinds[..3], &["comment", "task.status", "task.commit"]);
            assert_eq!(out.view.rejected, 0);

            // Removal: revoke and a new key the member doesn't get.
            s.remove(&facts, &member.id, None).unwrap();
            s.sync(&mut lc, &facts).unwrap();
        }
        {
            let mut s = Session::open(&mut ms, mteam, &member).unwrap();
            s.sync(&mut mc, &facts).unwrap();
            let keys = s.store.team_keys(mteam).unwrap();
            assert_eq!(keys.iter().map(|k| k.epoch).max(), Some(0), "the removed member never gets epoch 1");
            s.comment(&task_uuid, "still here?", None).unwrap();
            s.sync(&mut mc, &facts).unwrap();
        }
        {
            let mut s = Session::open(&mut ls, team, &lead).unwrap();
            let out = s.sync(&mut lc, &facts).unwrap();
            assert_eq!(out.view.rejected, 1, "the removed member's new comment is refused");
            assert_eq!(out.view.people[&member.id].role, Role::Removed);
        }
        std::fs::remove_dir_all(shared).unwrap();
    }
}
