//! Team tables (`docs/TEAMS.md` §8) and their part of backups.
//!
//! Events are stored as their exact signed bytes and never re-serialized.
//! Who is a lead or member, and which events are valid, is *derived* from
//! the events and the chain by [`super::verify::evaluate`]; the `state` and
//! `reason` columns cache the last evaluation for the UI.

use anyhow::{Context as _, Result, anyhow};
use rusqlite::{Connection, OptionalExtension as _, Transaction, params};
use serde_json::{Value, json};

use super::LogPosition;
use super::crypto::{from_b64, from_hex_n, to_b64, to_hex};
use super::event::{Event, EventId, InviteSecret, TeamKey};
use super::identity::{IdentityId, KeyLog};
use crate::store::{Id, Store, now_string};

pub fn migrate(conn: &Connection) -> Result<()> {
    let has_team_uuid: bool = conn
        .prepare("SELECT 1 FROM pragma_table_info('items') WHERE name='team_uuid'")?
        .exists([])?;
    if !has_team_uuid {
        conn.execute("ALTER TABLE items ADD COLUMN team_uuid TEXT", [])?;
    }
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS team_identity (
            id INTEGER PRIMARY KEY CHECK (id = 1),
            identity_id BLOB NOT NULL,
            key_log TEXT NOT NULL,
            name TEXT NOT NULL,
            created_at TEXT NOT NULL
         );
         CREATE TABLE IF NOT EXISTS teams (
            id INTEGER PRIMARY KEY,
            uuid TEXT NOT NULL UNIQUE,
            project_id INTEGER REFERENCES projects(id) ON DELETE SET NULL,
            name TEXT NOT NULL,
            role TEXT NOT NULL,
            policy BLOB,
            policy_hash BLOB,
            network TEXT NOT NULL DEFAULT '',
            contract_address TEXT NOT NULL DEFAULT '',
            my_seq INTEGER NOT NULL DEFAULT 0,
            my_tip BLOB,
            config TEXT NOT NULL DEFAULT '{}',
            created_at TEXT NOT NULL
         );
         CREATE TABLE IF NOT EXISTS team_keys (
            team_id INTEGER NOT NULL REFERENCES teams(id) ON DELETE CASCADE,
            epoch INTEGER NOT NULL,
            key_id BLOB NOT NULL,
            key BLOB NOT NULL,
            PRIMARY KEY (team_id, key_id)
         );
         CREATE TABLE IF NOT EXISTS team_invites (
            team_id INTEGER NOT NULL REFERENCES teams(id) ON DELETE CASCADE,
            invite_id BLOB NOT NULL,
            secret BLOB NOT NULL,
            created_at TEXT NOT NULL,
            PRIMARY KEY (team_id, invite_id)
         );
         CREATE TABLE IF NOT EXISTS team_events (
            id BLOB PRIMARY KEY,
            team_id INTEGER NOT NULL REFERENCES teams(id) ON DELETE CASCADE,
            author BLOB,
            seq INTEGER NOT NULL,
            raw BLOB NOT NULL,
            kind TEXT,
            task_uuid TEXT,
            time TEXT NOT NULL,
            state TEXT NOT NULL DEFAULT 'pending',
            reason TEXT,
            read INTEGER NOT NULL DEFAULT 0,
            anchored_block INTEGER,
            anchored_time_ms INTEGER,
            received_at TEXT NOT NULL,
            published INTEGER NOT NULL DEFAULT 1
         );
         CREATE INDEX IF NOT EXISTS team_events_by_team ON team_events (team_id, time);
         CREATE TABLE IF NOT EXISTS team_proposals (
            team_id INTEGER NOT NULL REFERENCES teams(id) ON DELETE CASCADE,
            hash BLOB NOT NULL,
            what TEXT NOT NULL,
            bytes BLOB NOT NULL,
            proposer BLOB NOT NULL,
            state TEXT NOT NULL,
            PRIMARY KEY (team_id, hash)
         );
         CREATE TABLE IF NOT EXISTS team_tasks (
            team_id INTEGER NOT NULL REFERENCES teams(id) ON DELETE CASCADE,
            task_uuid TEXT NOT NULL,
            item_id INTEGER,
            def TEXT NOT NULL,
            PRIMARY KEY (team_id, task_uuid)
         );
         CREATE TABLE IF NOT EXISTS team_blobs (
            id BLOB PRIMARY KEY,
            team_id INTEGER NOT NULL REFERENCES teams(id) ON DELETE CASCADE,
            path TEXT NOT NULL,
            size INTEGER NOT NULL
         );",
    )?;
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TeamRow {
    pub id: Id,
    pub uuid: String,
    pub project_id: Option<Id>,
    pub name: String,
    /// `lead` or `member` (this device's role when it joined; the evaluation
    /// is authoritative).
    pub role: String,
    pub policy: Option<Vec<u8>>,
    pub network: String,
    pub contract_address: String,
    pub position: LogPosition,
}

