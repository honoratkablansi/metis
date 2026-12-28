//! Teams in the app (`docs/TEAMS.md` §9, phase T2): Preferences → Accounts →
//! Teams, the team dialogs, the project menu entries, the task details
//! section, the Activity view, the status bar item, and the sync loop.
//!
//! Keyring access and carrier I/O run on GPUI's background executor; the
//! database is touched only on the UI thread (like Notarize). While the
//! device has no team identity, nothing here runs.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui::{AnyElement, ClipboardItem, Context, Entity, FontWeight, SharedString, Window, div, prelude::*, px};
use gpui_component::Disableable as _;
use gpui_component::Sizable as _;
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::input::{Input, InputState};
use serde_json::json;

use crate::store::Id;
use crate::team::carrier::Carrier;
use crate::team::crypto::to_hex;
use crate::team::event::{Body, TaskStatus};
use crate::team::identity::IdentityId;
use crate::team::keystore;
use crate::team::session::{self, Invite, Session};
use crate::team::verify::Role;
use crate::team::view::TeamView;
use crate::team::Identity;
use crate::ui::{MenuItem, group, icon, pref_row, theme};
use crate::workspace::{Modal, PrefPage, View, Workspace};

/// How often teams are synced while the app runs.
const SYNC_EVERY: Duration = Duration::from_secs(20);

pub struct TeamInputs {
    pub inactive_days: Entity<InputState>,
    pub notice_days: Entity<InputState>,
    pub retention_days: Entity<InputState>,
    pub name: Entity<InputState>,
    pub phrase: Entity<InputState>,
    pub comment: Entity<InputState>,
    pub folder: Entity<InputState>,
}

/// Team state kept by the workspace.
pub struct TeamUi {
    pub identity: Option<Identity>,
    /// Loading the identity from the keyring has finished (with or without one).
    pub loaded: bool,
    pub identity_error: Option<String>,
    pub views: HashMap<Id, TeamView>,
    pub join_requests: HashMap<Id, Vec<(IdentityId, String)>>,
    pub errors: HashMap<Id, String>,
    syncing: HashSet<Id>,
    carriers: HashMap<Id, Arc<Mutex<Box<dyn Carrier>>>>,
    next_sync: Option<Instant>,
    /// The recovery phrase, shown once right after the identity is made.
    pub phrase: Option<String>,
    pub busy: bool,
    ticking: bool,
    pub inputs: TeamInputs,
    /// Activity view filter: one team, or all.
    pub activity_team: Option<Id>,
    /// The team contract's last state read from the chain, per team.
    pub chain: HashMap<Id, crate::team::contract::TeamState>,
    /// Share with Team: record the team on Midnight.
    pub on_chain: bool,
    /// Propose dialog switches.
    pub draft_prune_allowed: bool,
    pub draft_anchor_comments: bool,
    /// A team contract call is running, per team.
    pub chain_busy: HashSet<Id>,
    /// Anchoring in progress (fee payer), per team.
    #[cfg_attr(not(feature = "native"), allow(dead_code))]
    anchoring: HashSet<Id>,
    /// Fee requests being paid (fee payer).
    #[cfg_attr(not(feature = "native"), allow(dead_code))]
    sponsoring: HashSet<crate::team::event::EventId>,
    /// Share with Team: `roster`, `chain` or `anonymous`.
    pub draft_membership: &'static str,
    /// Comment anonymously (anonymous teams).
    pub post_anonymously: bool,
    /// On-chain member ids from join requests, per team.
    pub join_chain_ids: HashMap<Id, HashMap<IdentityId, crate::team::event::ChainIds>>,
}

impl TeamUi {
    pub fn new(window: &mut Window, cx: &mut Context<Workspace>) -> Self {
        let input = |placeholder: &str, window: &mut Window, cx: &mut Context<Workspace>| {
            let placeholder = placeholder.to_string();
            cx.new(|cx| InputState::new(window, cx).placeholder(placeholder))
        };
        Self {
            identity: None,
            loaded: false,
            identity_error: None,
            views: HashMap::new(),
            join_requests: HashMap::new(),
            errors: HashMap::new(),
            syncing: HashSet::new(),
            carriers: HashMap::new(),
            next_sync: None,
            phrase: None,
            busy: false,
            ticking: false,
            inputs: TeamInputs {
                inactive_days: input("Days without activity before a lead counts as inactive (30 or more)", window, cx),
                notice_days: input("Notice period in days (7 or more)", window, cx),
                retention_days: input("Days before old updates may be pruned", window, cx),
                name: input("Your name, as your team will see it", window, cx),
                phrase: cx.new(|cx| {
                    InputState::new(window, cx)
                        .multi_line(true)
                        .auto_grow(3, 6)
                        .placeholder("Your 24-word team recovery phrase")
                }),
                comment: cx.new(|cx| {
                    InputState::new(window, cx)
                        .multi_line(true)
                        .auto_grow(1, 6)
                        .placeholder("Comment for the team…")
                }),
                folder: input("A shared folder, or a relay's https:// address", window, cx),
            },
            activity_team: None,
            chain: HashMap::new(),
            on_chain: true,
            draft_prune_allowed: true,
            draft_anchor_comments: false,
            chain_busy: HashSet::new(),
            anchoring: HashSet::new(),
            sponsoring: HashSet::new(),
            draft_membership: "roster",
            post_anonymously: false,
            join_chain_ids: HashMap::new(),
        }
    }

}

/// The text shown for a feed entry ("commented", "took", …).
fn verb(kind: &str) -> &'static str {
    match kind {
        "identity" => "joined",
        "member.certify" => "accepted a member",
        "member.revoke" => "removed a member",
        "key.rotate" => "replaced their key",
        "policy.propose" => "proposed a change",
        "policy.reject" => "rejected a proposal",
        "task.publish" => "added",
        "task.edit" => "edited",
        "task.remove" => "removed",
        "task.commit" => "will do",
        "task.release" => "released",
        "task.status" => "updated",
        "comment" => "commented on",
        "attachment" => "attached a file to",
        "notarized" => "notarized",
        "habit.week" => "shared a habit week:",
        "habit.vouch" => "replied to a habit week:",
        _ => "posted",
    }
}

fn status_label(s: TaskStatus) -> &'static str {
    match s {
        TaskStatus::InProgress => "In progress",
        TaskStatus::Blocked => "Blocked",
        TaskStatus::Done => "Done",
        TaskStatus::Reopened => "Reopened",
    }
}

fn short_time(t: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(t)
        .map(|d| d.with_timezone(&chrono::Local).format("%-d %b %H:%M").to_string())
        .unwrap_or_else(|_| t.to_string())
}

impl Workspace {
    // ----- lifecycle --------------------------------------------------------

