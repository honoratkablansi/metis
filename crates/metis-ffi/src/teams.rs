//! Teams for the Android app (A2): the same code paths as the desktop and
//! `metis team` (team/cli.rs). Keys live in the platform vault the app
//! registers ([`SecretVault`]); events travel through a relay.

use std::sync::Arc;

use anyhow::{Context as _, anyhow, bail};
use metis_core::store::Store;
use metis_core::team::crypto::to_hex;
use metis_core::team::event::{Body, TaskStatus};
use metis_core::team::session::{self, Invite, Session};
use metis_core::team::verify::Role;
use metis_core::team::view::TeamView;
use metis_core::team::{Identity, keystore};
use serde_json::json;

use crate::{MetisCore, MetisError, Result, fail};

// ----- the platform vault ------------------------------------------------------

/// Implemented in Kotlin over the Android Keystore: values are the strings
/// the desktop keeps in the OS keyring, under the same account names.
#[uniffi::export(with_foreign)]
pub trait SecretVault: Send + Sync {
    fn get(&self, account: String) -> Option<String>;
    fn set(&self, account: String, value: String) -> bool;
}

struct VaultAdapter(Arc<dyn SecretVault>);

impl metis_core::secrets::PlatformVault for VaultAdapter {
    fn get(&self, account: &str) -> anyhow::Result<Option<String>> {
        Ok(self.0.get(account.to_string()))
    }

    fn set(&self, account: &str, value: &str) -> anyhow::Result<()> {
        if self.0.set(account.to_string(), value.to_string()) {
            Ok(())
        } else {
            bail!("the Android Keystore refused to keep the secret")
        }
    }
}

/// Use `vault` for the wallet seed and the team keys (instead of an OS keyring).
#[uniffi::export]
pub fn set_secret_vault(vault: Arc<dyn SecretVault>) {
    metis_core::secrets::set_vault(Arc::new(VaultAdapter(vault)));
}

// ----- records -------------------------------------------------------------------