#[derive(Clone, Debug)]
pub struct StoredEvent {
    pub id: EventId,
    pub raw: Vec<u8>,
    pub state: String,
    pub reason: Option<String>,
    pub read: bool,
}

fn blob32(v: Option<Vec<u8>>) -> Option<[u8; 32]> {
    v.and_then(|b| b.as_slice().try_into().ok())
}

impl Store {
    // ----- identity -----

    pub fn team_identity(&self) -> Result<Option<(IdentityId, KeyLog, String)>> {
        self.conn
            .query_row(
                "SELECT identity_id, key_log, name FROM team_identity WHERE id = 1",
                [],
                |r| {
                    Ok((
                        r.get::<_, Vec<u8>>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                    ))
                },
            )
            .optional()?
            .map(|(id, log, name)| {
                let id: IdentityId = id
                    .as_slice()
                    .try_into()
                    .map_err(|_| anyhow!("damaged identity id"))?;
                let log = KeyLog::from_json(&serde_json::from_str(&log)?)?;
                Ok((id, log, name))
            })
            .transpose()
    }

    pub fn set_team_identity(&mut self, id: &IdentityId, log: &KeyLog, name: &str) -> Result<()> {
        self.conn.execute(
            "INSERT INTO team_identity (id, identity_id, key_log, name, created_at) VALUES (1, ?1, ?2, ?3, ?4)
             ON CONFLICT(id) DO UPDATE SET identity_id = ?1, key_log = ?2, name = ?3",
            params![&id[..], log.to_json().to_string(), name, now_string()],
        )?;
        Ok(())
    }

    // ----- teams -----