    /// At startup: read the team identity from the keyring (in the
    /// background), then sync every team now and then.
    pub fn teams_start(&mut self, cx: &mut Context<Self>) {
        let Ok(Some((id, key_log, _name))) = self.store.team_identity() else {
            self.teams.loaded = true;
            return;
        };
        let task = cx.background_executor().spawn(async move { keystore::default_store().load() });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.teams.loaded = true;
                match result {
                    Ok(Some(keys)) if keys.current().is_some() => {
                        this.teams.identity = Some(Identity { id, key_log, keys });
                        this.teams_tick_loop(cx);
                    }
                    Ok(_) => {
                        this.teams.identity_error =
                            Some("This device's team keys are missing from the keyring. Restore them from your recovery phrase.".into())
                    }
                    Err(e) => this.teams.identity_error = Some(format!("{e:#}")),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn teams_tick_loop(&mut self, cx: &mut Context<Self>) {
        if self.teams.ticking {
            return;
        }
        self.teams.ticking = true;
        cx.spawn(async move |this, cx| {
            loop {
                let keep = this
                    .update(cx, |this, cx| {
                        if this.teams.identity.is_none() {
                            this.teams.ticking = false;
                            return false;
                        }
                        if this.teams.next_sync.is_none_or(|t| Instant::now() >= t) {
                            this.teams.next_sync = Some(Instant::now() + SYNC_EVERY);
                            this.team_sync_all(cx);
                        }
                        true
                    })
                    .unwrap_or(false);
                if !keep {
                    break;
                }
                cx.background_executor().timer(Duration::from_secs(1)).await;
            }
        })
        .detach();
    }

    pub fn team_sync_all(&mut self, cx: &mut Context<Self>) {
        let teams = self.store.teams().unwrap_or_default();
        for t in teams {
            self.team_sync(t.id, cx);
        }
    }

    /// Sync one team: prepare and collect outgoing events here, publish and
    /// fetch in the background, then store, evaluate and mirror here.
    pub fn team_sync(&mut self, team: Id, cx: &mut Context<Self>) {
        let Some(me) = self.teams.identity.clone() else { return };
        if !self.teams.syncing.insert(team) {
            return;
        }
        let prepared = (|| -> anyhow::Result<_> {
            let row = self.store.team(team)?.ok_or_else(|| anyhow::anyhow!("no such team"))?;
            let membership = session::local_facts(&self.store, &row)?.membership;
            // The leads come from the team contract when there is one.
            let facts = match self.teams.chain.get(&team) {
                Some(st) => crate::team::chain::facts(&row.uuid, membership, st),
                None => session::local_facts(&self.store, &row)?,
            };
            let chain_source = if row.contract_address.is_empty() {
                None
            } else {
                let settings = cx.global::<crate::settings::Settings>().notarize.clone();
                Some((crate::notarize::team_indexer_url(&settings, &row.network)?, row.contract_address.clone()))
            };
            let uuid = row.uuid.clone();
            let mut s = Session::open(&mut self.store, team, &me)?;
            s.prepare(&facts)?;
            let outgoing = s.outgoing()?;
            let carrier = match self.teams.carriers.get(&team) {
                Some(c) => c.clone(),
                None => {
                    let c = Arc::new(Mutex::new(session::carrier_for(&self.store, &row, &me)?));
                    self.teams.carriers.insert(team, c.clone());
                    c
                }
            };
            // Leads keep a relay's access list in line with the team.
            let access: Vec<(IdentityId, &'static str)> = match self.teams.views.get(&team) {
                Some(v) if v.is_lead(&me.id) => v
                    .people
                    .values()
                    .filter_map(|p| match p.role {
                        Role::Member => Some((p.id, "member")),
                        Role::Lead if p.id != me.id => Some((p.id, "lead")),
                        Role::Removed => Some((p.id, "removed")),
                        _ => None,
                    })
                    .collect(),
                _ => vec![],
            };
            Ok((facts, outgoing, carrier, access, chain_source, uuid, membership))
        })();
        let (facts, outgoing, carrier, access, chain_source, uuid, membership) = match prepared {
            Ok(p) => p,
            Err(e) => {
                self.teams.syncing.remove(&team);
                self.teams.errors.insert(team, format!("{e:#}"));
                cx.notify();
                return;
            }
        };
        let task = cx.background_executor().spawn(async move {
            let mut c = carrier.lock().map_err(|_| anyhow::anyhow!("carrier lock poisoned"))?;
            for (member, role) in access {
                c.set_access(&member, role)?;
            }
            let mut published = vec![];
            for raw in outgoing {
                let ev = crate::team::event::Event::from_bytes(&raw)?;
                c.publish(&ev)?;
                published.push(raw);
            }
            let fetched = c.fetch_new()?;
            drop(c);
            let state = match chain_source {
                Some((url, address)) => Some(read_team_state(&url, &address)?),
                None => None,
            };
            anyhow::Ok((published, fetched, state))
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.teams.syncing.remove(&team);
                let applied = result.and_then(|(published, fetched, state)| {
                    let facts = match &state {
                        Some(st) => crate::team::chain::facts(&uuid, membership, st),
                        None => facts,
                    };
                    if let Some(st) = state {
                        this.teams.chain.insert(team, st);
                    }
                    let mut s = Session::open(&mut this.store, team, &me)?;
                    s.mark_published(&published)?;
                    let out = s.ingest(fetched, &facts)?;
                    this.team_apply_governance(team, &out.view, cx);
                    Ok(out)
                });
                match applied {
                    Ok(out) => {
                        this.teams.errors.remove(&team);
                        this.team_notify_new(team, &me, &out.view);
                        this.teams.join_requests.insert(team, out.join_requests);
                        this.teams.join_chain_ids.insert(team, out.join_chain_ids);
                        this.teams.views.insert(team, out.view);
                    }
                    Err(e) => {
                        this.teams.errors.insert(team, format!("{e:#}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// After a sync of an on-chain team: keep the adopted policy, and carry
    /// out adopted prunes on our own events (once each).
    fn team_apply_governance(&mut self, team: Id, view: &TeamView, cx: &mut Context<Self>) {
        let Some(state) = self.teams.chain.get(&team).cloned() else { return };
        let Ok(Some(row)) = self.store.team(team) else { return };
        if let Some(p) = crate::team::governance::active_policy(view, &state, row.policy.as_deref())
            && row.policy.as_deref() != Some(&p.to_bytes()[..])
            && let Err(e) = self.store.set_team_policy(team, &p.to_bytes(), &p.hash())
        {
            log::error!("storing the adopted policy: {e:#}");
        }
        self.team_anchor_if_due(team, view, &state, cx);
        self.team_pay_fee_requests(team, view, &state, cx);
        let mut config = self.store.team_config(team).unwrap_or_default();
        let done: Vec<String> = config
            .get("pruned")
            .and_then(|v| v.as_array())
            .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
            .unwrap_or_default();
        let todo: Vec<_> = crate::team::governance::adopted_prunes(view, &state)
            .into_iter()
            .filter(|r| !done.contains(&to_hex(&r.hash())))
            .collect();
        let (Some(me), Some(carrier)) = (self.teams.identity.clone(), self.teams.carriers.get(&team).cloned()) else { return };
        for r in todo {
            let hash = to_hex(&r.hash());
            let mut list = done.clone();
            list.push(hash);
            config["pruned"] = serde_json::Value::from(list);
            let _ = self.store.set_team_config(team, &config);
            let before = r.before.clone();
            let carrier = carrier.clone();
            let id = me.id;
            cx.background_executor()
                .spawn(async move {
                    if let Ok(mut c) = carrier.lock() {
                        match c.prune_before(&id, &before) {
                            Ok(n) => log::info!("pruned {n} of our events from before {before}"),
                            Err(e) => log::warn!("pruning: {e:#}"),
                        }
                    }
                })
                .detach();
        }
    }

    /// The fee payer's job (`docs/TEAMS.md` §6.3): when a batch is due, anchor
    /// its root and publish the receipts. Runs on the device of the lead the
    /// policy names as payer.
    fn team_anchor_if_due(&mut self, team: Id, view: &TeamView, state: &crate::team::contract::TeamState, cx: &mut Context<Self>) {
        #[cfg(feature = "native")]
        {
            let Some(me) = self.teams.identity.clone() else { return };
            let Some(notary) = self.notarize.notary.clone() else { return };
            let Ok(Some(row)) = self.store.team(team) else { return };
            let Some(policy) = crate::team::governance::active_policy(view, state, row.policy.as_deref()) else { return };
            if policy.fee_payer.who != to_hex(&me.id) || self.teams.anchoring.contains(&team) || notary.config().network.id() != row.network {
                return;
            }
            let Ok(uuid) = uuid::Uuid::parse_str(&row.uuid) else { return };
            let Ok(payer_secret) = crate::team::chain::payer_secret(&me, &uuid) else { return };
            if crate::team::contract::payer_id(&payer_secret) != state.payer {
                return;
            }
            let pending = crate::team::anchor::unanchored(view, state, &policy);
            let max = policy.anchor_batch.max_ids as usize;
            let oldest_due = pending.first().is_some_and(|(_, t)| {
                chrono::DateTime::parse_from_rfc3339(t).is_ok_and(|d| {
                    chrono::Utc::now().signed_duration_since(d) >= chrono::Duration::minutes(i64::from(policy.anchor_batch.minutes))
                })
            });
            if pending.is_empty() || (pending.len() < max && !oldest_due) {
                return;
            }
            let ids: Vec<_> = pending.iter().take(max).map(|(id, _)| *id).collect();
            let (Ok(root), Ok(receipts)) = (crate::team::anchor::root(&ids), crate::team::anchor::receipts(&ids)) else { return };
            let Ok(address) = crate::notary::from_hex32(&row.contract_address) else { return };
            self.teams.anchoring.insert(team);
            let task = cx.background_executor().spawn(async move {
                notary.team_call(address, &move |_, _| Ok(crate::team::program::Action::AnchorBatch { root, payer_secret }))
            });
            cx.spawn(async move |this, cx| {
                let result = task.await;
                let _ = this.update(cx, |this, cx| {
                    this.teams.anchoring.remove(&team);
                    match result {
                        Ok((tx_hash, block_height, block_time_ms)) => {
                            let body = Body::AnchorReceipts { tx_hash, block_height, block_time_ms, receipts };
                            this.team_with_session(team, cx, move |s, _| s.append(&body, None).map(drop));
                        }
                        Err(e) => log::warn!("anchoring: {e}"),
                    }
                });
            })
            .detach();
        }
        #[cfg(not(feature = "native"))]
        let _ = (team, view, state, cx);
    }

    /// A member's contract call, paid by the team wallet (`docs/TEAMS.md`
    /// §3.5): built and proved here without a wallet, then handed to the fee
    /// payer in an encrypted `fee.request`.
    #[cfg(feature = "native")]
    fn team_member_chain_call(
        &mut self,
        team: Id,
        what: &'static str,
        build: impl Fn(u64, &crate::team::contract::TeamState) -> anyhow::Result<crate::team::program::Action> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        let Some(row) = self.store.team(team).ok().flatten() else { return };
        let Ok(address) = crate::notary::from_hex32(&row.contract_address) else { return };
        let settings = cx.global::<crate::settings::Settings>().notarize.clone();
        let endpoints = match crate::notarize::team_endpoints(&settings, &row.network) {
            Ok(e) => e,
            Err(e) => return self.show_error(anyhow::anyhow!("{e}"), cx),
        };
        self.show_message(format!("{what}: proving on this computer…"), cx);
        let task = cx.background_executor().spawn(async move { crate::native::sponsor::team_call_unpaid(&endpoints, address, &build) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(bytes) => {
                    let body = Body::FeeRequest { what: what.into(), tx: crate::team::crypto::to_b64(&bytes) };
                    this.team_with_session(team, cx, move |s, _| s.append(&body, None).map(drop));
                    this.show_message(format!("{what}: sent to the team's fee payer."), cx);
                }
                Err(e) => this.show_error(anyhow::anyhow!("{what}: {e:#}"), cx),
            });
        })
        .detach();
    }

    /// The fee payer's job: pay members' fee requests within the policy's
    /// daily quota, and answer each with a `fee.done`.
    fn team_pay_fee_requests(&mut self, team: Id, view: &TeamView, state: &crate::team::contract::TeamState, cx: &mut Context<Self>) {
        #[cfg(feature = "native")]
        {
            let Some(me) = self.teams.identity.clone() else { return };
            let Some(notary) = self.notarize.notary.clone() else { return };
            let Ok(Some(row)) = self.store.team(team) else { return };
            let Some(policy) = crate::team::governance::active_policy(view, state, row.policy.as_deref()) else { return };
            if policy.fee_payer.who != to_hex(&me.id) || notary.config().network.id() != row.network {
                return;
            }
            let Ok(address) = crate::notary::from_hex32(&row.contract_address) else { return };
            let answered: HashSet<String> = view
                .bodies
                .values()
                .filter_map(|b| match b {
                    Body::FeeDone { request, .. } => Some(request.clone()),
                    _ => None,
                })
                .collect();
            let day_ago = (chrono::Utc::now() - chrono::Duration::days(1)).to_rfc3339();
            for f in view.feed.iter().rev() {
                let Some(Body::FeeRequest { tx, .. }) = view.bodies.get(&f.id) else { continue };
                let id_hex = to_hex(&f.id);
                if answered.contains(&id_hex) || self.teams.sponsoring.contains(&f.id) || f.author == Some(me.id) {
                    continue;
                }
                // Paid requests by the same member in the last day.
                let used = view
                    .feed
                    .iter()
                    .filter(|g| g.time > day_ago)
                    .filter(|g| match view.bodies.get(&g.id) {
                        Some(Body::FeeDone { request, tx_hash: Some(_), .. }) => view
                            .feed
                            .iter()
                            .any(|r| to_hex(&r.id) == *request && r.author == f.author),
                        _ => false,
                    })
                    .count();
                if used >= policy.fee_payer.fee_quota as usize {
                    let body = Body::FeeDone { request: id_hex, tx_hash: None, error: Some("the member's daily quota is used up".into()) };
                    self.team_with_session(team, cx, move |s, _| s.append(&body, None).map(drop));
                    continue;
                }
                let Ok(bytes) = crate::team::crypto::from_b64(tx) else { continue };
                self.teams.sponsoring.insert(f.id);
                let notary = notary.clone();
                let event = f.id;
                let task = cx
                    .background_executor()
                    .spawn(async move { notary.team_sponsor(&bytes, address, &["rotate_member", "anchor_anon"]) });
                cx.spawn(async move |this, cx| {
                    let result = task.await;
                    let _ = this.update(cx, |this, cx| {
                        this.teams.sponsoring.remove(&event);
                        let body = match result {
                            Ok(tx_hash) => Body::FeeDone { request: to_hex(&event), tx_hash: Some(tx_hash), error: None },
                            Err(e) => Body::FeeDone { request: to_hex(&event), tx_hash: None, error: Some(e.to_string()) },
                        };
                        this.team_with_session(team, cx, move |s, _| s.append(&body, None).map(drop));
                    });
                })
                .detach();
            }
        }
        #[cfg(not(feature = "native"))]
        let _ = (team, view, state, cx);
    }

    /// When an event was anchored, if it was (for the thread and the feed).
    pub fn team_anchored(&self, team: Id) -> HashMap<crate::team::event::EventId, (i64, i64)> {
        match (self.teams.views.get(&team), self.teams.chain.get(&team)) {
            (Some(v), Some(st)) => {
                let row = self.store.team(team).ok().flatten();
                match crate::team::governance::active_policy(v, st, row.as_ref().and_then(|r| r.policy.as_deref())) {
                    Some(p) => crate::team::anchor::verified(v, st, &p),
                    None => HashMap::new(),
                }
            }
            _ => HashMap::new(),
        }
    }

    /// Desktop notifications for new comments and status changes by others
    /// on tasks we hold, or on any task when we lead.
    fn team_notify_new(&mut self, team: Id, me: &Identity, view: &TeamView) {
        let Some(old) = self.teams.views.get(&team) else { return };
        let seen: HashSet<_> = old.feed.iter().map(|f| f.id).collect();
        let lead = view.is_lead(&me.id);
        for f in view.feed.iter().filter(|f| !seen.contains(&f.id)) {
            if f.author == Some(me.id) || !matches!(f.kind, "comment" | "task.status" | "task.commit") {
                continue;
            }
            let task = f.task.as_ref().and_then(|t| view.tasks.get(t));
            let mine = task.is_some_and(|t| t.committed == Some(me.id));
            if !(lead || mine) {
                continue;
            }
            let who = f.author.map(|a| view.name_of(&a)).unwrap_or_default();
            let title = task.map(|t| t.def.title.clone()).unwrap_or_default();
            let body = match view.bodies.get(&f.id) {
                Some(Body::Comment { text, .. }) => text.clone(),
                Some(Body::TaskStatusChange { status, .. }) => status_label(*status).to_string(),
                _ => verb(f.kind).to_string(),
            };
            if let Err(e) = notify_rust::Notification::new()
                .appname("Metis")
                .summary(&format!("{who} · {title}"))
                .body(&body)
                .show()
            {
                log::warn!("desktop notification failed: {e}");
            }
        }
    }

    // ----- identity ---------------------------------------------------------

    fn team_create_identity(&mut self, cx: &mut Context<Self>) {
        let name = self.teams.inputs.name.read(cx).value().trim().to_string();
        if name.is_empty() {
            return self.show_message("Type the name your team will see first.", cx);
        }
        self.teams.busy = true;
        let task = cx.background_executor().spawn(async move {
            let store = keystore::default_store();
            Identity::create(&*store).map(|(me, root)| (me, root.phrase()))
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.teams.busy = false;
                match result.and_then(|(me, phrase)| {
                    this.store.set_team_identity(&me.id, &me.key_log, &name)?;
                    Ok((me, phrase))
                }) {
                    Ok((me, phrase)) => {
                        this.teams.identity = Some(me);
                        this.teams.identity_error = None;
                        this.teams.phrase = Some(phrase);
                        this.modal = Some(Modal::TeamPhrase);
                        this.teams_tick_loop(cx);
                    }
                    Err(e) => this.show_error(e, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Rotate Key (§2.2) or, without an identity here, restore it from the
    /// phrase (a new computer).
    fn team_apply_phrase(&mut self, cx: &mut Context<Self>) {
        let phrase = self.teams.inputs.phrase.read(cx).value().trim().to_string();
        let phrase_for_chain = phrase.clone();
        let current = self.teams.identity.clone();
        let stored = self.store.team_identity().ok().flatten();
        self.teams.busy = true;
        let task = cx.background_executor().spawn(async move {
            let store = keystore::default_store();
            match current {
                Some(mut me) => me.rotate(&phrase, &*store).map(|()| (me, true)),
                None => {
                    let generation = stored.as_ref().map_or(0, |(_, log, _)| log.current_generation());
                    let me = Identity::restore(&phrase, generation, &*store)?;
                    if let Some((id, _, _)) = stored
                        && id != me.id
                    {
                        anyhow::bail!("that recovery phrase belongs to another identity");
                    }
                    Ok((me, false))
                }
            }
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.teams.busy = false;
                let done = result.and_then(|(me, rotated)| {
                    let name = this.store.team_identity()?.map(|(_, _, n)| n).unwrap_or_default();
                    this.store.set_team_identity(&me.id, &me.key_log, &name)?;
                    if rotated {
                        for t in this.store.teams()? {
                            Session::open(&mut this.store, t.id, &me)?.announce_rotation()?;
                        }
                    }
                    Ok((me, rotated))
                })
                .map(|(me, rotated)| {
                    if rotated {
                        this.team_rotate_on_chain(&me, &phrase_for_chain, cx);
                    }
                    (me, rotated)
                });
                match done {
                    Ok((me, rotated)) => {
                        this.teams.identity = Some(me);
                        this.teams.identity_error = None;
                        this.modal = Some(Modal::Preferences(PrefPage::Teams));
                        this.show_message(
                            if rotated {
                                "Key replaced. Your teams will stop accepting the old one."
                            } else {
                                "Team identity restored on this computer."
                            },
                            cx,
                        );
                        this.teams.next_sync = None;
                        this.teams_tick_loop(cx);
                    }
                    Err(e) => this.show_error(e, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Run (or resume) a team contract's staged deploy in the background. If
    /// it stops halfway, the address and genesis are kept in the team's
    /// config, and Team Settings offers to finish it.
    #[cfg(feature = "native")]
    fn team_run_deploy(
        &mut self,
        team: Id,
        notary: Arc<crate::notarize::Notary>,
        genesis: crate::team::program::TeamGenesis,
        resume: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let network = notary.config().network.id().to_string();
        let seen: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(resume.clone()));
        let seen_bg = seen.clone();
        let task = cx.background_executor().spawn(async move {
            let on_address = move |a: &str| {
                if let Ok(mut s) = seen_bg.lock() {
                    *s = Some(a.to_string());
                }
            };
            notary.team_deploy(&genesis, resume.as_deref(), &on_address)
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                let mut config = this.store.team_config(team).unwrap_or_default();
                match result {
                    Ok(address) => {
                        if let Some(o) = config.as_object_mut() {
                            o.remove("pending_deploy");
                        }
                        let _ = this.store.set_team_config(team, &config);
                        if let Err(e) = this.store.set_team_chain(team, &network, &address) {
                            return this.show_error(e, cx);
                        }
                        this.show_message("The team is recorded on Midnight. Invite people from Team Settings.", cx);
                        this.team_sync(team, cx);
                    }
                    Err(e) => {
                        let address = seen.lock().ok().and_then(|s| s.clone());
                        config["pending_deploy"] = json!({
                            "address": address,
                            "network": network,
                            "policy": to_hex(&genesis.policy),
                            "first_lead": to_hex(&genesis.first_lead),
                            "first_next": to_hex(&genesis.first_next),
                            "first_identity": to_hex(&genesis.first_identity),
                            "payer": to_hex(&genesis.payer),
                            "inactive_secs": genesis.inactive_secs,
                            "notice_secs": genesis.notice_secs,
                            "anon_daily_limit": genesis.anon_daily_limit,
                        });
                        let _ = this.store.set_team_config(team, &config);
                        this.show_error(anyhow::anyhow!("recording the team on Midnight stopped: {e}. Finish it from Team Settings."), cx);
                    }
                }
            });
        })
        .detach();
    }

    /// Finish an interrupted staged deploy (Team Settings).
    fn team_resume_deploy(&mut self, team: Id, cx: &mut Context<Self>) {
        #[cfg(feature = "native")]
        {
            let Some(notary) = self.notarize.notary.clone() else {
                return self.show_message("Turn on Notarize first.", cx);
            };
            let config = self.store.team_config(team).unwrap_or_default();
            let p = &config["pending_deploy"];
            let h = |k: &str| crate::team::crypto::from_hex_n::<32>(p[k].as_str().unwrap_or(""));
            let genesis = (|| -> anyhow::Result<_> {
                Ok(crate::team::program::TeamGenesis {
                    policy: h("policy")?,
                    first_lead: h("first_lead")?,
                    first_next: h("first_next")?,
                    first_identity: h("first_identity")?,
                    payer: h("payer")?,
                    inactive_secs: p["inactive_secs"].as_u64().unwrap_or(0),
                    notice_secs: p["notice_secs"].as_u64().unwrap_or(0),
                    anon_daily_limit: p["anon_daily_limit"].as_u64().unwrap_or(0) as u8,
                })
            })();
            let genesis = match genesis {
                Ok(g) => g,
                Err(e) => return self.show_error(e, cx),
            };
            let resume = p["address"].as_str().map(String::from);
            self.show_message("Finishing the team's record on Midnight…", cx);
            self.team_run_deploy(team, notary, genesis, resume, cx);
        }
        #[cfg(not(feature = "native"))]
        let _ = (team, cx);
    }

    /// After a key replacement: rotate our lead id in every on-chain team
    /// where the chain knows an older generation of ours (needs the phrase).
    fn team_rotate_on_chain(&mut self, me: &Identity, phrase: &str, cx: &mut Context<Self>) {
        let Ok(root) = crate::team::identity::IdentityRoot::from_phrase(phrase) else { return };
        let teams: Vec<(Id, String)> = self.store.teams().unwrap_or_default().into_iter().map(|t| (t.id, t.uuid)).collect();
        for (team, uuid) in teams {
            let (Some(state), Ok(uuid)) = (self.teams.chain.get(&team).cloned(), uuid::Uuid::parse_str(&uuid)) else { continue };
            let state = &state;
            #[cfg(feature = "native")]
            if let Some(from) = crate::team::chain::my_generation(me, &uuid, state, crate::team::chain::ChainRole::Member)
                && from < me.key_log.current_generation()
                && let Ok((old_id, new_id, new_next, next_secret)) = crate::team::chain::rotation(&root, from, &uuid, crate::team::chain::ChainRole::Member)
            {
                self.team_member_chain_call(
                    team,
                    "Replacing your member key on Midnight",
                    move |_, _| Ok(crate::team::program::Action::RotateMember { old_id, new_id, new_next, next_secret }),
                    cx,
                );
            }
            let Some(from) = crate::team::chain::my_generation(me, &uuid, state, crate::team::chain::ChainRole::Lead) else { continue };
            if from >= me.key_log.current_generation() {
                continue;
            }
            match crate::team::chain::rotation(&root, from, &uuid, crate::team::chain::ChainRole::Lead) {
                Ok((old_id, new_id, new_next, next_secret)) => self.team_chain_call(
                    team,
                    "Replacing your lead key on Midnight",
                    move |_, _| Ok(crate::team::program::Action::RotateLead { old_id, new_id, new_next, next_secret }),
                    cx,
                ),
                Err(e) => log::error!("on-chain rotation: {e:#}"),
            }
        }
    }

    // ----- team actions -----------------------------------------------------

    fn team_create(&mut self, project: Id, cx: &mut Context<Self>) {
        let Some(me) = self.teams.identity.clone() else { return };
        let place = self.teams.inputs.folder.read(cx).value().trim().to_string();
        let carrier = if place.starts_with("https://") || place.starts_with("http://127.0.0.1") || place.starts_with("http://localhost") {
            json!({"relay": place})
        } else if !place.is_empty() && std::path::Path::new(&place).is_dir() {
            json!({"folder": place})
        } else {
            return self.show_message("Choose a folder your team shares, or type a relay's https:// address.", cx);
        };
        let name = self.store.project(project).map(|p| p.name.clone()).unwrap_or_default();
        let my_name = self.store.team_identity().ok().flatten().map(|(_, _, n)| n).unwrap_or_default();
        // On Midnight: the phrase gives the commitment to our next key.
        let chain = if self.teams.on_chain {
            let Some(notary) = self.notarize.notary.clone() else {
                return self.show_message("Turn on Notarize (Preferences → Accounts → Midnight) to record the team on Midnight, or switch that off.", cx);
            };
            let phrase = self.teams.inputs.phrase.read(cx).value().trim().to_string();
            let root = match crate::team::identity::IdentityRoot::from_phrase(&phrase) {
                Ok(r) if r.id() == me.id => r,
                Ok(_) => return self.show_message("That recovery phrase belongs to another identity.", cx),
                Err(e) => return self.show_error(e, cx),
            };
            Some((notary, root))
        } else {
            None
        };
        let team = match session::create_team(&mut self.store, &me, &my_name, project, &name, carrier.clone()) {
            Ok(t) => t,
            Err(e) => return self.show_error(e, cx),
        };
        let membership = if self.teams.on_chain { self.teams.draft_membership } else { "roster" };
        let mut config = self.store.team_config(team).unwrap_or_default();
        config["membership"] = serde_json::Value::from(membership);
        let _ = self.store.set_team_config(team, &config);
        self.modal = Some(Modal::TeamSettings(team));
        let Some((notary, root)) = chain else {
            self.show_message(format!("“{name}” is now a team project. Invite people from Team Settings."), cx);
            self.team_sync(team, cx);
            return cx.notify();
        };
        #[cfg(feature = "native")]
        {
            let prepared = (|| -> anyhow::Result<_> {
                let row = self.store.team(team)?.ok_or_else(|| anyhow::anyhow!("no such team"))?;
                let uuid = uuid::Uuid::parse_str(&row.uuid)?;
                let transport = crate::team::policy::Transport {
                    carrier: if carrier.get("relay").is_some() { "relay".into() } else { "folder".into() },
                    folder: carrier.get("folder").and_then(|v| v.as_str()).map(String::from),
                    relay: carrier.get("relay").and_then(|v| v.as_str()).map(String::from),
                };
                let mut policy = crate::team::policy::Policy::new(&row.uuid, &name, &me.id, transport);
                match membership {
                    "chain" => policy.membership = crate::team::policy::MembershipMode::Chain,
                    "anonymous" => policy.membership = crate::team::policy::MembershipMode::Anonymous,
                    _ => {}
                }
                policy.validate()?;
                let generation = me.key_log.current_generation();
                let ids = crate::team::chain::ids_from_root(&root, generation, &uuid, crate::team::chain::ChainRole::Lead);
                let genesis = crate::team::program::TeamGenesis {
                    policy: policy.hash(),
                    first_lead: ids.id,
                    first_next: ids.next,
                    first_identity: me.id,
                    payer: crate::team::chain::payer_chain_id(&me, &uuid)?,
                    inactive_secs: policy.inactive_secs(),
                    notice_secs: policy.notice_secs(),
                    anon_daily_limit: if membership == "anonymous" { policy.anon_daily_posts.clamp(1, 255) as u8 } else { 0 },
                };
                self.store.set_team_policy(team, &policy.to_bytes(), &policy.hash())?;
                Ok(genesis)
            })();
            let genesis = match prepared {
                Ok(g) => g,
                Err(e) => return self.show_error(e, cx),
            };
            self.show_message(format!("Recording “{name}” on Midnight… This takes a couple of minutes and a small DUST fee."), cx);
            self.team_run_deploy(team, notary, genesis, None, cx);
        }
        #[cfg(not(feature = "native"))]
        {
            let _ = (notary, root);
            self.show_message("This build of Metis can't record teams on Midnight.", cx);
        }
        cx.notify();
    }

    fn team_save_invite(&mut self, team: Id, cx: &mut Context<Self>) {
        let config = self.store.team_config(team).unwrap_or_default();
        let carrier = config.get("carrier").cloned().unwrap_or_default();
        let invite = match session::invite(&mut self.store, team, carrier) {
            Ok(i) => i,
            Err(e) => return self.show_error(e, cx),
        };
        let json = match serde_json::to_vec_pretty(&invite.to_json()) {
            Ok(j) => j,
            Err(e) => return self.show_error(e.into(), cx),
        };
        let name = format!("{}.metis-team-invite.json", invite.name.replace(['/', '\\'], "-"));
        let dir = dirs::document_dir().unwrap_or_else(|| Self::backup_dir(cx));
        let receiver = cx.prompt_for_new_path(&dir, Some(&name));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(path))) = receiver.await else { return };
            let written = write_private(&path, &json);
            let _ = this.update(cx, |this, cx| match written {
                Ok(()) => this.show_message(
                    format!("Invite saved to {}. Send it privately: whoever has it can ask to join.", path.display()),
                    cx,
                ),
                Err(e) => this.show_error(anyhow::anyhow!("writing {}: {e}", path.display()), cx),
            });
        })
        .detach();
    }

    fn team_join(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let Some(me) = self.teams.identity.clone() else { return };
        let invite = match std::fs::read(&path)
            .map_err(anyhow::Error::from)
            .and_then(|b| Invite::from_json(&serde_json::from_slice(&b)?))
        {
            Ok(i) => i,
            Err(e) => return self.show_error(e, cx),
        };
        let my_name = self.store.team_identity().ok().flatten().map(|(_, _, n)| n).unwrap_or_default();
        let chain = if invite.membership == "anonymous" {
            match uuid::Uuid::parse_str(&invite.team).map_err(anyhow::Error::from).and_then(|u| crate::team::chain::anon_leaf(&me, &u)) {
                Ok(leaf) => Some(crate::team::event::ChainIds { id: to_hex(&leaf), next: String::new() }),
                Err(e) => return self.show_error(e, cx),
            }
        } else if invite.membership == "chain" {
            let phrase = self.teams.inputs.phrase.read(cx).value().trim().to_string();
            let ids = crate::team::identity::IdentityRoot::from_phrase(&phrase).and_then(|root| {
                anyhow::ensure!(root.id() == me.id, "that recovery phrase belongs to another identity");
                let uuid = uuid::Uuid::parse_str(&invite.team)?;
                let ids = crate::team::chain::ids_from_root(&root, me.key_log.current_generation(), &uuid, crate::team::chain::ChainRole::Member);
                Ok(crate::team::event::ChainIds { id: to_hex(&ids.id), next: to_hex(&ids.next) })
            });
            match ids {
                Ok(i) => Some(i),
                Err(e) => return self.show_error(e, cx),
            }
        } else {
            None
        };
        match session::join_with(&mut self.store, &me, &my_name, &invite, chain) {
            Ok(team) => {
                self.modal = None;
                self.show_message(
                    format!("Asked to join “{}”. Its tasks appear once a lead accepts you.", invite.name),
                    cx,
                );
                if let Some(p) = self.store.team(team).ok().flatten().and_then(|t| t.project_id) {
                    self.view = View::Project(p);
                }
                self.team_sync(team, cx);
            }
            Err(e) => self.show_error(e, cx),
        }
        cx.notify();
    }

    pub(crate) fn team_with_session(
        &mut self,
        team: Id,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut Session<'_>, &crate::team::verify::Facts) -> anyhow::Result<()>,
    ) {
        let Some(me) = self.teams.identity.clone() else { return };
        let result = (|| {
            let row = self.store.team(team)?.ok_or_else(|| anyhow::anyhow!("no such team"))?;
            let facts = session::local_facts(&self.store, &row)?;
            let mut s = Session::open(&mut self.store, team, &me)?;
            f(&mut s, &facts)
        })();
        match result {
            Ok(()) => self.team_sync(team, cx),
            Err(e) => self.show_error(e, cx),
        }
        cx.notify();
    }

    /// The team and task id of a task in a team project, if it's published.
    pub fn team_task_of(&self, item: Id) -> Option<(Id, String)> {
        let it = self.store.item(item)?;
        let team = self.store.team_of_project(it.project_id).ok().flatten()?;
        let uuid = self.store.item_team_uuid(item).ok().flatten()?;
        Some((team.id, uuid))
    }

    fn team_comment(&mut self, item: Id, window: &mut Window, cx: &mut Context<Self>) {
        let Some((team, uuid)) = self.team_task_of(item) else { return };
        let text = self.teams.inputs.comment.read(cx).value().trim().to_string();
        if text.is_empty() {
            return;
        }
        self.teams.inputs.comment.update(cx, |i, cx| i.set_value("", window, cx));
        if self.teams.post_anonymously && self.team_is_anonymous(team) {
            return self.team_post_anonymous(team, Body::Comment { task: uuid, text, reply_to: None, replaces: None }, cx);
        }
        self.team_with_session(team, cx, move |s, _| s.comment(&uuid, &text, None).map(drop));
    }

    /// Attach a file to a team task: read and encrypted in the background,
    /// the encrypted blob put on the carrier, then the event recorded.
    fn team_attach(&mut self, item: Id, cx: &mut Context<Self>) {
        let Some((team, uuid)) = self.team_task_of(item) else { return };
        let Some(me) = self.teams.identity.clone() else { return };
        let receiver = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Attach a file for the team".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = receiver.await else { return };
            let Some(path) = paths.into_iter().next() else { return };
            let prepared = this.update(cx, |this, _| -> anyhow::Result<_> {
                let row = this.store.team(team)?.ok_or_else(|| anyhow::anyhow!("no such team"))?;
                let key = Session::open(&mut this.store, team, &me)?.current_key()?;
                let carrier = match this.teams.carriers.get(&team) {
                    Some(c) => c.clone(),
                    None => {
                        let c = Arc::new(Mutex::new(session::carrier_for(&this.store, &row, &me)?));
                        this.teams.carriers.insert(team, c.clone());
                        c
                    }
                };
                Ok((key, carrier))
            });
            let Ok(Ok((key, carrier))) = prepared else {
                let _ = this.update(cx, |this, cx| this.show_message("This team has no key yet, so nothing can be attached.", cx));
                return;
            };
            let sent = cx
                .background_executor()
                .spawn(async move {
                    let sealed = session::seal_attachment(&key, &path)?;
                    carrier.lock().map_err(|_| anyhow::anyhow!("carrier lock poisoned"))?.put_blob(&sealed.id, &sealed.blob)?;
                    anyhow::Ok(sealed)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                let recorded = sent.and_then(|sealed| {
                    Session::open(&mut this.store, team, &me)?.record_attachment(&uuid, &sealed)?;
                    Ok(sealed.name)
                });
                match recorded {
                    Ok(name) => {
                        this.show_message(format!("{name} attached, encrypted for the team."), cx);
                        this.team_sync(team, cx);
                    }
                    Err(e) => this.show_error(e, cx),
                }
            });
        })
        .detach();
    }

    /// Fetch, decrypt and save a team attachment.
    fn team_save_attachment(&mut self, team: Id, blob: String, sha: String, name: String, cx: &mut Context<Self>) {
        let Some(me) = self.teams.identity.clone() else { return };
        let prepared = (|| -> anyhow::Result<_> {
            let row = self.store.team(team)?.ok_or_else(|| anyhow::anyhow!("no such team"))?;
            let keys = self.store.team_keys(team)?;
            let carrier = match self.teams.carriers.get(&team) {
                Some(c) => c.clone(),
                None => {
                    let c = Arc::new(Mutex::new(session::carrier_for(&self.store, &row, &me)?));
                    self.teams.carriers.insert(team, c.clone());
                    c
                }
            };
            Ok((keys, carrier))
        })();
        let (keys, carrier) = match prepared {
            Ok(p) => p,
            Err(e) => return self.show_error(e, cx),
        };
        let dir = dirs::download_dir().or_else(dirs::document_dir).unwrap_or_else(|| Self::backup_dir(cx));
        let receiver = cx.prompt_for_new_path(&dir, Some(&name));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(path))) = receiver.await else { return };
            let saved = cx
                .background_executor()
                .spawn(async move {
                    let mut c = carrier.lock().map_err(|_| anyhow::anyhow!("carrier lock poisoned"))?;
                    let plain = session::open_attachment(&mut **c, &keys, &blob, &sha)?;
                    std::fs::write(&path, plain)?;
                    anyhow::Ok(path)
                })
                .await;
            let _ = this.update(cx, |this, cx| match saved {
                Ok(path) => this.show_message(format!("Saved to {}", path.display()), cx),
                Err(e) => this.show_error(e, cx),
            });
        })
        .detach();
    }

    // ----- team contract actions --------------------------------------------

    /// Run a team contract call from the Notarize wallet in the background,
    /// then sync. `build` makes the action from the chain's time and state.
    #[cfg(feature = "native")]
    fn team_chain_call(
        &mut self,
        team: Id,
        what: &'static str,
        build: impl Fn(u64, &crate::team::contract::TeamState) -> anyhow::Result<crate::team::program::Action> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        let Some(notary) = self.notarize.notary.clone() else {
            return self.show_message("Turn on Notarize (Preferences → Accounts → Midnight): team decisions are recorded with its wallet.", cx);
        };
        let Some(row) = self.store.team(team).ok().flatten() else { return };
        let Ok(address) = crate::notary::from_hex32(&row.contract_address) else {
            return self.show_message("This team isn't recorded on Midnight.", cx);
        };
        if notary.config().network.id() != row.network {
            return self.show_message(format!("This team is on {}; switch Notarize to that network first.", row.network), cx);
        }
        if !self.teams.chain_busy.insert(team) {
            return self.show_message("Another decision for this team is still being recorded.", cx);
        }
        self.show_message(format!("{what}: recording on Midnight…"), cx);
        let task = cx.background_executor().spawn(async move { notary.team_call(address, &build) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.teams.chain_busy.remove(&team);
                match result {
                    Ok(_) => {
                        this.show_message(format!("{what}: recorded."), cx);
                        this.team_sync(team, cx);
                    }
                    Err(e) => this.show_error(anyhow::anyhow!("{what}: {e}"), cx),
                }
            });
        })
        .detach();
    }

    #[cfg(not(feature = "native"))]
    fn team_chain_call(
        &mut self,
        _team: Id,
        _what: &'static str,
        _build: impl Fn(u64, &crate::team::contract::TeamState) -> anyhow::Result<crate::team::program::Action> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        self.show_message("This build of Metis can't record team decisions on Midnight.", cx);
    }

    /// Our lead secret in a team's contract (the generation the chain knows).
    fn team_lead_secret(&self, team: Id) -> anyhow::Result<[u8; 32]> {
        let me = self.teams.identity.as_ref().ok_or_else(|| anyhow::anyhow!("no team identity"))?;
        let row = self.store.team(team)?.ok_or_else(|| anyhow::anyhow!("no such team"))?;
        let uuid = uuid::Uuid::parse_str(&row.uuid)?;
        let state = self.teams.chain.get(&team).ok_or_else(|| anyhow::anyhow!("the team contract hasn't been read yet; sync first"))?;
        let generation = crate::team::chain::my_generation(me, &uuid, state, crate::team::chain::ChainRole::Lead)
            .ok_or_else(|| anyhow::anyhow!("you aren't a lead in this team's contract"))?;
        crate::team::chain::secret_of(me, generation, &uuid).ok_or_else(|| anyhow::anyhow!("this device lacks that key generation"))
    }

    /// Propose on-chain and share the proposal's contents with the team.
    fn team_propose(&mut self, team: Id, doc: crate::team::governance::ProposalDoc, cx: &mut Context<Self>) {
        let secret = match self.team_lead_secret(team) {
            Ok(s) => s,
            Err(e) => return self.show_error(e, cx),
        };
        let proposal = match doc.proposal() {
            Ok(p) => p,
            Err(e) => return self.show_error(e, cx),
        };
        let body = doc.body();
        // The contents first: they're encrypted, and the chain call may take a minute.
        self.team_with_session(team, cx, move |s, _| s.append(&body, None).map(drop));
        self.team_chain_call(
            team,
            "Proposal",
            move |now, _| Ok(crate::team::program::Action::Propose { proposal, now, lead_secret: secret }),
            cx,
        );
    }

    fn team_approve(&mut self, team: Id, proposal: crate::team::contract::Proposal, cx: &mut Context<Self>) {
        let secret = match self.team_lead_secret(team) {
            Ok(s) => s,
            Err(e) => return self.show_error(e, cx),
        };
        self.team_chain_call(
            team,
            "Approval",
            move |now, _| Ok(crate::team::program::Action::Approve { proposal, now, lead_secret: secret }),
            cx,
        );
    }

    fn team_adopt(&mut self, team: Id, pending: crate::team::governance::Pending, cx: &mut Context<Self>) {
        use crate::team::contract::ProposalKind;
        let proposal = pending.proposal;
        let policy_bytes = pending.doc.new_policy().ok().flatten().map(|p| (p.to_bytes(), p.hash()));
        match proposal.kind {
            ProposalKind::RemoveInactive => {
                let finish = matches!(pending.stage, crate::team::governance::Stage::Notice { .. });
                self.team_chain_call(
                    team,
                    if finish { "Removing the inactive lead" } else { "Starting the notice period" },
                    move |now, _| {
                        Ok(if finish {
                            crate::team::program::Action::AdoptInactiveFinish { proposal }
                        } else {
                            crate::team::program::Action::AdoptInactiveStart { proposal, now }
                        })
                    },
                    cx,
                );
            }
            _ => {
                if let Some((bytes, hash)) = policy_bytes
                    && let Err(e) = self.store.set_team_policy(team, &bytes, &hash)
                {
                    return self.show_error(e, cx);
                }
                self.team_chain_call(team, "Adopting", move |_, _| Ok(crate::team::program::Action::Adopt { proposal }), cx);
            }
        }
    }

    /// On-chain member list: add (with the ids from their join request) or
    /// remove a member in the contract. Nothing for roster teams.
    fn team_chain_member(&mut self, team: Id, member: IdentityId, add: bool, cx: &mut Context<Self>) {
        let mut config = self.store.team_config(team).unwrap_or_default();
        let mode = config.get("membership").and_then(|m| m.as_str()).unwrap_or("roster").to_string();
        if mode != "chain" && mode != "anonymous" {
            return;
        }
        let secret = match self.team_lead_secret(team) {
            Ok(s) => s,
            Err(e) => return self.show_error(e, cx),
        };
        if mode == "anonymous" {
            let key = to_hex(&member);
            if add {
                let Some(leaf) = self.teams.join_chain_ids.get(&team).and_then(|m| m.get(&member)).and_then(|ids| crate::team::crypto::from_hex_n::<32>(&ids.id).ok()) else {
                    return self.show_message("Their join request has no anonymous leaf; ask them to join again.", cx);
                };
                config["anon_leaves"][key.as_str()] = serde_json::Value::from(to_hex(&leaf));
                let _ = self.store.set_team_config(team, &config);
                self.team_chain_call(team, "Adding the member's anonymous key", move |_, _| Ok(crate::team::program::Action::AddAnonMember { leaf, lead_secret: secret }), cx);
            } else if let Some(leaf) = config["anon_leaves"].get(key.as_str()).and_then(|v| v.as_str()).and_then(|h| crate::team::crypto::from_hex_n::<32>(h).ok()) {
                self.team_chain_call(
                    team,
                    "Removing the member's anonymous key",
                    move |_, st| {
                        let index = st.anon_slot(&leaf).ok_or_else(|| anyhow::anyhow!("that member isn't in the anonymous list"))?;
                        Ok(crate::team::program::Action::RemoveAnonMember { index, lead_secret: secret })
                    },
                    cx,
                );
            }
            return;
        }
        if add {
            let Some(ids) = self.teams.join_chain_ids.get(&team).and_then(|m| m.get(&member)).cloned() else {
                return self.show_message("Their join request has no member id for the contract; ask them to join again.", cx);
            };
            let (Ok(id), Ok(next)) = (crate::team::crypto::from_hex_n::<32>(&ids.id), crate::team::crypto::from_hex_n::<32>(&ids.next)) else {
                return self.show_message("Their member id is damaged.", cx);
            };
            self.team_chain_call(
                team,
                "Adding the member on Midnight",
                move |_, _| Ok(crate::team::program::Action::AddMember { id, next, identity: member, lead_secret: secret }),
                cx,
            );
        } else {
            let Some(id) = self.teams.chain.get(&team).and_then(|st| st.member_identity.iter().find(|(_, i)| **i == member).map(|(c, _)| *c)) else {
                return;
            };
            self.team_chain_call(
                team,
                "Removing the member on Midnight",
                move |_, _| Ok(crate::team::program::Action::RemoveMember { id, lead_secret: secret }),
                cx,
            );
        }
    }

    fn team_check_in(&mut self, team: Id, cx: &mut Context<Self>) {
        let secret = match self.team_lead_secret(team) {
            Ok(s) => s,
            Err(e) => return self.show_error(e, cx),
        };
        self.team_chain_call(team, "Check-in", move |now, _| Ok(crate::team::program::Action::CheckIn { now, lead_secret: secret }), cx);
    }

    fn team_submit_policy_change(&mut self, team: Id, cx: &mut Context<Self>) {
        let result = (|| -> anyhow::Result<crate::team::governance::ProposalDoc> {
            let state = self.teams.chain.get(&team).ok_or_else(|| anyhow::anyhow!("sync the team first"))?;
            let view = self.teams.views.get(&team).cloned().unwrap_or_default();
            let row = self.store.team(team)?.ok_or_else(|| anyhow::anyhow!("no such team"))?;
            let mut policy = crate::team::governance::active_policy(&view, state, row.policy.as_deref())
                .ok_or_else(|| anyhow::anyhow!("this device doesn't have the team's current policy"))?;
            let num = |e: &Entity<InputState>, cx: &Context<Self>| e.read(cx).value().trim().parse::<u32>().ok();
            if let Some(n) = num(&self.teams.inputs.inactive_days, cx) {
                policy.inactive_lead.inactive_days = n;
            }
            if let Some(n) = num(&self.teams.inputs.notice_days, cx) {
                policy.inactive_lead.notice_days = n;
            }
            if let Some(n) = num(&self.teams.inputs.retention_days, cx) {
                policy.retention.min_age_days = n;
            }
            policy.retention.prune_allowed = self.teams.draft_prune_allowed;
            policy.anchor.comment = self.teams.draft_anchor_comments;
            policy.validate()?;
            anyhow::ensure!(policy.hash() != state.policy, "nothing changed");
            let p = crate::team::contract::Proposal::set_policy(
                policy.hash(),
                state.payer,
                policy.inactive_secs(),
                policy.notice_secs(),
                crate::team::governance::nonce()?,
            );
            let mut doc = crate::team::governance::ProposalDoc::new(&p);
            doc.policy = Some(crate::team::crypto::to_b64(&policy.to_bytes()));
            Ok(doc)
        })();
        match result {
            Ok(doc) => {
                self.modal = Some(Modal::TeamSettings(team));
                self.team_propose(team, doc, cx);
            }
            Err(e) => self.show_error(e, cx),
        }
    }

    fn team_request_prune(&mut self, team: Id, cx: &mut Context<Self>) {
        let result = (|| -> anyhow::Result<crate::team::governance::ProposalDoc> {
            let state = self.teams.chain.get(&team).ok_or_else(|| anyhow::anyhow!("sync the team first"))?;
            let view = self.teams.views.get(&team).cloned().unwrap_or_default();
            let row = self.store.team(team)?.ok_or_else(|| anyhow::anyhow!("no such team"))?;
            let policy = crate::team::governance::active_policy(&view, state, row.policy.as_deref())
                .ok_or_else(|| anyhow::anyhow!("this device doesn't have the team's current policy"))?;
            anyhow::ensure!(policy.retention.prune_allowed, "the team's policy doesn't allow pruning");
            let before = (chrono::Utc::now() - chrono::Duration::days(i64::from(policy.retention.min_age_days))).format("%Y-%m-%d").to_string();
            let req = crate::team::governance::PruneRequest { team: row.uuid.clone(), before };
            let p = crate::team::contract::Proposal::prune(req.hash(), crate::team::governance::nonce()?);
            let mut doc = crate::team::governance::ProposalDoc::new(&p);
            doc.prune = Some(req);
            Ok(doc)
        })();
        match result {
            Ok(doc) => self.team_propose(team, doc, cx),
            Err(e) => self.show_error(e, cx),
        }
    }

    /// A member's offer to lead: their chain ids for this team, from the phrase.
    fn team_send_lead_offer(&mut self, team: Id, cx: &mut Context<Self>) {
        let Some(me) = self.teams.identity.clone() else { return };
        let phrase = self.teams.inputs.phrase.read(cx).value().trim().to_string();
        let result = (|| -> anyhow::Result<Body> {
            let root = crate::team::identity::IdentityRoot::from_phrase(&phrase)?;
            anyhow::ensure!(root.id() == me.id, "that recovery phrase belongs to another identity");
            let row = self.store.team(team)?.ok_or_else(|| anyhow::anyhow!("no such team"))?;
            let uuid = uuid::Uuid::parse_str(&row.uuid)?;
            let ids = crate::team::chain::ids_from_root(&root, me.key_log.current_generation(), &uuid, crate::team::chain::ChainRole::Lead);
            Ok(Body::LeadOffer { chain_id: to_hex(&ids.id), next: to_hex(&ids.next) })
        })();
        match result {
            Ok(body) => {
                self.modal = Some(Modal::TeamSettings(team));
                self.team_with_session(team, cx, move |s, _| s.append(&body, None).map(drop));
                self.show_message("Offer sent. A lead can now propose you as a co-lead; every lead must approve.", cx);
            }
            Err(e) => self.show_error(e, cx),
        }
    }

    fn team_propose_co_lead(&mut self, team: Id, member: IdentityId, chain_id: [u8; 32], next: [u8; 32], name: String, cx: &mut Context<Self>) {
        let nonce = match crate::team::governance::nonce() {
            Ok(n) => n,
            Err(e) => return self.show_error(e, cx),
        };
        let p = crate::team::contract::Proposal::add_lead(chain_id, next, member, nonce);
        let mut doc = crate::team::governance::ProposalDoc::new(&p);
        doc.name = Some(name);
        self.team_propose(team, doc, cx);
    }

    fn team_is_anonymous(&self, team: Id) -> bool {
        self.store.team_config(team).ok().and_then(|c| c.get("membership").and_then(|m| m.as_str()).map(|m| m == "anonymous")).unwrap_or(false)
    }

    /// Post anonymously: the update goes out unsigned, and its id is anchored
    /// with a zero-knowledge membership proof (paid by the team wallet).
    fn team_post_anonymous(&mut self, team: Id, body: Body, cx: &mut Context<Self>) {
        #[cfg(feature = "native")]
        {
            let Some(me) = self.teams.identity.clone() else { return };
            let result = (|| -> anyhow::Result<_> {
                let row = self.store.team(team)?.ok_or_else(|| anyhow::anyhow!("no such team"))?;
                let uuid = uuid::Uuid::parse_str(&row.uuid)?;
                let secret = crate::team::chain::anon_secret(&me, &uuid)?;
                let leaf = crate::team::contract::anon_leaf(&secret);
                let state = self.teams.chain.get(&team).ok_or_else(|| anyhow::anyhow!("sync the team first"))?;
                anyhow::ensure!(state.anon_slot(&leaf).is_some(), "you aren't in the team's anonymous list yet");
                // Today's next unused post number, below the daily limit.
                let day = (chrono::Utc::now().timestamp() as u64 / crate::team::contract::DAY_SECS) as u32;
                let mut config = self.store.team_config(team)?;
                let used = config["anon_used"].get(day.to_string()).and_then(|v| v.as_u64()).unwrap_or(0);
                anyhow::ensure!(used < u64::from(state.anon_limit), "you've used today's anonymous posts ({})", state.anon_limit);
                let k = used as u8;
                config["anon_used"] = serde_json::json!({ day.to_string(): used + 1 });
                self.store.set_team_config(team, &config)?;
                let ev = Session::open(&mut self.store, team, &me)?.append_anonymous(&body)?;
                Ok((ev.id(), day, k, secret, leaf))
            })();
            let (event_id, day, k, anon_secret, leaf) = match result {
                Ok(r) => r,
                Err(e) => return self.show_error(e, cx),
            };
            self.team_sync(team, cx);
            self.team_member_chain_call(
                team,
                "Anonymous post",
                move |_, st| {
                    let path = st.anon_path(&leaf)?;
                    Ok(crate::team::program::Action::AnchorAnon { event_id, day, k, anon_secret, path })
                },
                cx,
            );
        }
        #[cfg(not(feature = "native"))]
        {
            let _ = (team, body);
            self.show_message("This build of Metis can't post anonymously.", cx);
        }
    }

    // ----- menus ------------------------------------------------------------

    /// Project ⋮ menu entries.
    pub fn team_project_menu(&self, project: Id) -> Vec<MenuItem> {
        let team = self.store.team_of_project(project).ok().flatten();
        match team {
            Some(t) => {
                let id = t.id;
                let mut items = vec![MenuItem::entry("Team Settings…", move |this, _, cx| {
                    this.modal = Some(Modal::TeamSettings(id));
                    cx.notify();
                })
                .icon("users", None)];
                items.push(
                    MenuItem::entry("Sync Team Now", move |this, _, cx| this.team_sync(id, cx)).icon("refresh-cw", None),
                );
                items
            }
            None => vec![
                MenuItem::entry("Share with Team…", move |this, _, cx| {
                    this.modal = Some(Modal::TeamCreate(project));
                    cx.notify();
                })
                .icon("users", None)
                .disabled(self.teams.identity.is_none().then_some("Set up your team identity in Preferences → Accounts → Teams")),
            ],
        }
    }

    // ----- preferences ------------------------------------------------------

    pub fn prefs_teams(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let t = theme(cx).clone();
        let mut body = vec![];
        let busy = self.teams.busy;
        match (&self.teams.identity, self.store.team_identity().ok().flatten()) {
            (Some(me), Some((_, _, name))) => {
                let fingerprint = to_hex(&me.id)[..16].to_string();
                let generation = me.key_log.current_generation();
                let rotate_sub = format!(
                    "Key generation {generation}. Do this if this computer or its keys may be compromised; needs your recovery phrase."
                );
                let rows = vec![
                    pref_row("tm-name", "Name", Some("How your teams see you"), div().text_sm().child(name), cx).into_any_element(),
                    pref_row(
                        "tm-id",
                        "Identity",
                        Some("Give this to a lead to check it's really you"),
                        div().text_sm().font_family("monospace").child(fingerprint),
                        cx,
                    )
                    .into_any_element(),
                    pref_row(
                        "tm-rotate",
                        "Replace Key…",
                        Some(rotate_sub.as_str()),
                        icon("chevron-right", px(16.), t.text_muted),
                        cx,
                    )
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.modal = Some(Modal::TeamPhraseEntry);
                        cx.notify();
                    }))
                    .into_any_element(),
                    pref_row(
                        "tm-join",
                        "Join a Team…",
                        Some("Open an invite file a lead sent you"),
                        icon("chevron-right", px(16.), t.text_muted),
                        cx,
                    )
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| this.pick_file("Open team invite", Modal::TeamJoin, cx)))
                    .into_any_element(),
                ];
                body.push(group(Some("Your Team Identity"), rows, cx).into_any_element());