#[derive(Debug, Clone, uniffi::Record)]
pub struct TeamIdentityRecord {
    /// Identity id, hex.
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct TeamRecord {
    pub id: i64,
    pub uuid: String,
    pub name: String,
    pub project_id: Option<i64>,
    /// This device's role when it joined (`lead` or `member`).
    pub role: String,
    /// The relay address, or a folder path.
    pub carrier: String,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct PersonRecord {
    pub id: String,
    pub name: String,
    /// `lead`, `member`, `requested` or `removed`.
    pub role: String,
    pub is_me: bool,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct TeamTaskRecord {
    pub uuid: String,
    pub title: String,
    /// The task in this device's project, once mirrored.
    pub item_id: Option<i64>,
    pub committed: Option<String>,
    pub committed_is_me: bool,
    /// `in_progress`, `blocked`, `done`, `reopened`, or empty.
    pub status: String,
    pub status_reason: Option<String>,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct FeedRecord {
    /// Event id, hex.
    pub id: String,
    pub time: String,
    pub author: String,
    pub author_is_me: bool,
    pub kind: String,
    /// One line for the feed: "commented: …", "started", "shared Run: 3/3".
    pub text: String,
    pub task_title: Option<String>,
    pub task_item_id: Option<i64>,
    pub applied: bool,
    /// For a shared habit week: vouches and doubts so far, and whether I answered.
    pub vouched: i32,
    pub doubted: i32,
    pub answered: bool,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct TeamViewRecord {
    pub team: TeamRecord,
    pub people: Vec<PersonRecord>,
    pub tasks: Vec<TeamTaskRecord>,
    pub feed: Vec<FeedRecord>,
    pub i_am_lead: bool,
    /// Events that failed verification (shown as a warning).
    pub rejected: i32,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct SyncRecord {
    pub received: i32,
    pub join_requests: Vec<PersonRecord>,
}

// ----- helpers ---------------------------------------------------------------------

fn identity(store: &Store) -> anyhow::Result<Identity> {
    let (id, key_log, _) = store
        .team_identity()?
        .context("no team identity yet: make one first")?;
    let keys = keystore::default_store()
        .load()?
        .context("this device's team keys are missing")?;
    Ok(Identity { id, key_log, keys })
}

fn my_name(store: &Store) -> String {
    store
        .team_identity()
        .ok()
        .flatten()
        .map(|(_, _, n)| n)
        .unwrap_or_default()
}

fn team_row(store: &Store, team: i64) -> anyhow::Result<metis_core::team::db::TeamRow> {
    store.team(team)?.ok_or_else(|| anyhow!("no such team"))
}

fn record(store: &Store, t: &metis_core::team::db::TeamRow) -> TeamRecord {
    let carrier = store
        .team_config(t.id)
        .ok()
        .and_then(|c| c.get("carrier").cloned())
        .and_then(|c| {
            c.get("relay")
                .or_else(|| c.get("folder"))
                .and_then(|v| v.as_str())
                .map(String::from)
        })
        .unwrap_or_default();
    TeamRecord {
        id: t.id,
        uuid: t.uuid.clone(),
        name: t.name.clone(),
        project_id: t.project_id,
        role: t.role.clone(),
        carrier,
    }
}

fn role(r: Role) -> &'static str {
    match r {
        Role::Lead => "lead",
        Role::Member => "member",
        Role::Requested => "requested",
        Role::Removed => "removed",
    }
}

fn status(s: Option<TaskStatus>) -> String {
    match s {
        Some(TaskStatus::InProgress) => "in_progress",
        Some(TaskStatus::Blocked) => "blocked",
        Some(TaskStatus::Done) => "done",
        Some(TaskStatus::Reopened) => "reopened",
        None => "",
    }
    .into()
}

fn parse_status(s: &str) -> anyhow::Result<TaskStatus> {
    Ok(match s {
        "in_progress" => TaskStatus::InProgress,
        "blocked" => TaskStatus::Blocked,
        "done" => TaskStatus::Done,
        "reopened" => TaskStatus::Reopened,
        other => bail!("unknown status {other:?}"),
    })
}

fn from_hex32(s: &str) -> anyhow::Result<[u8; 32]> {
    metis_core::team::crypto::from_hex_n(s)
}

/// Sync one team like `metis team sync`, keeping a relay's access list in
/// line with the team when we lead it.
fn sync_team(store: &mut Store, me: &Identity, team: i64) -> anyhow::Result<session::Synced> {
    let row = team_row(store, team)?;
    let facts = session::local_facts(store, &row)?;
    let mut carrier = session::carrier_for(store, &row, me)?;
    let synced = Session::open(store, team, me)?.sync(carrier.as_mut(), &facts)?;
    if synced.view.is_lead(&me.id) {
        for p in synced.view.people.values() {
            let r = match p.role {
                Role::Member => "member",
                Role::Lead if p.id != me.id => "lead",
                Role::Removed => "removed",
                _ => continue,
            };
            let _ = carrier.set_access(&p.id, r);
        }
    }
    Ok(synced)
}

fn view_of(store: &mut Store, me: &Identity, team: i64) -> anyhow::Result<TeamView> {
    let row = team_row(store, team)?;
    let facts = session::local_facts(store, &row)?;
    let (eval, events) = Session::open(store, team, me)?.evaluate(&facts)?;
    Ok(metis_core::team::view::build(&eval, &events))
}

fn feed_line(view: &TeamView, body: Option<&Body>) -> String {
    match body {
        Some(Body::Comment { text, .. }) => format!("commented: {text}"),
        Some(Body::TaskCommit { .. }) => "took it".into(),
        Some(Body::TaskRelease { .. }) => "let it go".into(),
        Some(Body::TaskStatusChange {
            status: s, reason, ..
        }) => {
            let what = match s {
                TaskStatus::InProgress => "started",
                TaskStatus::Blocked => "marked it blocked",
                TaskStatus::Done => "finished",
                TaskStatus::Reopened => "reopened",
            };
            match reason {
                Some(r) if !r.is_empty() => format!("{what}: {r}"),
                _ => what.into(),
            }
        }
        Some(Body::TaskPublish { def, .. }) => format!("added {}", def.title),
        Some(Body::TaskEdit { def, .. }) => format!("edited {}", def.title),
        Some(Body::TaskRemove { .. }) => "removed a task".into(),
        Some(Body::Identity { .. }) => "asked to join".into(),
        Some(Body::MemberCertify { name, .. }) => format!("accepted {name}"),
        Some(Body::MemberRevoke { .. }) => "removed someone".into(),
        Some(Body::Attachment { name, .. }) => format!("attached {name}"),
        Some(Body::Notarized { .. }) => "notarized it on Midnight".into(),
        Some(Body::HabitWeek {
            name,
            ticks,
            target,
            ..
        }) => format!("shared {name}: {ticks}/{target} this week"),
        Some(Body::HabitVouch { met, .. }) => if *met {
            "vouched for a week"
        } else {
            "doubted a week"
        }
        .into(),
        Some(Body::KeyRotate { .. }) => "replaced their key".into(),
        Some(Body::KeyEpoch { .. }) => "rotated the team key".into(),
        Some(other) => other.kind().replace('.', " "),
        None => {
            let _ = view;
            "(unreadable)".into()
        }
    }
}

fn person(view: &TeamView, me: &Identity, id: &[u8; 32]) -> PersonRecord {
    PersonRecord {
        id: to_hex(id),
        name: view.name_of(id),
        role: view
            .people
            .get(id)
            .map_or("member", |p| role(p.role))
            .into(),
        is_me: *id == me.id,
    }
}

fn view_record(
    store: &mut Store,
    me: &Identity,
    team: i64,
    view: &TeamView,
) -> anyhow::Result<TeamViewRecord> {
    let row = team_row(store, team)?;
    let people = view
        .people
        .values()
        .map(|p| person(view, me, &p.id))
        .collect();
    let mut tasks: Vec<TeamTaskRecord> = view
        .tasks
        .values()
        .filter(|t| !t.removed)
        .map(|t| TeamTaskRecord {
            uuid: t.uuid.clone(),
            title: t.def.title.clone(),
            item_id: store.item_by_team_uuid(&t.uuid).ok().flatten(),
            committed: t.committed.map(|c| view.name_of(&c)),
            committed_is_me: t.committed == Some(me.id),
            status: status(t.status),
            status_reason: t.status_reason.clone(),
        })
        .collect();
    tasks.sort_by_key(|t| t.title.to_lowercase());
    let feed = view
        .feed
        .iter()
        .take(200)
        .map(|f| {
            let body = view.bodies.get(&f.id);
            let task = f.task.as_ref().and_then(|u| view.tasks.get(u));
            let (vouched, doubted, answered) = match body {
                Some(Body::HabitWeek { .. }) => {
                    let key = to_hex(&f.id);
                    let mut v = (0, 0, false);
                    for g in view
                        .feed
                        .iter()
                        .filter(|g| g.kind == "habit.vouch" && g.applied)
                    {
                        if let Some(Body::HabitVouch { week, met }) = view.bodies.get(&g.id)
                            && *week == key
                        {
                            if *met {
                                v.0 += 1
                            } else {
                                v.1 += 1
                            }
                            v.2 |= g.author == Some(me.id);
                        }
                    }
                    v
                }
                _ => (0, 0, false),
            };
            FeedRecord {
                id: to_hex(&f.id),
                time: f.time.clone(),
                author: f
                    .author
                    .map(|a| view.name_of(&a))
                    .unwrap_or_else(|| "Someone".into()),
                author_is_me: f.author == Some(me.id),
                kind: f.kind.to_string(),
                // An identity event is a join request until its author is in the team.
                text: match (
                    body,
                    f.author.and_then(|a| view.people.get(&a)).map(|p| p.role),
                ) {
                    (Some(Body::Identity { .. }), Some(Role::Lead | Role::Member)) => {
                        "joined".into()
                    }
                    _ => feed_line(view, body),
                },
                task_title: task.map(|t| t.def.title.clone()),
                task_item_id: f
                    .task
                    .as_ref()
                    .and_then(|u| store.item_by_team_uuid(u).ok().flatten()),
                applied: f.applied,
                vouched,
                doubted,
                answered,
            }
        })
        .collect();
    Ok(TeamViewRecord {
        team: record(store, &row),
        people,
        tasks,
        feed,
        i_am_lead: view.is_lead(&me.id),
        rejected: view.rejected as i32,
    })
}

fn err(e: anyhow::Error) -> MetisError {
    e.into()
}

// ----- the API ---------------------------------------------------------------------

#[uniffi::export]
impl MetisCore {
    /// This device's team identity, if made.
    pub fn team_identity(&self) -> Option<TeamIdentityRecord> {
        let g = self.lock();
        g.store
            .team_identity()
            .ok()
            .flatten()
            .map(|(id, _, name)| TeamIdentityRecord {
                id: to_hex(&id),
                name,
            })
    }

    /// Make this device's team identity. Returns the recovery phrase: show
    /// it once; it isn't stored.
    pub fn create_team_identity(&self, name: String) -> Result<String> {
        let name = name.trim();
        if name.is_empty() {
            return Err(fail("your name is needed: teammates see it"));
        }
        let mut g = self.lock();
        if g.store.team_identity().map_err(err)?.is_some() {
            return Err(fail("this device already has a team identity"));
        }
        let (me, root) = Identity::create(&*keystore::default_store()).map_err(err)?;
        g.store
            .set_team_identity(&me.id, &me.key_log, name)
            .map_err(err)?;
        Ok(root.phrase())
    }

    pub fn teams(&self) -> Result<Vec<TeamRecord>> {
        let g = self.lock();
        let rows = g.store.teams().map_err(err)?;
        Ok(rows.iter().map(|t| record(&g.store, t)).collect())
    }

    /// The team sharing `project_id`, if any.
    pub fn team_of_project(&self, project_id: i64) -> Option<TeamRecord> {
        let g = self.lock();
        let row = g.store.team_of_project(project_id).ok().flatten()?;
        Some(record(&g.store, &row))
    }

    /// Share a project with a new team through a relay.
    pub fn create_team(&self, project_id: i64, relay: String) -> Result<i64> {
        let relay = relay.trim().trim_end_matches('/').to_string();
        let mut g = self.lock();
        let me = identity(&g.store).map_err(err)?;
        let name = g
            .store
            .project(project_id)
            .map(|p| p.name.clone())
            .ok_or_else(|| fail("no such project"))?;
        let my = my_name(&g.store);
        let team = session::create_team(
            &mut g.store,
            &me,
            &my,
            project_id,
            &name,
            json!({"relay": relay}),
        )
        .map_err(err)?;
        sync_team(&mut g.store, &me, team).map_err(err)?;
        Ok(team)
    }

    /// An invite (JSON) to send privately. It's a secret until used.
    pub fn team_invite(&self, team: i64) -> Result<String> {
        let mut g = self.lock();
        let carrier = g
            .store
            .team_config(team)
            .map_err(err)?
            .get("carrier")
            .cloned()
            .unwrap_or_default();
        let invite = session::invite(&mut g.store, team, carrier).map_err(err)?;
        serde_json::to_string_pretty(&invite.to_json()).map_err(|e| fail(e.to_string()))
    }

    /// Ask to join with an invite. A lead then accepts.
    pub fn join_team(&self, invite_json: String) -> Result<i64> {
        let value: serde_json::Value = serde_json::from_str(invite_json.trim())
            .map_err(|_| fail("that isn't a Metis invite"))?;
        let invite = Invite::from_json(&value).map_err(err)?;
        let mut g = self.lock();
        let me = identity(&g.store).map_err(err)?;
        let my = my_name(&g.store);
        let team = session::join(&mut g.store, &me, &my, &invite).map_err(err)?;
        sync_team(&mut g.store, &me, team).map_err(err)?;
        Ok(team)
    }

    /// Publish and fetch updates for one team.
    pub fn sync_team(&self, team: i64) -> Result<SyncRecord> {
        let mut g = self.lock();
        let me = identity(&g.store).map_err(err)?;
        let out = sync_team(&mut g.store, &me, team).map_err(err)?;
        Ok(SyncRecord {
            received: out.received as i32,
            join_requests: out
                .join_requests
                .iter()
                .map(|(id, name)| PersonRecord {
                    id: to_hex(id),
                    name: name.clone(),
                    role: "requested".into(),
                    is_me: false,
                })
                .collect(),
        })
    }

    /// Sync every team; failures are skipped (background sync). Returns new events.
    pub fn sync_all_teams(&self) -> i32 {
        let mut g = self.lock();
        let Ok(me) = identity(&g.store) else { return 0 };
        let teams = g.store.teams().unwrap_or_default();
        teams
            .iter()
            .filter_map(|t| sync_team(&mut g.store, &me, t.id).ok())
            .map(|s| s.received as i32)
            .sum()
    }

    pub fn team_view(&self, team: i64) -> Result<TeamViewRecord> {
        let mut g = self.lock();
        let me = identity(&g.store).map_err(err)?;
        let view = view_of(&mut g.store, &me, team).map_err(err)?;
        view_record(&mut g.store, &me, team, &view).map_err(err)
    }

    /// The team task behind a local task, if it's in a team project.
    pub fn team_task(&self, item_id: i64) -> Option<TeamTaskRecord> {
        let mut g = self.lock();
        let me = identity(&g.store).ok()?;
        let project = g.store.item(item_id)?.project_id;
        let team = g.store.team_of_project(project).ok().flatten()?;
        let uuid = g.store.item_team_uuid(item_id).ok().flatten()?;
        let view = view_of(&mut g.store, &me, team.id).ok()?;
        let rec = view_record(&mut g.store, &me, team.id, &view).ok()?;
        rec.tasks.into_iter().find(|t| t.uuid == uuid)
    }

    /// The thread of a team task (comments and changes), oldest first.
    pub fn team_thread(&self, item_id: i64) -> Vec<FeedRecord> {
        let mut g = self.lock();
        let Ok(me) = identity(&g.store) else {
            return vec![];
        };
        let Some(project) = g.store.item(item_id).map(|i| i.project_id) else {
            return vec![];
        };
        let Some(team) = g.store.team_of_project(project).ok().flatten() else {
            return vec![];
        };
        let Some(uuid) = g.store.item_team_uuid(item_id).ok().flatten() else {
            return vec![];
        };
        let Ok(view) = view_of(&mut g.store, &me, team.id) else {
            return vec![];
        };
        let Ok(rec) = view_record(&mut g.store, &me, team.id, &view) else {
            return vec![];
        };
        let title = view.tasks.get(&uuid).map(|t| t.def.title.clone());
        let mut thread: Vec<FeedRecord> = rec
            .feed
            .into_iter()
            .filter(|f| {
                f.task_title.is_some()
                    && f.task_title == title
                    && f.kind != "task.publish"
                    && f.kind != "task.edit"
            })
            .collect();
        thread.reverse();
        thread
    }

    pub fn team_accept(&self, team: i64, member: String) -> Result<()> {
        self.membership(team, &member, true)
    }

    pub fn team_remove(&self, team: i64, member: String) -> Result<()> {
        self.membership(team, &member, false)
    }

    /// Take a team task ("I'll do this") or let it go.
    pub fn team_commit(&self, item_id: i64, take: bool) -> Result<()> {
        self.with_task(item_id, move |s, uuid| {
            if take {
                s.commit(uuid)
            } else {
                s.release(uuid)
            }
        })
    }

    pub fn team_set_status(
        &self,
        item_id: i64,
        status: String,
        reason: Option<String>,
    ) -> Result<()> {
        let st = parse_status(&status).map_err(err)?;
        self.with_task(item_id, move |s, uuid| {
            s.set_status(uuid, st, reason.clone())
        })
    }

    pub fn team_comment(&self, item_id: i64, text: String) -> Result<()> {
        let text = text.trim().to_string();
        if text.is_empty() {
            return Err(fail("write something first"));
        }
        self.with_task(item_id, move |s, uuid| {
            s.comment(uuid, &text, None).map(drop)
        })
    }

    /// Share a habit's week (name and count, never the days) with the team
    /// of its project.
    pub fn share_habit_week(&self, habit: i64, week_start: String) -> Result<()> {
        let start = crate::parse_date(&week_start)?;
        let mut g = self.lock();
        let me = identity(&g.store).map_err(err)?;
        let h = g
            .store
            .habit(habit)
            .cloned()
            .ok_or_else(|| fail("no such habit"))?;
        let project = h
            .project_id
            .ok_or_else(|| fail("put the habit in a team project first"))?;
        let team = g
            .store
            .team_of_project(project)
            .map_err(err)?
            .ok_or_else(|| fail("the habit's project isn't shared with a team"))?;
        let uuid = g.store.habit_share_uuid(habit).map_err(err)?;
        let body = Body::HabitWeek {
            habit: uuid,
            name: h.name.clone(),
            week_start: week_start.clone(),
            ticks: g.store.habit_week_count(habit, start) as u8,
            target: h.weekly_target,
        };
        Session::open(&mut g.store, team.id, &me)
            .and_then(|mut s| s.append(&body, None))
            .map_err(err)?;
        let _ = sync_team(&mut g.store, &me, team.id);
        Ok(())
    }

    /// Vouch for (`met`) or doubt a shared habit week (its feed id).
    pub fn vouch(&self, team: i64, week_event: String, met: bool) -> Result<()> {
        let mut g = self.lock();
        let me = identity(&g.store).map_err(err)?;
        let body = Body::HabitVouch {
            week: week_event,
            met,
        };
        Session::open(&mut g.store, team, &me)
            .and_then(|mut s| s.append(&body, None))
            .map_err(err)?;
        let _ = sync_team(&mut g.store, &me, team);
        Ok(())
    }
}

impl MetisCore {
    fn membership(&self, team: i64, member: &str, accept: bool) -> Result<()> {
        let mut g = self.lock();
        let me = identity(&g.store).map_err(err)?;
        let id = from_hex32(member).map_err(err)?;
        let view = view_of(&mut g.store, &me, team).map_err(err)?;
        let name = view.name_of(&id);
        let row = team_row(&g.store, team).map_err(err)?;
        let facts = session::local_facts(&g.store, &row).map_err(err)?;
        {
            let mut s = Session::open(&mut g.store, team, &me).map_err(err)?;
            if accept {
                s.accept(&facts, &id, &name).map_err(err)?;
            } else {
                s.remove(&facts, &id, None).map_err(err)?;
            }
        }
        session::carrier_for(&g.store, &row, &me)
            .and_then(|mut c| c.set_access(&id, if accept { "member" } else { "removed" }))
            .map_err(err)?;
        sync_team(&mut g.store, &me, team).map_err(err)?;
        Ok(())
    }

    fn with_task(
        &self,
        item_id: i64,
        f: impl FnOnce(&mut Session<'_>, &str) -> anyhow::Result<()>,
    ) -> Result<()> {
        let mut g = self.lock();
        let me = identity(&g.store).map_err(err)?;
        let project = g
            .store
            .item(item_id)
            .map(|i| i.project_id)
            .ok_or_else(|| fail("no such task"))?;
        let team = g
            .store
            .team_of_project(project)
            .map_err(err)?
            .ok_or_else(|| fail("this task isn't in a team project"))?;
        let uuid = g
            .store
            .item_team_uuid(item_id)
            .map_err(err)?
            .ok_or_else(|| fail("this task isn't shared with the team yet: sync first"))?;
        {
            let mut s = Session::open(&mut g.store, team.id, &me).map_err(err)?;
            f(&mut s, &uuid).map_err(err)?;
        }
        sync_team(&mut g.store, &me, team.id).map_err(err)?;
        Ok(())
    }
}