    pub fn add_team(
        &mut self,
        uuid: &str,
        project_id: Option<Id>,
        name: &str,
        role: &str,
    ) -> Result<Id> {
        self.conn.execute(
            "INSERT INTO teams (uuid, project_id, name, role, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![uuid, project_id, name, role, now_string()],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn teams(&self) -> Result<Vec<TeamRow>> {
        let mut st = self.conn.prepare(
            "SELECT id, uuid, project_id, name, role, policy, network, contract_address, my_seq, my_tip FROM teams ORDER BY id",
        )?;
        let rows = st
            .query_map([], |r| {
                Ok(TeamRow {
                    id: r.get(0)?,
                    uuid: r.get(1)?,
                    project_id: r.get(2)?,
                    name: r.get(3)?,
                    role: r.get(4)?,
                    policy: r.get(5)?,
                    network: r.get(6)?,
                    contract_address: r.get(7)?,
                    position: LogPosition {
                        seq: r.get::<_, i64>(8)? as u64,
                        tip: blob32(r.get(9)?),
                    },
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    pub fn team(&self, id: Id) -> Result<Option<TeamRow>> {
        Ok(self.teams()?.into_iter().find(|t| t.id == id))
    }

    pub fn team_by_uuid(&self, uuid: &str) -> Result<Option<TeamRow>> {
        Ok(self.teams()?.into_iter().find(|t| t.uuid == uuid))
    }

    pub fn team_of_project(&self, project: Id) -> Result<Option<TeamRow>> {
        Ok(self
            .teams()?
            .into_iter()
            .find(|t| t.project_id == Some(project)))
    }

    pub fn set_team_policy(
        &mut self,
        team: Id,
        policy: &[u8],
        policy_hash: &[u8; 32],
    ) -> Result<()> {
        self.conn.execute(
            "UPDATE teams SET policy = ?2, policy_hash = ?3 WHERE id = ?1",
            params![team, policy, &policy_hash[..]],
        )?;
        Ok(())
    }

    /// Local settings of a team: its carrier, and until the team contract
    /// is read, the leads and membership mode the invite named.
    pub fn team_config(&self, team: Id) -> Result<Value> {
        let text: String = self.conn.query_row(
            "SELECT config FROM teams WHERE id = ?1",
            params![team],
            |r| r.get(0),
        )?;
        Ok(serde_json::from_str(&text).unwrap_or_else(|_| json!({})))
    }

    pub fn set_team_config(&mut self, team: Id, config: &Value) -> Result<()> {
        self.conn.execute(
            "UPDATE teams SET config = ?2 WHERE id = ?1",
            params![team, config.to_string()],
        )?;
        Ok(())
    }

    pub fn set_team_chain(&mut self, team: Id, network: &str, contract: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE teams SET network = ?2, contract_address = ?3 WHERE id = ?1",
            params![team, network, contract],
        )?;
        Ok(())
    }

    pub fn delete_team(&mut self, team: Id) -> Result<()> {
        self.conn.execute("UPDATE items SET team_uuid = NULL WHERE team_uuid IS NOT NULL AND project_id = (SELECT project_id FROM teams WHERE id = ?1)", params![team])?;
        self.conn
            .execute("DELETE FROM teams WHERE id = ?1", params![team])?;
        Ok(())
    }

    // ----- keys and invites -----

    pub fn add_team_key(&mut self, team: Id, key: &TeamKey) -> Result<()> {
        self.conn.execute(
            "INSERT OR IGNORE INTO team_keys (team_id, epoch, key_id, key) VALUES (?1, ?2, ?3, ?4)",
            params![team, key.epoch, &key.id()[..], &key.key[..]],
        )?;
        Ok(())
    }

    pub fn team_keys(&self, team: Id) -> Result<Vec<TeamKey>> {
        let mut st = self
            .conn
            .prepare("SELECT epoch, key FROM team_keys WHERE team_id = ?1 ORDER BY epoch")?;
        let keys = st
            .query_map(params![team], |r| {
                Ok((r.get::<_, u32>(0)?, r.get::<_, Vec<u8>>(1)?))
            })?
            .filter_map(|r| r.ok())
            .filter_map(|(epoch, k)| {
                Some(TeamKey {
                    epoch,
                    key: k.as_slice().try_into().ok()?,
                })
            })
            .collect();
        Ok(keys)
    }

    pub fn add_team_invite(&mut self, team: Id, invite: &InviteSecret) -> Result<()> {
        self.conn.execute(
            "INSERT OR IGNORE INTO team_invites (team_id, invite_id, secret, created_at) VALUES (?1, ?2, ?3, ?4)",
            params![team, &invite.id()[..], &invite.0[..], now_string()],
        )?;
        Ok(())
    }

    pub fn team_invites(&self, team: Id) -> Result<Vec<InviteSecret>> {
        let mut st = self
            .conn
            .prepare("SELECT secret FROM team_invites WHERE team_id = ?1")?;
        let v = st
            .query_map(params![team], |r| r.get::<_, Vec<u8>>(0))?
            .filter_map(|r| r.ok())
            .filter_map(|b| Some(InviteSecret(b.as_slice().try_into().ok()?)))
            .collect();
        Ok(v)
    }

    // ----- events -----

    /// Store an event. Returns `false` if it was already there.
    pub fn add_team_event(&mut self, team: Id, ev: &Event) -> Result<bool> {
        let n = self.conn.execute(
            "INSERT OR IGNORE INTO team_events (id, team_id, author, seq, raw, time, received_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                &ev.id()[..],
                team,
                ev.author.id().map(|a| a.to_vec()),
                ev.seq as i64,
                ev.to_bytes(),
                ev.time,
                now_string()
            ],
        )?;
        Ok(n > 0)
    }

    /// An event of ours outside our log (anonymous): stored, to be published.
    pub fn add_unpublished_team_event(&mut self, team: Id, ev: &Event) -> Result<()> {
        self.conn.execute(
            "INSERT OR IGNORE INTO team_events (id, team_id, author, seq, raw, time, received_at, read, published)
             VALUES (?1, ?2, NULL, ?3, ?4, ?5, ?6, 1, 0)",
            params![&ev.id()[..], team, ev.seq as i64, ev.to_bytes(), ev.time, now_string()],
        )?;
        Ok(())
    }

    /// Our own event: stored and our log position advanced, in one go.
    pub fn add_own_team_event(&mut self, team: Id, ev: &Event) -> Result<()> {
        let tx = self.conn.transaction()?;
        tx.execute(
            "INSERT OR IGNORE INTO team_events (id, team_id, author, seq, raw, time, received_at, read, published)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 1, 0)",
            params![&ev.id()[..], team, ev.author.id().map(|a| a.to_vec()), ev.seq as i64, ev.to_bytes(), ev.time, now_string()],
        )?;
        tx.execute(
            "UPDATE teams SET my_seq = ?2, my_tip = ?3 WHERE id = ?1",
            params![team, ev.seq as i64, &ev.id()[..]],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Our events the carrier hasn't taken yet, in order.
    pub fn unpublished_team_events(&self, team: Id) -> Result<Vec<Vec<u8>>> {
        let mut st = self.conn.prepare(
            "SELECT raw FROM team_events WHERE team_id = ?1 AND published = 0 ORDER BY seq",
        )?;
        let v = st
            .query_map(params![team], |r| r.get(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(v)
    }

    pub fn mark_team_event_published(&mut self, id: &EventId) -> Result<()> {
        self.conn.execute(
            "UPDATE team_events SET published = 1 WHERE id = ?1",
            params![&id[..]],
        )?;
        Ok(())
    }

    pub fn team_events(&self, team: Id) -> Result<Vec<StoredEvent>> {
        let mut st = self.conn.prepare(
            "SELECT id, raw, state, reason, read FROM team_events WHERE team_id = ?1 ORDER BY time, seq",
        )?;
        let v = st
            .query_map(params![team], |r| {
                Ok((
                    r.get::<_, Vec<u8>>(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                ))
            })?
            .filter_map(|r| r.ok())
            .filter_map(|(id, raw, state, reason, read)| {
                Some(StoredEvent {
                    id: id.as_slice().try_into().ok()?,
                    raw,
                    state,
                    reason,
                    read,
                })
            })
            .collect();
        Ok(v)
    }

    pub fn set_team_event_state(
        &mut self,
        id: &EventId,
        state: &str,
        reason: Option<&str>,
        kind: Option<&str>,
        task: Option<&str>,
    ) -> Result<()> {
        self.conn.execute(
            "UPDATE team_events SET state = ?2, reason = ?3, kind = COALESCE(?4, kind), task_uuid = COALESCE(?5, task_uuid) WHERE id = ?1",
            params![&id[..], state, reason, kind, task],
        )?;
        Ok(())
    }

    pub fn mark_team_events_read(&mut self, team: Id) -> Result<()> {
        self.conn.execute(
            "UPDATE team_events SET read = 1 WHERE team_id = ?1",
            params![team],
        )?;
        Ok(())
    }

    /// The task definition this device last synced (published or mirrored)
    /// for each team task: tells a local edit from a remote one.
    pub fn team_task_synced(&self, team: Id) -> Result<Vec<(String, Option<Id>, String)>> {
        let mut st = self
            .conn
            .prepare("SELECT task_uuid, item_id, def FROM team_tasks WHERE team_id = ?1")?;
        let v = st
            .query_map(params![team], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(v)
    }

    pub fn set_team_task_synced(
        &mut self,
        team: Id,
        uuid: &str,
        item: Option<Id>,
        def: &str,
    ) -> Result<()> {
        self.conn.execute(
            "INSERT INTO team_tasks (team_id, task_uuid, item_id, def) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(team_id, task_uuid) DO UPDATE SET item_id = ?3, def = ?4",
            params![team, uuid, item, def],
        )?;
        Ok(())
    }

    pub fn forget_team_task(&mut self, team: Id, uuid: &str) -> Result<()> {
        self.conn.execute(
            "DELETE FROM team_tasks WHERE team_id = ?1 AND task_uuid = ?2",
            params![team, uuid],
        )?;
        Ok(())
    }

    pub fn set_item_team_uuid(&mut self, item: Id, uuid: Option<&str>) -> Result<()> {
        self.conn.execute(
            "UPDATE items SET team_uuid = ?2 WHERE id = ?1",
            params![item, uuid],
        )?;
        Ok(())
    }

    pub fn item_by_team_uuid(&self, uuid: &str) -> Result<Option<Id>> {
        Ok(self
            .conn
            .query_row(
                "SELECT id FROM items WHERE team_uuid = ?1",
                params![uuid],
                |r| r.get(0),
            )
            .optional()?)
    }

    pub fn item_team_uuid(&self, item: Id) -> Result<Option<String>> {
        Ok(self
            .conn
            .query_row(
                "SELECT team_uuid FROM items WHERE id = ?1",
                params![item],
                |r| r.get(0),
            )
            .optional()?
            .flatten())
    }
}

/// The `teams` part of a backup (format version 4).
pub fn backup_json(conn: &Connection) -> Result<Value> {
    let identity = conn
        .query_row("SELECT identity_id, key_log, name, created_at FROM team_identity WHERE id = 1", [], |r| {
            Ok(json!({"identity_id": to_hex(&r.get::<_, Vec<u8>>(0)?), "key_log": r.get::<_, String>(1)?,
                      "name": r.get::<_, String>(2)?, "created_at": r.get::<_, String>(3)?}))
        })
        .optional()?;
    let rows = |sql: &str,
                f: &dyn Fn(&rusqlite::Row<'_>) -> rusqlite::Result<Value>|
     -> Result<Vec<Value>> {
        let mut st = conn.prepare(sql)?;
        let v = st
            .query_map([], |r| f(r))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(v)
    };
    let b64 = |r: &rusqlite::Row<'_>, i: usize| -> rusqlite::Result<Option<String>> {
        Ok(r.get::<_, Option<Vec<u8>>>(i)?.map(|b| to_b64(&b)))
    };
    Ok(json!({
        "identity": identity,
        "teams": rows("SELECT id, uuid, project_id, name, role, policy, policy_hash, network, contract_address, my_seq, my_tip, created_at, config FROM teams", &|r| Ok(json!({
            "id": r.get::<_, i64>(0)?, "uuid": r.get::<_, String>(1)?, "project_id": r.get::<_, Option<i64>>(2)?,
            "name": r.get::<_, String>(3)?, "role": r.get::<_, String>(4)?, "policy": b64(r, 5)?, "policy_hash": b64(r, 6)?,
            "network": r.get::<_, String>(7)?, "contract_address": r.get::<_, String>(8)?, "my_seq": r.get::<_, i64>(9)?,
            "my_tip": b64(r, 10)?, "created_at": r.get::<_, String>(11)?, "config": r.get::<_, String>(12)?,
        })))?,
        "keys": rows("SELECT team_id, epoch, key FROM team_keys", &|r| Ok(json!({
            "team_id": r.get::<_, i64>(0)?, "epoch": r.get::<_, i64>(1)?, "key": b64(r, 2)?,
        })))?,
        "invites": rows("SELECT team_id, secret, created_at FROM team_invites", &|r| Ok(json!({
            "team_id": r.get::<_, i64>(0)?, "secret": b64(r, 1)?, "created_at": r.get::<_, String>(2)?,
        })))?,
        "events": rows("SELECT team_id, raw, read, anchored_block, anchored_time_ms, received_at FROM team_events", &|r| Ok(json!({
            "team_id": r.get::<_, i64>(0)?, "raw": b64(r, 1)?, "read": r.get::<_, bool>(2)?,
            "anchored_block": r.get::<_, Option<i64>>(3)?, "anchored_time_ms": r.get::<_, Option<i64>>(4)?,
            "received_at": r.get::<_, String>(5)?,
        })))?,
        "tasks": rows("SELECT team_id, task_uuid, item_id, def FROM team_tasks", &|r| Ok(json!({
            "team_id": r.get::<_, i64>(0)?, "task_uuid": r.get::<_, String>(1)?, "item_id": r.get::<_, Option<i64>>(2)?,
            "def": r.get::<_, String>(3)?,
        })))?,
        "proposals": rows("SELECT team_id, hash, what, bytes, proposer, state FROM team_proposals", &|r| Ok(json!({
            "team_id": r.get::<_, i64>(0)?, "hash": b64(r, 1)?, "what": r.get::<_, String>(2)?, "bytes": b64(r, 3)?,
            "proposer": b64(r, 4)?, "state": r.get::<_, String>(5)?,
        })))?,
    }))
}

/// Replace the team tables with a backup's (v4). Called inside the restore
/// transaction, after projects and items are back.
pub fn restore_json(tx: &Transaction<'_>, v: &Value) -> Result<()> {
    tx.execute_batch(
        "DELETE FROM team_blobs; DELETE FROM team_proposals; DELETE FROM team_events; DELETE FROM team_invites;
         DELETE FROM team_tasks; DELETE FROM team_keys; DELETE FROM teams; DELETE FROM team_identity;",
    )?;
    let arr = |k: &str| {
        v.get(k)
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    };
    let s = |x: &Value, k: &str| x.get(k).and_then(Value::as_str).map(String::from);
    let i = |x: &Value, k: &str| x.get(k).and_then(Value::as_i64);
    let blob = |x: &Value, k: &str| -> Result<Option<Vec<u8>>> {
        s(x, k).map(|b| from_b64(&b)).transpose()
    };
    if let Some(id) = v.get("identity").filter(|x| !x.is_null()) {
        let raw_id: [u8; 32] = from_hex_n(&s(id, "identity_id").context("identity without id")?)?;
        let log = s(id, "key_log").context("identity without key log")?;
        KeyLog::from_json(&serde_json::from_str(&log)?)?
            .verify(&raw_id)
            .context("backup identity is damaged")?;
        tx.execute(
            "INSERT INTO team_identity (id, identity_id, key_log, name, created_at) VALUES (1, ?1, ?2, ?3, ?4)",
            params![&raw_id[..], log, s(id, "name").unwrap_or_default(), s(id, "created_at").unwrap_or_else(now_string)],
        )?;
    }
    for t in arr("teams") {
        tx.execute(
            "INSERT INTO teams (id, uuid, project_id, name, role, policy, policy_hash, network, contract_address, my_seq, my_tip, created_at, config)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
            params![
                i(&t, "id"), s(&t, "uuid").context("team without uuid")?, i(&t, "project_id"),
                s(&t, "name").unwrap_or_default(), s(&t, "role").unwrap_or_else(|| "member".into()),
                blob(&t, "policy")?, blob(&t, "policy_hash")?, s(&t, "network").unwrap_or_default(),
                s(&t, "contract_address").unwrap_or_default(), i(&t, "my_seq").unwrap_or(0), blob(&t, "my_tip")?,
                s(&t, "created_at").unwrap_or_else(now_string),
                s(&t, "config").unwrap_or_else(|| "{}".into())
            ],
        )?;
    }
    for k in arr("keys") {
        let key: [u8; 32] = blob(&k, "key")?
            .and_then(|b| b.as_slice().try_into().ok())
            .context("damaged team key in backup")?;
        let tk = TeamKey {
            epoch: i(&k, "epoch").unwrap_or(0) as u32,
            key,
        };
        tx.execute(
            "INSERT OR IGNORE INTO team_keys (team_id, epoch, key_id, key) VALUES (?1, ?2, ?3, ?4)",
            params![i(&k, "team_id"), tk.epoch, &tk.id()[..], &tk.key[..]],
        )?;
    }
    for inv in arr("invites") {
        let secret: [u8; 32] = blob(&inv, "secret")?
            .and_then(|b| b.as_slice().try_into().ok())
            .context("damaged invite in backup")?;
        let is = InviteSecret(secret);
        tx.execute(
            "INSERT OR IGNORE INTO team_invites (team_id, invite_id, secret, created_at) VALUES (?1, ?2, ?3, ?4)",
            params![i(&inv, "team_id"), &is.id()[..], &secret[..], s(&inv, "created_at").unwrap_or_else(now_string)],
        )?;
    }
    for e in arr("events") {
        let raw = blob(&e, "raw")?.context("event without bytes in backup")?;
        let ev = Event::from_bytes(&raw).context("damaged team event in backup")?;
        // Stored exactly as received; re-encoding must give the same bytes.
        anyhow::ensure!(
            ev.to_bytes() == raw,
            "team event in backup isn't in canonical form"
        );
        tx.execute(
            "INSERT OR IGNORE INTO team_events (id, team_id, author, seq, raw, time, read, anchored_block, anchored_time_ms, received_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                &ev.id()[..], i(&e, "team_id"), ev.author.id().map(|a| a.to_vec()), ev.seq as i64, raw, ev.time,
                e.get("read").and_then(Value::as_bool).unwrap_or(false), i(&e, "anchored_block"), i(&e, "anchored_time_ms"),
                s(&e, "received_at").unwrap_or_else(now_string)
            ],
        )?;
    }
    for t in arr("tasks") {
        tx.execute(
            "INSERT OR IGNORE INTO team_tasks (team_id, task_uuid, item_id, def) VALUES (?1, ?2, ?3, ?4)",
            params![i(&t, "team_id"), s(&t, "task_uuid"), i(&t, "item_id"), s(&t, "def").unwrap_or_default()],
        )?;
    }
    for p in arr("proposals") {
        tx.execute(
            "INSERT OR IGNORE INTO team_proposals (team_id, hash, what, bytes, proposer, state) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                i(&p, "team_id"), blob(&p, "hash")?, s(&p, "what").unwrap_or_default(), blob(&p, "bytes")?,
                blob(&p, "proposer")?, s(&p, "state").unwrap_or_else(|| "open".into())
            ],
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::NewItem;
    use crate::team::Identity;
    use crate::team::event::{Body, Sealing};
    use crate::team::identity::IdentityRoot;
    use crate::team::keystore::MemoryKeyStore;

    #[test]
    fn team_tables_survive_backup_and_restore() {
        let mut store = crate::store::tests::store();
        let project = store.add_project("Launch", "", "blue").unwrap();
        let item = store.add_item(NewItem::new(project, "Write spec")).unwrap();
        store.set_item_team_uuid(item, Some("task-uuid-1")).unwrap();

        let root = IdentityRoot::from_bytes([1; 32]);
        let me = Identity::restore(&root.phrase(), 1, &MemoryKeyStore::default()).unwrap();
        store.set_team_identity(&me.id, &me.key_log, "Lea").unwrap();
        let team = store
            .add_team("team-uuid", Some(project), "Launch", "lead")
            .unwrap();
        let key = TeamKey::generate(0).unwrap();
        store.add_team_key(team, &key).unwrap();
        let invite = InviteSecret::generate().unwrap();
        store.add_team_invite(team, &invite).unwrap();
        let mut pos = store.team(team).unwrap().unwrap().position;
        let ev = pos
            .append(
                "team-uuid",
                &me,
                "2026-11-21T10:00:00Z".into(),
                &Body::Identity {
                    name: "Lea".into(),
                    chain: None,
                },
                Sealing::Team(&key),
            )
            .unwrap();
        store.add_own_team_event(team, &ev).unwrap();
        assert!(
            !store.add_team_event(team, &ev).unwrap(),
            "duplicates are ignored"
        );
        store.set_team_policy(team, b"{}", &[9; 32]).unwrap();

        let json = store.to_backup_json();
        assert_eq!(json["version"], 5);
        let mut other = crate::store::tests::store();
        other.restore_from_json(&json).unwrap();

        let (id, log, name) = other.team_identity().unwrap().unwrap();
        assert_eq!((id, log, name.as_str()), (me.id, me.key_log.clone(), "Lea"));
        let t = other.team_by_uuid("team-uuid").unwrap().unwrap();
        assert_eq!(t.project_id, Some(project));
        assert_eq!(t.position, pos);
        assert_eq!(t.policy.as_deref(), Some(&b"{}"[..]));
        assert_eq!(other.team_keys(t.id).unwrap(), vec![key]);
        assert_eq!(other.team_invites(t.id).unwrap()[0].id(), invite.id());
        let events = other.team_events(t.id).unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].raw, ev.to_bytes());
        assert_eq!(other.item_by_team_uuid("task-uuid-1").unwrap(), Some(item));

        // A v3 backup keeps the teams but unlinks them from projects.
        let mut old = json.clone();
        old["version"] = 3.into();
        other.restore_from_json(&old).unwrap();
        assert_eq!(
            other.team_by_uuid("team-uuid").unwrap().unwrap().project_id,
            None
        );

        // A damaged event refuses the whole restore.
        let mut bad = json.clone();
        bad["teams"]["events"][0]["raw"] = Value::from(to_b64(b"{\"v\":1}"));
        assert!(other.restore_from_json(&bad).is_err());
    }
}