                let teams = self.store.teams().unwrap_or_default();
                let rows: Vec<AnyElement> = teams
                    .iter()
                    .map(|team| {
                        let id = team.id;
                        let status = if let Some(e) = self.teams.errors.get(&id) {
                            format!("Sync failed: {e}")
                        } else if let Some(v) = self.teams.views.get(&id) {
                            let role = v.people.get(&me.id).map(|p| p.role);
                            let role = match role {
                                Some(Role::Lead) => "Lead",
                                Some(Role::Member) => "Member",
                                Some(Role::Removed) => "Removed",
                                _ => "Waiting to be accepted",
                            };
                            let people = v.people.values().filter(|p| matches!(p.role, Role::Lead | Role::Member)).count();
                            format!(
                                "{role} · {people} {} · {} tasks",
                                if people == 1 { "person" } else { "people" },
                                v.tasks.values().filter(|t| !t.removed).count()
                            )
                        } else {
                            "Not synced yet".into()
                        };
                        pref_row(
                            SharedString::from(format!("tm-team-{id}")),
                            team.name.clone(),
                            Some(status.as_str()),
                            icon("chevron-right", px(16.), t.text_muted),
                            cx,
                        )
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.modal = Some(Modal::TeamSettings(id));
                            cx.notify();
                        }))
                        .into_any_element()
                    })
                    .collect();
                if !rows.is_empty() {
                    body.push(group(Some("Teams"), rows, cx).into_any_element());
                }
            }
            (_, stored) => {
                if let Some(err) = &self.teams.identity_error {
                    body.push(
                        div().px(px(4.)).text_sm().text_color(t.danger).child(err.clone()).into_any_element(),
                    );
                }
                let create = div()
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .p(px(12.))
                    .child(div().text_sm().child(
                        "Teams let you share a project with people you choose. Each member commits to tasks and posts updates; leads follow everything in an activity feed. Everything is signed and end-to-end encrypted.",
                    ))
                    .when(stored.is_none(), |d| {
                        d.child(Input::new(&self.teams.inputs.name)).child(
                            div().flex().justify_end().child(
                                Button::new("tm-create")
                                    .label(if busy { "Creating…" } else { "Create Team Identity" })
                                    .primary()
                                    .disabled(busy)
                                    .on_click(cx.listener(|this, _, _, cx| this.team_create_identity(cx))),
                            ),
                        )
                    })
                    .child(
                        div().flex().justify_end().child(
                            Button::new("tm-restore")
                                .label("Restore From Phrase…")
                                .ghost()
                                .small()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.modal = Some(Modal::TeamPhraseEntry);
                                    cx.notify();
                                })),
                        ),
                    );
                body.push(group(Some("Teams"), vec![create.into_any_element()], cx).into_any_element());
            }
        }
        body.push(
            div()
                .px(px(4.))
                .text_xs()
                .text_color(t.text_muted)
                .child(
                    "Your identity's keys stay in the OS keyring; its recovery phrase is the only way to replace them if this computer is compromised. Team updates travel through the shared folder or relay each team uses, signed and encrypted; nobody without the team key can read them.",
                )
                .into_any_element(),
        );
        body
    }

    // ----- dialogs ----------------------------------------------------------

    pub fn render_team_phrase(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let t = theme(cx).clone();
        let phrase = self.teams.phrase.clone().unwrap_or_default();
        let words: Vec<AnyElement> = phrase
            .split(' ')
            .enumerate()
            .map(|(i, w)| {
                div()
                    .flex()
                    .gap(px(6.))
                    .w(px(130.))
                    .text_sm()
                    .child(div().w(px(20.)).text_color(t.text_muted).child(format!("{}.", i + 1)))
                    .child(w.to_string())
                    .into_any_element()
            })
            .collect();
        let copy = phrase.clone();
        self.dialog_frame("team-phrase", 480., cx)
            .child(self.dialog_header("Team Recovery Phrase", "team-phrase-x", cx))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .px(px(16.))
                    .child(
                        div()
                            .flex()
                            .gap(px(8.))
                            .p(px(10.))
                            .rounded(px(8.))
                            .bg(t.danger.opacity(0.1))
                            .child(icon("triangle-alert", px(16.), t.danger))
                            .child(div().flex_1().text_xs().child(
                                "Write these words down now and keep them offline. Metis won't show them again. They are the only way to replace your key if this computer is stolen or compromised, and to use your identity on another computer.",
                            )),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(6.))
                            .p(px(12.))
                            .rounded(px(8.))
                            .border_1()
                            .border_color(t.border_variant)
                            .bg(t.background)
                            .children(words),
                    ),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.))
                    .p(px(16.))
                    .child(Button::new("team-phrase-copy").label("Copy").outline().on_click(cx.listener(
                        move |this, _, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()));
                            this.show_message("Recovery phrase copied. Clear your clipboard once you've stored it.", cx);
                        },
                    )))
                    .child(Button::new("team-phrase-done").label("I've Written It Down").primary().on_click(
                        cx.listener(|this, _, _, cx| {
                            this.teams.phrase = None;
                            this.modal = Some(Modal::Preferences(PrefPage::Teams));
                            cx.notify();
                        }),
                    )),
            )
            .into_any_element()
    }

    pub fn render_team_phrase_entry(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let t = theme(cx).clone();
        let rotating = self.teams.identity.is_some();
        let busy = self.teams.busy;
        self.dialog_frame("team-phrase-entry", 480., cx)
            .child(self.dialog_header(if rotating { "Replace Key" } else { "Restore Team Identity" }, "team-pe-x", cx))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .px(px(16.))
                    .child(div().text_sm().child(if rotating {
                        "Type your recovery phrase. Metis makes your next key from it and tells your teams; anything signed with the old key after your last update is refused, and leads move the team to a new key."
                    } else {
                        "Type your recovery phrase to use your team identity on this computer."
                    }))
                    .child(Input::new(&self.teams.inputs.phrase))
                    .child(div().text_xs().text_color(t.text_muted).child("Make sure nobody can see your screen.")),
            )
            .child(
                div().flex().justify_end().gap(px(8.)).p(px(16.)).child(
                    Button::new("team-pe-apply")
                        .label(if busy { "Working…" } else if rotating { "Replace Key" } else { "Restore" })
                        .primary()
                        .disabled(busy)
                        .on_click(cx.listener(|this, _, _, cx| this.team_apply_phrase(cx))),
                ),
            )
            .into_any_element()
    }

    pub fn render_team_create(&mut self, project: Id, cx: &mut Context<Self>) -> AnyElement {
        let t = theme(cx).clone();
        let on_chain = self.teams.on_chain;
        let name = self.store.project(project).map(|p| p.name.clone()).unwrap_or_default();
        self.dialog_frame("team-create", 520., cx)
            .child(self.dialog_header("Share with Team", "team-create-x", cx))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .px(px(16.))
                    .child(div().text_sm().child(format!(
                        "“{name}” becomes a team project. You'll be its lead: its tasks are shared with the people you accept, who can commit to them, post updates and comment."
                    )))
                    .child(div().text_sm().font_weight(FontWeight::BOLD).child("Where updates travel"))
                    .child(
                        div()
                            .flex()
                            .gap(px(8.))
                            .child(div().flex_1().child(Input::new(&self.teams.inputs.folder)))
                            .child(Button::new("team-folder-browse").label("Browse…").outline().on_click(cx.listener(
                                |_this, _, window, cx| {
                                    let receiver = cx.prompt_for_paths(gpui::PathPromptOptions {
                                        files: false,
                                        directories: true,
                                        multiple: false,
                                        prompt: Some("Shared folder".into()),
                                    });
                                    cx.spawn_in(window, async move |this, cx| {
                                        let Ok(Ok(Some(paths))) = receiver.await else { return };
                                        let Some(path) = paths.into_iter().next() else { return };
                                        let _ = this.update_in(cx, |this, window, cx| {
                                            this.teams.inputs.folder.update(cx, |i, cx| {
                                                i.set_value(path.display().to_string(), window, cx)
                                            });
                                        });
                                    })
                                    .detach();
                                },
                            ))),
                    )
                    .child(div().text_xs().text_color(t.text_muted).child(
                        "A shared folder (Syncthing, Nextcloud, Dropbox, a network share) needs no server: each person writes only their own files, all encrypted. A relay (metis relay, run by anyone on your team) delivers updates within seconds; it stores them encrypted and can't read them.",
                    ))
                    .child(
                        pref_row(
                            "team-onchain",
                            "Record on Midnight",
                            Some("The leads and the team's rules go in a team contract: changes need every lead's approval, and your team can check them. Costs a small DUST fee from your Notarize wallet. Only hashes are public."),
                            crate::ui::switch("team-onchain-switch", on_chain, cx),
                            cx,
                        )
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.teams.on_chain = !this.teams.on_chain;
                            cx.notify();
                        })),
                    )
                    .when(on_chain, |d| {
                        let chip = |id: &'static str, label: &'static str, mode: &'static str, cx: &mut Context<Self>| {
                            let on = self.teams.draft_membership == mode;
                            div()
                                .id(id)
                                .px(px(10.))
                                .py(px(4.))
                                .rounded(px(12.))
                                .text_xs()
                                .cursor_pointer()
                                .border_1()
                                .border_color(if on { t.accent } else { t.border_variant })
                                .when(on, |d| d.bg(t.accent.opacity(0.12)))
                                .child(label)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.teams.draft_membership = mode;
                                    cx.notify();
                                }))
                        };
                        d.child(div().text_sm().font_weight(FontWeight::BOLD).child("Who is a member"))
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .gap(px(6.))
                                    .child(chip("tm-mode-roster", "Signed by a lead", "roster", cx))
                                    .child(chip("tm-mode-chain", "On-chain list", "chain", cx))
                                    .child(chip("tm-mode-anon", "Anonymous (advanced)", "anonymous", cx)),
                            )
                            .child(div().text_xs().text_color(t.text_muted).child(match self.teams.draft_membership {
                                "chain" => "Members are listed in the team contract: who joined and left is public (as ids, never names) and can't be quietly changed. Each member gives their recovery phrase once when joining.",
                                "anonymous" => "Advanced. Members can also post anonymously: each anonymous post is anchored with a zero-knowledge proof that a member wrote it, not which one, with a daily limit per member. The team wallet pays those fees, so no wallet links posts. A relay still sees IP addresses; use Tor for anonymity against the relay operator.",
                                _ => "A lead signs each member in. Only the leads are on-chain; the member list stays inside the team.",
                            }))
                        .child(div().text_xs().child(
                            "Your recovery phrase, once: Metis records a commitment to your next key, so only you can ever replace your key on-chain.",
                        ))
                        .child(Input::new(&self.teams.inputs.phrase))
                        .when(self.notarize.notary.is_none(), |d| {
                            d.child(div().text_xs().text_color(t.danger).child(
                                "Notarize is off: turn it on in Preferences → Accounts → Midnight first.",
                            ))
                        })
                    }),
            )
            .child(
                div().flex().justify_end().gap(px(8.)).p(px(16.)).child(
                    Button::new("team-create-go")
                        .label("Share")
                        .primary()
                        .on_click(cx.listener(move |this, _, _, cx| this.team_create(project, cx))),
                ),
            )
            .into_any_element()
    }

    pub fn render_team_join(&mut self, path: PathBuf, cx: &mut Context<Self>) -> AnyElement {
        let t = theme(cx).clone();
        let invite = std::fs::read(&path)
            .map_err(anyhow::Error::from)
            .and_then(|b| Invite::from_json(&serde_json::from_slice(&b)?));
        let content = match &invite {
            Ok(i) => div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(div().text_sm().child(format!("You're invited to “{}”.", i.name)))
                .child(div().text_xs().text_color(t.text_muted).child(
                    "Joining sends the team's leads a request with your name and identity. You'll see the team's tasks once a lead accepts you.",
                )),
            Err(e) => div().text_sm().text_color(t.danger).child(format!("This isn't a team invite: {e}")),
        };
        let ok = invite.is_ok() && self.teams.identity.is_some();
        let chain_mode = invite.as_ref().is_ok_and(|i| i.membership == "chain");
        let p = path.clone();
        self.dialog_frame("team-join", 480., cx)
            .child(self.dialog_header("Join Team", "team-join-x", cx))
            .child(div().px(px(16.)).child(content))
            .when(chain_mode, |d| {
                d.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .px(px(16.))
                        .pt(px(10.))
                        .child(div().text_xs().child(
                            "This team lists its members on Midnight. Your recovery phrase, once: Metis computes your member id for this team and a commitment to your next key.",
                        ))
                        .child(Input::new(&self.teams.inputs.phrase)),
                )
            })
            .when(self.teams.identity.is_none(), |d| {
                d.child(div().px(px(16.)).pt(px(8.)).text_xs().text_color(t.danger).child(
                    "Set up your team identity first (Preferences → Accounts → Teams).",
                ))
            })
            .child(
                div().flex().justify_end().gap(px(8.)).p(px(16.)).child(
                    Button::new("team-join-go")
                        .label("Ask to Join")
                        .primary()
                        .disabled(!ok)
                        .on_click(cx.listener(move |this, _, _, cx| this.team_join(p.clone(), cx))),
                ),
            )
            .into_any_element()
    }

    pub fn render_team_settings(&mut self, team: Id, cx: &mut Context<Self>) -> AnyElement {
        let t = theme(cx).clone();
        let Some(row) = self.store.team(team).ok().flatten() else {
            return self.dialog_frame("team-settings", 520., cx).child("No such team").into_any_element();
        };
        let me = self.teams.identity.as_ref().map(|i| i.id);
        let view = self.teams.views.get(&team).cloned().unwrap_or_default();
        let lead = me.is_some_and(|m| view.is_lead(&m)) || (view.people.is_empty() && row.role == "lead");
        let mut sections: Vec<AnyElement> = vec![];

        // Join requests (leads).
        let requests = self.teams.join_requests.get(&team).cloned().unwrap_or_default();
        if lead && !requests.is_empty() {
            let rows: Vec<AnyElement> = requests
                .into_iter()
                .map(|(id, name)| {
                    let n2 = name.clone();
                    div()
                        .id(SharedString::from(format!("tm-req-{}", to_hex(&id))))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .px(px(12.))
                        .py(px(8.))
                        .child(icon("user-plus", px(16.), t.text))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(div().text_sm().child(if name.is_empty() { "Someone".into() } else { name.clone() }))
                                .child(div().text_xs().text_color(t.text_muted).font_family("monospace").child(to_hex(&id)[..16].to_string())),
                        )
                        .child(
                            Button::new(SharedString::from(format!("tm-accept-{}", to_hex(&id))))
                                .label("Accept")
                                .small()
                                .primary()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let n = n2.clone();
                                    this.team_with_session(team, cx, move |s, f| s.accept(f, &id, &n));
                                    this.team_chain_member(team, id, true, cx);
                                })),
                        )
                        .into_any_element()
                })
                .collect();
            sections.push(group(Some("Asking to Join"), rows, cx).into_any_element());
        }

        // People.
        let rows: Vec<AnyElement> = view
            .people
            .values()
            .filter(|p| matches!(p.role, Role::Lead | Role::Member))
            .map(|p| {
                let id = p.id;
                let role = if p.role == Role::Lead { "Lead" } else { "Member" };
                let doing = view.tasks_of(&id).count();
                let removable = lead && p.role == Role::Member;
                div()
                    .id(SharedString::from(format!("tm-person-{}", to_hex(&id))))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(12.))
                    .py(px(8.))
                    .child(icon(if p.role == Role::Lead { "crown" } else { "user" }, px(16.), t.text))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(div().text_sm().child(format!(
                                "{}{}",
                                view.name_of(&id),
                                if Some(id) == me { " (you)" } else { "" }
                            )))
                            .child(div().text_xs().text_color(t.text_muted).child(format!(
                                "{role} · {doing} task{} · key {}",
                                if doing == 1 { "" } else { "s" },
                                p.current().map_or(0, |e| e.generation)
                            ))),
                    )
                    .when(removable, |d| {
                        d.child(
                            Button::new(SharedString::from(format!("tm-remove-{}", to_hex(&id))))
                                .label("Remove")
                                .small()
                                .ghost()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.team_with_session(team, cx, move |s, f| s.remove(f, &id, None));
                                    this.team_chain_member(team, id, false, cx);
                                })),
                        )
                    })
                    .into_any_element()
            })
            .collect();
        if !rows.is_empty() {
            sections.push(group(Some("People"), rows, cx).into_any_element());
        }
        if let Some(section) = self.team_chain_section(team, &view, lead, cx) {
            sections.push(section);
        }
        if let Some(e) = self.teams.errors.get(&team) {
            sections.push(div().px(px(4.)).text_xs().text_color(t.danger).child(e.clone()).into_any_element());
        }
        let config = self.store.team_config(team).unwrap_or_default();
        let carrier = config.get("carrier");
        let folder = carrier
            .and_then(|c| c.get("folder").or_else(|| c.get("relay")))
            .and_then(|f| f.as_str())
            .unwrap_or("")
            .to_string();
        sections.push(
            div()
                .px(px(4.))
                .text_xs()
                .text_color(t.text_muted)
                .child(format!(
                    "Updates travel through {}.{}",
                    if folder.is_empty() { "nothing yet".to_string() } else { folder },
                    match view.rejected {
                        0 => String::new(),
                        1 => " 1 update couldn't be verified and isn't shown.".to_string(),
                        n => format!(" {n} updates couldn't be verified and aren't shown."),
                    }
                ))
                .into_any_element(),
        );

        let mut buttons = div().flex().justify_end().gap(px(8.)).p(px(16.));
        if lead && row.contract_address.is_empty() && !config["pending_deploy"].is_null() {
            buttons = buttons.child(
                Button::new("tm-resume-deploy")
                    .label("Finish Recording on Midnight")
                    .outline()
                    .on_click(cx.listener(move |this, _, _, cx| this.team_resume_deploy(team, cx))),
            );
        }
        buttons = buttons.child(
            Button::new("tm-sync")
                .label("Sync Now")
                .ghost()
                .on_click(cx.listener(move |this, _, _, cx| this.team_sync(team, cx))),
        );
        if lead {
            buttons = buttons.child(
                Button::new("tm-invite")
                    .label("Save Invite…")
                    .primary()
                    .on_click(cx.listener(move |this, _, _, cx| this.team_save_invite(team, cx))),
            );
        }
        self.dialog_frame("team-settings", 520., cx)
            .max_h(px(640.))
            .child(self.dialog_header("Team Settings", "team-settings-x", cx))
            .child(
                div()
                    .id("team-settings-body")
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .px(px(16.))
                    .overflow_y_scroll()
                    .child(div().text_lg().font_weight(FontWeight::BOLD).child(row.name.clone()))
                    .children(sections),
            )
            .child(buttons)
            .into_any_element()
    }

    /// Team Settings' "On Midnight" part: contract, policy, leads, proposals.
    fn team_chain_section(&self, team: Id, view: &TeamView, lead: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        use crate::team::governance::{self, Stage};
        let row = self.store.team(team).ok().flatten()?;
        if row.contract_address.is_empty() {
            return None;
        }
        let t = theme(cx).clone();
        let busy = self.teams.chain_busy.contains(&team);
        let Some(state) = self.teams.chain.get(&team).cloned() else {
            return Some(
                div()
                    .px(px(4.))
                    .text_xs()
                    .text_color(t.text_muted)
                    .child(format!("On Midnight ({}): contract {}…, not read yet.", row.network, &row.contract_address[..12]))
                    .into_any_element(),
            );
        };
        let policy = governance::active_policy(view, &state, row.policy.as_deref());
        let mut rows: Vec<AnyElement> = vec![];
        rows.push(
            pref_row(
                "tm-chain",
                "Team contract",
                Some(
                    format!(
                        "{} · {}… · {}",
                        row.network,
                        &row.contract_address[..12],
                        match &policy {
                            Some(_) => "policy matches the chain",
                            None => "this device doesn't have the policy the chain names",
                        }
                    )
                    .as_str(),
                ),
                div(),
                cx,
            )
            .into_any_element(),
        );
        for id in state.current_leads() {
            let identity = state.lead_identity.get(id).copied().unwrap_or_default();
            let seen = state.last_seen.get(id).copied().unwrap_or(0);
            let seen = if seen == 0 {
                "not seen on-chain yet".to_string()
            } else {
                chrono::DateTime::from_timestamp(seen as i64, 0)
                    .map(|d| format!("last seen {}", d.with_timezone(&chrono::Local).format("%-d %b %Y")))
                    .unwrap_or_default()
            };
            rows.push(
                pref_row(
                    SharedString::from(format!("tm-lead-{}", to_hex(id))),
                    format!("Lead · {}", view.name_of(&identity)),
                    Some(seen.as_str()),
                    div(),
                    cx,
                )
                .into_any_element(),
            );
        }

        // Proposals.
        for p in governance::proposals(view, &state).into_iter().filter(|p| p.stage != Stage::Adopted).take(10) {
            let what = match p.proposal.kind {
                crate::team::contract::ProposalKind::SetPolicy => {
                    let diff = match (&policy, p.doc.new_policy().ok().flatten()) {
                        (Some(old), Some(new)) => old.diff(&new).join("; "),
                        _ => "a new policy".into(),
                    };
                    format!("Change the rules: {diff}")
                }
                crate::team::contract::ProposalKind::AddLead => format!("Add {} as a lead", p.doc.name.clone().unwrap_or_else(|| "someone".into())),
                crate::team::contract::ProposalKind::RemoveLead => "Remove a lead".into(),
                crate::team::contract::ProposalKind::Prune => format!(
                    "Prune updates from before {}",
                    p.doc.prune.as_ref().map(|r| r.before.clone()).unwrap_or_default()
                ),
                crate::team::contract::ProposalKind::RemoveInactive => "Remove an inactive lead (after a notice period)".into(),
            };
            let stage = match &p.stage {
                Stage::Open { approved, missing } => format!("{approved} approved, waiting for {}", missing.len()),
                Stage::Ready => "every lead approved".into(),
                Stage::Notice { deadline } => format!(
                    "notice period until {}",
                    chrono::DateTime::from_timestamp(*deadline as i64, 0).map(|d| d.format("%-d %b %Y").to_string()).unwrap_or_default()
                ),
                Stage::NotOnChain => "not on the chain yet".into(),
                Stage::Adopted => "adopted".into(),
            };
            let my_secret = self.team_lead_secret(team).ok();
            let i_approved = my_secret.is_some_and(|s| {
                state.approvals.get(&p.proposal.hash()).is_some_and(|a| a.contains(&crate::team::contract::lead_id(&s)))
            });
            let key = to_hex(&p.event);
            let proposal = p.proposal;
            let pending = p.clone();
            rows.push(
                div()
                    .id(SharedString::from(format!("tm-prop-{key}")))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(12.))
                    .py(px(8.))
                    .child(icon("activity", px(16.), t.text))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(div().text_sm().whitespace_normal().child(what))
                            .child(div().text_xs().text_color(t.text_muted).child(format!(
                                "{} · proposed by {}",
                                stage,
                                p.by.map(|b| view.name_of(&b)).unwrap_or_default()
                            ))),
                    )
                    .when(lead && !i_approved && matches!(p.stage, Stage::Open { .. }), |d| {
                        d.child(
                            Button::new(SharedString::from(format!("tm-approve-{key}")))
                                .label("Approve")
                                .small()
                                .primary()
                                .disabled(busy)
                                .on_click(cx.listener(move |this, _, _, cx| this.team_approve(team, proposal, cx))),
                        )
                    })
                    .when(matches!(p.stage, Stage::Ready | Stage::Notice { .. }), |d| {
                        d.child(
                            Button::new(SharedString::from(format!("tm-adopt-{key}")))
                                .label(if matches!(p.stage, Stage::Notice { .. }) { "Finish" } else { "Adopt" })
                                .small()
                                .primary()
                                .disabled(busy)
                                .on_click(cx.listener(move |this, _, _, cx| this.team_adopt(team, pending.clone(), cx))),
                        )
                    })
                    .into_any_element(),
            );
        }

        // Lead offers (for leads to act on).
        if lead {
            for (id, body) in &view.bodies {
                let Body::LeadOffer { chain_id, next } = body else { continue };
                let Some(f) = view.feed.iter().find(|f| f.id == *id) else { continue };
                let Some(author) = f.author else { continue };
                let (Ok(cid), Ok(nx)) = (crate::team::crypto::from_hex_n::<32>(chain_id), crate::team::crypto::from_hex_n::<32>(next)) else {
                    continue;
                };
                if state.is_lead(&cid) || view.is_lead(&author) {
                    continue;
                }
                let name = view.name_of(&author);
                let key = to_hex(id);
                rows.push(
                    div()
                        .id(SharedString::from(format!("tm-offer-{key}")))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .px(px(12.))
                        .py(px(8.))
                        .child(icon("crown", px(16.), t.text))
                        .child(div().flex_1().text_sm().child(format!("{name} offers to lead")))
                        .child(
                            Button::new(SharedString::from(format!("tm-colead-{key}")))
                                .label("Propose as Lead")
                                .small()
                                .outline()
                                .disabled(busy)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.team_propose_co_lead(team, author, cid, nx, name.clone(), cx)
                                })),
                        )
                        .into_any_element(),
                );
            }
        }

        let mut actions = div().flex().flex_wrap().gap(px(6.)).px(px(12.)).py(px(8.));
        if lead {
            actions = actions
                .child(Button::new("tm-propose").label("Propose Change…").small().outline().disabled(busy).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.modal = Some(Modal::TeamPropose(team));
                        cx.notify();
                    },
                )))
                .child(Button::new("tm-checkin").label("Check In").small().ghost().disabled(busy).on_click(cx.listener(
                    move |this, _, _, cx| this.team_check_in(team, cx),
                )))
                .when(policy.as_ref().is_some_and(|p| p.retention.prune_allowed), |d| {
                    d.child(Button::new("tm-prune").label("Request Prune").small().ghost().disabled(busy).on_click(cx.listener(
                        move |this, _, _, cx| this.team_request_prune(team, cx),
                    )))
                });
        } else {
            actions = actions.child(Button::new("tm-offer").label("Offer to Lead…").small().ghost().on_click(cx.listener(
                move |this, _, _, cx| {
                    this.modal = Some(Modal::TeamLeadOffer(team));
                    cx.notify();
                },
            )));
        }
        rows.push(actions.into_any_element());
        Some(group(Some("On Midnight"), rows, cx).into_any_element())
    }

    pub fn render_team_propose(&mut self, team: Id, cx: &mut Context<Self>) -> AnyElement {
        let t = theme(cx).clone();
        let prune = self.teams.draft_prune_allowed;
        let comments = self.teams.draft_anchor_comments;
        let field = |label: &'static str, input: &Entity<InputState>| {
            div().flex().flex_col().gap(px(4.)).child(div().text_xs().text_color(t.text_muted).child(label)).child(Input::new(input))
        };
        self.dialog_frame("team-propose", 520., cx)
            .child(self.dialog_header("Propose a Change", "team-propose-x", cx))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .px(px(16.))
                    .child(div().text_sm().child(
                        "Every lead must approve on Midnight before a change takes effect. Members see the proposal and each approval. Leave a field empty to keep it.",
                    ))
                    .child(field("A lead counts as inactive after (days)", &self.teams.inputs.inactive_days))
                    .child(field("Notice period before removing an inactive lead (days)", &self.teams.inputs.notice_days))
                    .child(field("Updates may be pruned after (days)", &self.teams.inputs.retention_days))
                    .child(
                        pref_row("tp-prune", "Allow pruning", Some("Old updates can be deleted from the folder or relay once every lead agrees"), crate::ui::switch("tp-prune-s", prune, cx), cx)
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.teams.draft_prune_allowed = !this.teams.draft_prune_allowed;
                                cx.notify();
                            })),
                    )
                    .child(
                        pref_row("tp-comments", "Anchor comments on Midnight", Some("Each comment's id goes into the next batch: a block time for every comment, a little more in fees"), crate::ui::switch("tp-comments-s", comments, cx), cx)
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.teams.draft_anchor_comments = !this.teams.draft_anchor_comments;
                                cx.notify();
                            })),
                    ),
            )
            .child(
                div().flex().justify_end().gap(px(8.)).p(px(16.)).child(
                    Button::new("team-propose-go")
                        .label("Propose")
                        .primary()
                        .on_click(cx.listener(move |this, _, _, cx| this.team_submit_policy_change(team, cx))),
                ),
            )
            .into_any_element()
    }

    pub fn render_team_lead_offer(&mut self, team: Id, cx: &mut Context<Self>) -> AnyElement {
        self.dialog_frame("team-lead-offer", 480., cx)
            .child(self.dialog_header("Offer to Lead", "team-offer-x", cx))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .px(px(16.))
                    .child(div().text_sm().child(
                        "Your recovery phrase, once: Metis computes your lead id for this team and a commitment to your next key, and sends them to the leads. Every lead must approve you on Midnight.",
                    ))
                    .child(Input::new(&self.teams.inputs.phrase)),
            )
            .child(
                div().flex().justify_end().gap(px(8.)).p(px(16.)).child(
                    Button::new("team-offer-go")
                        .label("Send Offer")
                        .primary()
                        .on_click(cx.listener(move |this, _, _, cx| this.team_send_lead_offer(team, cx))),
                ),
            )
            .into_any_element()
    }

    // ----- task details -----------------------------------------------------

    /// The details panel's team section for a published team task.
    pub fn team_detail_section(&self, item: Id, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (team, uuid) = self.team_task_of(item)?;
        let t = theme(cx).clone();
        let me = self.teams.identity.as_ref()?.id;
        let view = self.teams.views.get(&team)?.clone();
        let task = view.tasks.get(&uuid)?.clone();
        let lead = view.is_lead(&me);
        let mine = task.committed == Some(me);

        let holder = match task.committed {
            Some(h) if h == me => "You're doing this".to_string(),
            Some(h) => format!("{} is doing this", view.name_of(&h)),
            None => "Nobody has taken this yet".to_string(),
        };
        let status = task.status.map(status_label).unwrap_or("No status");
        let u1 = uuid.clone();
        let u2 = uuid.clone();
        let header = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(icon("users", px(16.), t.text))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().text_sm().child(holder))
                    .child(div().text_xs().text_color(t.text_muted).child(match &task.status_reason {
                        Some(r) => format!("{status}: {r}"),
                        None => status.to_string(),
                    })),
            )
            .when(task.committed.is_none(), |d| {
                d.child(
                    Button::new("team-take")
                        .label("I'll Do This")
                        .small()
                        .primary()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let u = u1.clone();
                            this.team_with_session(team, cx, move |s, _| s.commit(&u));
                        })),
                )
            })
            .when(mine, |d| {
                d.child(
                    Button::new("team-release")
                        .label("Release")
                        .small()
                        .ghost()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let u = u2.clone();
                            this.team_with_session(team, cx, move |s, _| s.release(&u));
                        })),
                )
            })
            .when(mine || lead, |d| {
                let u = uuid.clone();
                d.child(
                    div()
                        .relative()
                        .child(self.track_anchor("team-status"))
                        .child(Button::new("team-status").label("Status").small().outline().on_click(cx.listener(
                            move |this, _, window, cx| {
                                let items = [TaskStatus::InProgress, TaskStatus::Blocked, TaskStatus::Done, TaskStatus::Reopened]
                                    .into_iter()
                                    .map(|st| {
                                        let u = u.clone();
                                        MenuItem::entry(status_label(st), move |this, _, cx| {
                                            let u = u.clone();
                                            this.team_with_session(team, cx, move |s, _| s.set_status(&u, st, None));
                                        })
                                    })
                                    .collect();
                                this.open_menu_below("team-status", true, items, window, cx);
                            },
                        ))),
                )
            });

        let anchored = self.team_anchored(team);
        let entries: Vec<AnyElement> = task
            .thread
            .iter()
            .filter(|id| !view.replaced.contains_key(*id))
            .filter_map(|id| {
                let body = view.bodies.get(id)?;
                let f = view.feed.iter().find(|f| f.id == *id)?;
                let who = f.author.map(|a| view.name_of(&a)).unwrap_or_else(|| "Anonymous member".into());
                let text = match body {
                    Body::Comment { text, .. } => text.clone(),
                    Body::TaskStatusChange { status, reason, .. } => match reason {
                        Some(r) => format!("set status to {}: {r}", status_label(*status)),
                        None => format!("set status to {}", status_label(*status)),
                    },
                    Body::TaskCommit { .. } if f.applied => "took this task".into(),
                    Body::TaskCommit { .. } => "wanted to take this task (already taken)".into(),
                    Body::TaskRelease { .. } => "released this task".into(),
                    Body::Attachment { name, size, .. } => format!("attached {name} ({})", human_size(*size)),
                    Body::Notarized { .. } => "notarized the result".into(),
                    _ => return None,
                };
                let comment = matches!(body, Body::Comment { .. });
                let save = match body {
                    Body::Attachment { blob, sha256, name, .. } => Some((blob.clone(), sha256.clone(), name.clone())),
                    _ => None,
                };
                let entry_id = to_hex(id);
                Some(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .py(px(6.))
                        .child(
                            div()
                                .flex()
                                .gap(px(6.))
                                .text_xs()
                                .child(div().font_weight(FontWeight::BOLD).child(who))
                                .child(div().text_color(t.text_muted).child(short_time(&f.time)))
                                .when_some(anchored.get(id), |d, _| d.child(div().text_color(t.text_muted).child("· anchored on Midnight")))
                                .when(!f.applied, |d| d.child(div().text_color(t.text_muted).child("· not applied"))),
                        )
                        .child(
                            div()
                                .text_sm()
                                .whitespace_normal()
                                .when(!comment, |d| d.text_color(t.text_muted))
                                .child(text),
                        )
                        .when_some(save, |d, (blob, sha, name)| {
                            d.child(
                                div().child(
                                    Button::new(SharedString::from(format!("team-save-{entry_id}")))
                                        .label("Save…")
                                        .small()
                                        .ghost()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.team_save_attachment(team, blob.clone(), sha.clone(), name.clone(), cx)
                                        })),
                                ),
                            )
                        })
                        .into_any_element(),
                )
            })
            .collect();

        let anonymous_team = self.team_is_anonymous(team);
        let anon_on = self.teams.post_anonymously;
        let composer = div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(Input::new(&self.teams.inputs.comment))
            .when(anonymous_team, |d| {
                d.child(
                    div()
                        .id("team-anon-toggle")
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .cursor_pointer()
                        .child(crate::ui::checkbox(anon_on, cx))
                        .child(div().text_xs().child("Post anonymously (a member wrote it, not which one)"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.teams.post_anonymously = !this.teams.post_anonymously;
                            cx.notify();
                        })),
                )
            })
            .child(
                div().flex().justify_end().gap(px(6.)).child(
                    Button::new("team-attach")
                        .label("Attach File…")
                        .small()
                        .ghost()
                        .on_click(cx.listener(move |this, _, _, cx| this.team_attach(item, cx))),
                ).child(
                    Button::new("team-comment-send")
                        .label("Comment")
                        .small()
                        .primary()
                        .on_click(cx.listener(move |this, _, window, cx| this.team_comment(item, window, cx))),
                ),
            );
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .p(px(12.))
                .rounded(px(10.))
                .bg(t.elevated)
                .border_1()
                .border_color(t.border_variant)
                .child(header)
                .children(entries)
                .child(composer)
                .into_any_element(),
        )
    }

    /// Compact team stats for a task card / inspector tabs:
    /// `(comment_count, encrypted_attachment_count, anchored_event_count)`.
    pub fn team_task_counts(&self, item: Id) -> (usize, usize, usize) {
        let Some((team, uuid)) = self.team_task_of(item) else {
            return (0, 0, 0);
        };
        let Some(view) = self.teams.views.get(&team) else {
            return (0, 0, 0);
        };
        let Some(task) = view.tasks.get(&uuid) else {
            return (0, 0, 0);
        };
        let anchored = self.team_anchored(team);
        let mut comments = 0usize;
        let mut attachments = 0usize;
        let mut anchored_n = 0usize;
        for id in &task.thread {
            if view.replaced.contains_key(id) {
                continue;
            }
            if anchored.contains_key(id) {
                anchored_n += 1;
            }
            match view.bodies.get(id) {
                Some(Body::Comment { .. }) => comments += 1,
                Some(Body::Attachment { .. }) => attachments += 1,
                _ => {}
            }
        }
        (comments, attachments, anchored_n)
    }

    /// Encrypted team attachments for the Attachments tab in `src/detail.rs`.
    pub fn team_attachments_of(&self, item: Id) -> Vec<(Id, String, String, String, u64)> {
        let Some((team, uuid)) = self.team_task_of(item) else {
            return Vec::new();
        };
        let Some(view) = self.teams.views.get(&team) else {
            return Vec::new();
        };
        let Some(task) = view.tasks.get(&uuid) else {
            return Vec::new();
        };
        task.thread
            .iter()
            .filter(|id| !view.replaced.contains_key(*id))
            .filter_map(|id| match view.bodies.get(id) {
                Some(Body::Attachment {
                    blob,
                    sha256,
                    name,
                    size,
                    ..
                }) => Some((team, blob.clone(), sha256.clone(), name.clone(), *size)),
                _ => None,
            })
            .collect()
    }

    /// Compact summary of a team project for the Two-State Right Inspector and
    /// two-weight header micro-bar.
    pub fn team_project_overview(&self, project: Id) -> Option<TeamProjectOverview> {
        let row = self.store.team_of_project(project).ok().flatten()?;
        let view = self.teams.views.get(&row.id);
        let leads = view
            .map(|v| v.people.values().filter(|p| p.role == Role::Lead).count())
            .unwrap_or(1);
        let members = view.map(|v| v.people.len()).unwrap_or(1);
        let join_requests = self
            .teams
            .join_requests
            .get(&row.id)
            .map(Vec::len)
            .unwrap_or(0);
        let chain = self.teams.chain.get(&row.id);
        let pending_proposals = chain
            .map(|c| {
                c.approvals
                    .keys()
                    .filter(|h| !c.adopted.contains(*h))
                    .count()
            })
            .unwrap_or(0);
        let epoch = chain.map(|c| c.epoch + 1).unwrap_or(1);
        let anchored_count = self.team_anchored(row.id).len();
        let unanchored_count = view
            .map(|v| {
                v.feed
                    .iter()
                    .filter(|f| f.kind != "anchor.receipts")
                    .count()
                    .saturating_sub(anchored_count)
            })
            .unwrap_or(0);
        let on_chain = !row.contract_address.is_empty();
        let anonymous = self.team_is_anonymous(row.id);
        let mut blocked_items: Vec<(Id, String, Option<String>)> = Vec::new();
        if let Some(v) = view {
            for (uuid, t) in &v.tasks {
                if !t.removed
                    && t.status == Some(TaskStatus::Blocked)
                    && let Ok(Some(item_id)) = self.store.item_by_team_uuid(uuid)
                {
                    blocked_items.push((item_id, t.def.title.clone(), t.status_reason.clone()));
                }
            }
        }
        Some(TeamProjectOverview {
            team_id: row.id,
            team_name: row.name,
            leads,
            members,
            join_requests,
            pending_proposals,
            epoch,
            on_chain,
            anonymous,
            anchored_count,
            unanchored_count,
            blocked_items,
            sync_error: self.teams.errors.get(&row.id).cloned(),
        })
    }

    /// Active member initials for the sidebar presence strip (`Flowline`).
    pub fn team_sidebar_members(&self) -> Vec<(String, String, bool)> {
        let me = self.teams.identity.as_ref().map(|i| i.id);
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        // Prioritize members from the currently viewed team project if any.
        let mut team_ids: Vec<Id> = Vec::new();
        if let View::Project(pid) = self.view
            && let Ok(Some(row)) = self.store.team_of_project(pid)
        {
            team_ids.push(row.id);
        }
        if let Ok(all) = self.store.teams() {
            for t in all {
                if !team_ids.contains(&t.id) {
                    team_ids.push(t.id);
                }
            }
        }
        for tid in team_ids {
            if let Some(view) = self.teams.views.get(&tid) {
                for id in view.people.keys() {
                    if !seen.insert(*id) {
                        continue;
                    }
                    let name = view.name_of(id);
                    let initials = initials_of(&name);
                    out.push((initials, name, Some(*id) == me));
                }
            }
        }
        out
    }

    pub fn team_save_attachment_from_detail(
        &mut self,
        team: Id,
        blob: String,
        sha: String,
        name: String,
        cx: &mut Context<Self>,
    ) {
        self.team_save_attachment(team, blob, sha, name, cx);
    }

    /// A small pill on list rows and board cards: who's doing a team task,
    /// and its status (blocked in red).
    pub fn team_chip(&self, item: Id, cx: &gpui::App) -> Option<AnyElement> {
        let (team, uuid) = self.team_task_of(item)?;
        let view = self.teams.views.get(&team)?;
        let task = view.tasks.get(&uuid)?;
        let t = theme(cx);
        let me = self.teams.identity.as_ref().map(|i| i.id);
        let who = task.committed.map(|h| {
            if Some(h) == me {
                "You".to_string()
            } else {
                view.name_of(&h).split_whitespace().next().unwrap_or("").to_string()
            }
        });
        let status = task.status.filter(|s| *s != TaskStatus::Done);
        if who.is_none() && status.is_none() {
            return None;
        }
        let color = if status == Some(TaskStatus::Blocked) { t.danger } else { t.accent };
        let text = match (who, status) {
            (Some(w), Some(s)) => format!("{w} · {}", status_label(s)),
            (Some(w), None) => w,
            (None, Some(s)) => status_label(s).to_string(),
            (None, None) => return None,
        };
        Some(
            div()
                .flex()
                .flex_shrink_0()
                .items_center()
                .gap(px(3.))
                .px(px(6.))
                .rounded(px(8.))
                .bg(color.opacity(0.14))
                .text_xs()
                .text_color(color)
                .child(icon(if status == Some(TaskStatus::Blocked) { "triangle-alert" } else { "user" }, px(11.), color))
                .child(text)
                .into_any_element(),
        )
    }

    // ----- Activity view ------------------------------------------------------

    pub fn has_teams(&self) -> bool {
        self.store.teams().is_ok_and(|t| !t.is_empty())
    }

    pub fn render_activity_body(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let t = theme(cx).clone();
        let teams = self.store.teams().unwrap_or_default();
        let mut rows: Vec<AnyElement> = vec![];

        // Filter chips.
        let filter = self.teams.activity_team;
        let mut chips = div().flex().flex_wrap().gap(px(6.)).pb(px(8.));
        let chip = |id: SharedString, label: String, on: bool| {
            div()
                .id(id)
                .px(px(10.))
                .py(px(3.))
                .rounded(px(12.))
                .text_xs()
                .cursor_pointer()
                .border_1()
                .border_color(if on { t.accent } else { t.border_variant })
                .when(on, |d| d.bg(t.accent.opacity(0.12)))
                .child(label)
        };
        chips = chips.child(chip("act-all".into(), "All teams".into(), filter.is_none()).on_click(cx.listener(|this, _, _, cx| {
            this.teams.activity_team = None;
            cx.notify();
        })));
        for team in &teams {
            let id = team.id;
            chips = chips.child(
                chip(SharedString::from(format!("act-team-{id}")), team.name.clone(), filter == Some(id)).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.teams.activity_team = Some(id);
                        cx.notify();
                    },
                )),
            );
        }
        rows.push(chips.into_any_element());

        // Join requests first.
        for team in &teams {
            if filter.is_some_and(|f| f != team.id) {
                continue;
            }
            for (_, name) in self.teams.join_requests.get(&team.id).cloned().unwrap_or_default() {
                let id = team.id;
                rows.push(
                    div()
                        .id(SharedString::from(format!("act-req-{id}-{name}")))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .p(px(10.))
                        .rounded(px(8.))
                        .bg(t.accent.opacity(0.08))
                        .cursor_pointer()
                        .child(icon("user-plus", px(16.), t.accent))
                        .child(div().flex_1().text_sm().child(format!(
                            "{} asks to join {}",
                            if name.is_empty() { "Someone" } else { &name },
                            team.name
                        )))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.modal = Some(Modal::TeamSettings(id));
                            cx.notify();
                        }))
                        .into_any_element(),
                );
            }
        }

        let mut entries: Vec<(String, AnyElement)> = vec![];
        for team in &teams {
            if filter.is_some_and(|f| f != team.id) {
                continue;
            }
            let Some(view) = self.teams.views.get(&team.id) else { continue };
            let anchored = self.team_anchored(team.id);
            for f in view.feed.iter().filter(|f| f.kind != "anchor.receipts").take(200) {
                let who = f.author.map(|a| view.name_of(&a)).unwrap_or_else(|| "Anonymous member".into());
                let task_title = f.task.as_ref().and_then(|t| view.tasks.get(t)).map(|t| t.def.title.clone());
                let extra = match view.bodies.get(&f.id) {
                    Some(Body::Comment { text, .. }) => Some(text.clone()),
                    Some(Body::TaskStatusChange { status, reason, .. }) => Some(match reason {
                        Some(r) => format!("{}: {r}", status_label(*status)),
                        None => status_label(*status).to_string(),
                    }),
                    _ => None,
                };
                let item = f.task.as_ref().and_then(|u| self.store.item_by_team_uuid(u).ok().flatten());
                let line = format!(
                    "{who} {}{}",
                    verb(f.kind),
                    task_title.map(|t| format!(" “{t}”")).unwrap_or_default()
                );
                let el = div()
                    .id(SharedString::from(format!("act-{}", to_hex(&f.id))))
                    .flex()
                    .gap(px(10.))
                    .px(px(8.))
                    .py(px(8.))
                    .rounded(px(8.))
                    .when(item.is_some(), |d| d.cursor_pointer().hover(|s| s.bg(t.element_hover)))
                    .child(icon(
                        match f.kind {
                            "comment" => "message-square",
                            "task.commit" | "task.release" => "hand",
                            "task.status" => "activity",
                            "identity" | "member.certify" | "member.revoke" => "users",
                            "key.rotate" => "key-round",
                            "habit.week" => "target",
                            "habit.vouch" => "circle-check",
                            _ => "circle-dot",
                        },
                        px(16.),
                        t.text_muted,
                    ))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .gap(px(2.))
                            .child(div().text_sm().child(line))
                            .children(self.habit_feed_extra(team.id, view, &f.id, f.author, cx))
                            .when_some(extra, |d, x| {
                                d.child(div().text_sm().text_color(t.text_muted).whitespace_normal().line_clamp(3).child(x))
                            })
                            .child(div().text_xs().text_color(t.text_muted).child(format!(
                                "{} · {}{}{}",
                                team.name,
                                short_time(&f.time),
                                if anchored.contains_key(&f.id) { " · anchored on Midnight" } else { "" },
                                if f.applied { "" } else { " · not applied" }
                            ))),
                    )
                    .when_some(item, |d, id| d.on_click(cx.listener(move |this, _, window, cx| this.open_details(id, window, cx))))
                    .into_any_element();
                entries.push((f.time.clone(), el));
            }
        }
        entries.sort_by(|a, b| b.0.cmp(&a.0));
        let empty = entries.is_empty();
        rows.extend(entries.into_iter().map(|(_, e)| e));
        if empty {
            rows.push(
                div()
                    .py(px(24.))
                    .text_sm()
                    .text_color(t.text_muted)
                    .child(if teams.is_empty() {
                        "No team projects yet. Share a project from its ⋮ menu, or join a team from Preferences → Accounts → Teams."
                    } else {
                        "Nothing yet. Updates from your teams show up here."
                    })
                    .into_any_element(),
            );
        }
        rows
    }

    // ----- status bar ---------------------------------------------------------

    pub fn team_status_item(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.teams.identity.is_none() || !self.has_teams() {
            return None;
        }
        let t = theme(cx).clone();
        let (text, color) = if !self.teams.syncing.is_empty() {
            ("Team sync…".to_string(), t.text_muted)
        } else if let Some(e) = self.teams.errors.values().next() {
            (format!("Team sync failed: {}", e.chars().take(60).collect::<String>()), t.danger)
        } else {
            ("Teams up to date".to_string(), t.text_muted)
        };
        let requests: usize = self.teams.join_requests.values().map(Vec::len).sum();
        Some(
            div()
                .id("sb-teams")
                .flex()
                .items_center()
                .gap(px(4.))
                .h(px(20.))
                .px(px(6.))
                .rounded(px(4.))
                .cursor_pointer()
                .hover(|s| s.bg(t.element_hover))
                .child(icon("users", px(13.), color))
                .child(div().text_color(color).child(if requests > 0 {
                    format!("{text} · {requests} asking to join")
                } else {
                    text
                }))
                .on_click(cx.listener(|this, _, window, cx| this.navigate(View::Activity, window, cx)))
                .into_any_element(),
        )
    }
}

pub struct TeamProjectOverview {
    pub team_id: Id,
    pub team_name: String,
    pub leads: usize,
    pub members: usize,
    pub join_requests: usize,
    pub pending_proposals: usize,
    pub epoch: u64,
    pub on_chain: bool,
    pub anonymous: bool,
    pub anchored_count: usize,
    pub unanchored_count: usize,
    pub blocked_items: Vec<(Id, String, Option<String>)>,
    pub sync_error: Option<String>,
}

fn initials_of(name: &str) -> String {
    let parts: Vec<&str> = name.split_whitespace().collect();
    match parts.as_slice() {
        [] => "?".into(),
        [one] => one.chars().take(2).collect::<String>().to_uppercase(),
        [a, b, ..] => format!(
            "{}{}",
            a.chars().next().unwrap_or('?'),
            b.chars().next().unwrap_or('?')
        )
        .to_uppercase(),
    }
}

pub fn human_bytes(n: u64) -> String {
    human_size(n)
}

fn human_size(n: u64) -> String {
    match n {
        0..1024 => format!("{n} B"),
        1024..1_048_576 => format!("{:.0} KB", n as f64 / 1024.),
        _ => format!("{:.1} MB", n as f64 / 1_048_576.),
    }
}

/// Read a team contract's state through an indexer (no wallet needed).
#[cfg(feature = "native")]
fn read_team_state(indexer_url: &str, address: &str) -> anyhow::Result<crate::team::contract::TeamState> {
    let bytes = crate::native::chain::Indexer::new(indexer_url)?
        .contract_state(address)?
        .ok_or_else(|| anyhow::anyhow!("the indexer knows no team contract at {address}"))?;
    // Only a finished, immutable team contract with the compiled circuits
    // is trusted (a staged deploy that stopped halfway isn't).
    let cs = crate::native::tx::decode_contract_state(&bytes)?;
    match crate::team::program::team_contract_status(&cs)? {
        crate::team::program::TeamContractStatus::Final => {}
        _ => anyhow::bail!("the team contract at {address} isn't finished: its deploy stopped halfway; the lead who created it can resume it"),
    }
    crate::team::contract::TeamState::decode(&bytes)
}

#[cfg(not(feature = "native"))]
fn read_team_state(_: &str, _: &str) -> anyhow::Result<crate::team::contract::TeamState> {
    anyhow::bail!("this build of Metis can't read team contracts")
}

/// Write a file only its owner can read (an invite is a secret until used).
fn write_private(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write as _;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        opts.mode(0o600);
    }
    opts.open(path)?.write_all(bytes)?;
    // An existing file keeps its old mode with OpenOptions: set it.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}
