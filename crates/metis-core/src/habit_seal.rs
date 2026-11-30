//! Weekly habit seals on Midnight (`docs/HABITS.md` §9.1).
//!
//! A seal freezes one week of every active habit. Each habit becomes a
//! salted leaf commitment
//!
//! ```text
//! leaf = SHA-256(leaf_salt ‖ pad32("metis:habit:leaf:v1") ‖ SHA-256(habit week snapshot))
//! ```
//!
//! and the week's **index** (`metis.habit-seal.v1`: the week and the sorted
//! leaves) is notarized like any task snapshot: its commitment
//! `SHA-256(salt ‖ pad32("metis:notary:v1") ‖ SHA-256(index))` goes to the
//! existing notary contract through the existing pipeline (submission, resume,
//! lookup, `verify-proof`). A proof for one habit adds that habit's snapshot
//! and leaf salt; the other leaves are salted hashes and reveal nothing but
//! how many habits there were.

use anyhow::{Context as _, Result, bail};
use chrono::{NaiveDate, Utc};
use rusqlite::{Connection, OptionalExtension as _, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};

use crate::habit::{week_days, week_start};
use crate::notary::{self, ProofFile, canonical_json, from_hex32, to_hex};
use crate::settings::StartOfWeek;
use crate::store::{Id, NewNotarization, Notarization, Store};

pub const WEEK_SCHEMA: &str = "metis.habit-week.v1";
pub const SEAL_SCHEMA: &str = "metis.habit-seal.v1";
pub const LEAF_DOMAIN_STR: &str = "metis:habit:leaf:v1";
pub const LEAF_DOMAIN: [u8; 32] = {
    let src = LEAF_DOMAIN_STR.as_bytes();
    let mut out = [0u8; 32];
    let mut i = 0;
    while i < src.len() {
        out[i] = src[i];
        i += 1;
    }
    out
};

/// SHA-256(salt ‖ leaf domain ‖ SHA-256(snapshot)).
pub fn leaf(salt: &[u8; 32], snapshot: &[u8]) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(salt);
    h.update(LEAF_DOMAIN);
    h.update(notary::digest(snapshot));
    h.finalize().into()
}

fn sow_str(sow: StartOfWeek) -> &'static str {
    match sow {
        StartOfWeek::Monday => "monday",
        StartOfWeek::Sunday => "sunday",
    }
}

/// Canonical `metis.habit-week.v1` bytes for one habit's week.
pub fn week_snapshot(
    store: &Store,
    habit: Id,
    start: NaiveDate,
    sow: StartOfWeek,
) -> Result<Vec<u8>> {
    let h = store
        .habit(habit)
        .with_context(|| format!("no habit {habit}"))?;
    let project = h.project_id.and_then(|p| store.project(p)).map(|p| {
        if p.is_inbox {
            "Inbox".to_string()
        } else {
            p.name.clone()
        }
    });
    let days: Vec<bool> = week_days(start)
        .iter()
        .map(|d| store.habit_checked(habit, *d))
        .collect();
    let ticks = days.iter().filter(|d| **d).count();
    Ok(canonical_json(&json!({
        "schema": WEEK_SCHEMA,
        "habit": {
            "name": h.name,
            "emoji": h.emoji,
            "weekly_target": h.weekly_target,
            "project": project,
        },
        "week_start": start.format("%Y-%m-%d").to_string(),
        "start_of_week": sow_str(sow),
        "days": days,
        "ticks": ticks,
        "met": ticks >= h.weekly_target as usize,
    })))
}

/// Canonical `metis.habit-seal.v1` index bytes.
fn index(start: NaiveDate, sow: StartOfWeek, leaves: &[[u8; 32]], taken_at: &str) -> Vec<u8> {
    let mut hex: Vec<String> = leaves.iter().map(|l| to_hex(l)).collect();
    hex.sort();
    canonical_json(&json!({
        "schema": SEAL_SCHEMA,
        "kind": "habit-seal",
        "week_start": start.format("%Y-%m-%d").to_string(),
        "start_of_week": sow_str(sow),
        "leaves": hex,
        "taken_at": taken_at,
    }))
}

/// "Habits, week of Nov 16, 2026" for a seal index.
pub fn index_title(v: &Value) -> Option<String> {
    let start = NaiveDate::parse_from_str(v.get("week_start")?.as_str()?, "%Y-%m-%d").ok()?;
    Some(format!("Habits, week of {}", start.format("%b %-d, %Y")))
}

pub fn migrate(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS habit_seals (
            notarization_id INTEGER PRIMARY KEY REFERENCES notarizations(id) ON DELETE CASCADE,
            week_start      TEXT NOT NULL,
            start_of_week   TEXT NOT NULL
         );
         CREATE TABLE IF NOT EXISTS habit_seal_leaves (
            id              INTEGER PRIMARY KEY,
            notarization_id INTEGER NOT NULL REFERENCES habit_seals(notarization_id) ON DELETE CASCADE,
            habit_id        INTEGER REFERENCES habits(id) ON DELETE SET NULL,
            salt            BLOB NOT NULL,
            snapshot        BLOB NOT NULL
         );",
    )?;
    Ok(())
}

/// One habit's opening in a seal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SealLeaf {
    pub habit_id: Option<Id>,
    pub salt: [u8; 32],
    pub snapshot: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Seal {
    pub notarization_id: Id,
    pub week_start: NaiveDate,
    pub start_of_week: String,
    pub leaves: Vec<SealLeaf>,
}

fn blob32(v: Vec<u8>) -> rusqlite::Result<[u8; 32]> {
    v.try_into().map_err(|_| {
        rusqlite::Error::FromSqlConversionFailure(
            0,
            rusqlite::types::Type::Blob,
            "expected 32 bytes".into(),
        )
    })
}

/// Every seal, newest first.
pub fn seals(conn: &Connection) -> Result<Vec<Seal>> {
    let mut st = conn.prepare(
        "SELECT notarization_id, week_start, start_of_week FROM habit_seals ORDER BY notarization_id DESC",
    )?;
    let heads: Vec<(Id, String, String)> = st
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let mut out = Vec::new();
    for (id, week, sow) in heads {
        let Ok(week_start) = NaiveDate::parse_from_str(&week, "%Y-%m-%d") else {
            continue;
        };
        let mut st = conn.prepare(
            "SELECT habit_id, salt, snapshot FROM habit_seal_leaves WHERE notarization_id=?1 ORDER BY id",
        )?;
        let leaves = st
            .query_map([id], |r| {
                Ok(SealLeaf {
                    habit_id: r.get(0)?,
                    salt: blob32(r.get(1)?)?,
                    snapshot: r.get(2)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        out.push(Seal {
            notarization_id: id,
            week_start,
            start_of_week: sow,
            leaves,
        });
    }
    Ok(out)
}

impl Store {
    /// The newest seal of the week starting at `start`, with its notarization.
    pub fn habit_seal(&self, start: NaiveDate) -> Option<(Seal, &Notarization)> {
        let id: Id = self
            .conn
            .query_row(
                "SELECT notarization_id FROM habit_seals WHERE week_start=?1 ORDER BY notarization_id DESC LIMIT 1",
                [start.format("%Y-%m-%d").to_string()],
                |r| r.get(0),
            )
            .optional()
            .ok()??;
        let seal = seals(&self.conn)
            .ok()?
            .into_iter()
            .find(|s| s.notarization_id == id)?;
        Some((seal, self.notarization(id)?))
    }

    /// Freeze the week starting at `start` for every active habit, and store
    /// it as a pending notarization for `network`/`contract`. Nothing is sent.
    pub fn prepare_habit_seal(
        &mut self,
        start: NaiveDate,
        sow: StartOfWeek,
        network: &str,
        contract: &str,
    ) -> Result<notary::PendingNotarization> {
        if start != week_start(start, sow) {
            bail!("{start} doesn't start a week");
        }
        if start > crate::store::today() {
            bail!("that week hasn't started yet");
        }
        let habits: Vec<Id> = self.active_habits().map(|h| h.id).collect();
        if habits.is_empty() {
            bail!("there are no habits to seal");
        }
        let mut leaves = Vec::new();
        for h in habits {
            let snapshot = week_snapshot(self, h, start, sow)?;
            let salt = notary::new_salt()?;
            leaves.push(SealLeaf {
                habit_id: Some(h),
                salt,
                snapshot,
            });
        }
        let hashes: Vec<[u8; 32]> = leaves.iter().map(|l| leaf(&l.salt, &l.snapshot)).collect();
        let taken_at = Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string();
        let snapshot = index(start, sow, &hashes, &taken_at);
        let salt = notary::new_salt()?;
        let commitment = notary::commitment(&salt, &notary::digest(&snapshot));
        let id = self.add_notarization(NewNotarization {
            item_id: None,
            project_id: None,
            snapshot: &snapshot,
            salt: &salt,
            commitment: &commitment,
            network,
            contract_address: contract,
        })?;
        let tx = self.conn.transaction()?;
        tx.execute(
            "INSERT INTO habit_seals (notarization_id, week_start, start_of_week) VALUES (?1,?2,?3)",
            params![id, start.format("%Y-%m-%d").to_string(), sow_str(sow)],
        )?;
        for l in &leaves {
            tx.execute(
                "INSERT INTO habit_seal_leaves (notarization_id, habit_id, salt, snapshot) VALUES (?1,?2,?3,?4)",
                params![id, l.habit_id, &l.salt[..], l.snapshot],
            )?;
        }
        tx.commit()?;
        Ok(notary::PendingNotarization { id, commitment })
    }

    /// Whether a habit's week differs from what its seal froze. `None`: the
    /// habit isn't in the seal.
    pub fn habit_changed_after_seal(&self, seal: &Seal, habit: Id) -> Option<bool> {
        let l = seal.leaves.iter().find(|l| l.habit_id == Some(habit))?;
        let sow = if seal.start_of_week == "sunday" {
            StartOfWeek::Sunday
        } else {
            StartOfWeek::Monday
        };
        let then: Value = serde_json::from_slice(&l.snapshot).ok()?;
        let now: Value =
            serde_json::from_slice(&week_snapshot(self, habit, seal.week_start, sow).ok()?).ok()?;
        Some(then.get("days") != now.get("days") || then.get("habit") != now.get("habit"))
    }
}

/// One habit's opening, carried by a habit proof file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HabitOpening {
    pub domain: String,
    /// Hex, 32 bytes.
    pub salt: String,
    /// Standard base64 of the canonical `metis.habit-week.v1` snapshot.
    pub snapshot: String,
}

/// The proof file for one habit of a seal: the seal's proof plus the habit's
/// opening.
pub fn export_habit_proof(seal: &Seal, n: &Notarization, habit: Id) -> Result<ProofFile> {
    let l = seal
        .leaves
        .iter()
        .find(|l| l.habit_id == Some(habit))
        .context("this habit isn't in that week's seal")?;
    let mut proof = notary::export_proof(n);
    proof.habit = Some(HabitOpening {
        domain: LEAF_DOMAIN_STR.into(),
        salt: to_hex(&l.salt),
        snapshot: notary::to_base64(&l.snapshot),
    });
    Ok(proof)
}

/// What a habit opening shows, once checked against the index.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VerifiedHabit {
    pub name: String,
    pub week_start: String,
    pub ticks: u64,
    pub target: u64,
    pub met: bool,
}

/// Check a habit opening against a verified seal index.
pub fn verify_opening(index: &Value, o: &HabitOpening) -> Result<VerifiedHabit> {
    if o.domain != LEAF_DOMAIN_STR {
        bail!(
            "unsupported habit domain {:?} (expected {LEAF_DOMAIN_STR:?})",
            o.domain
        );
    }
    let salt = from_hex32(&o.salt).context("bad habit salt")?;
    let snapshot = notary::from_base64(&o.snapshot).context("bad habit snapshot")?;
    let l = to_hex(&leaf(&salt, &snapshot));
    let in_index = index
        .get("leaves")
        .and_then(Value::as_array)
        .is_some_and(|ls| ls.iter().any(|x| x.as_str() == Some(l.as_str())));
    if !in_index {
        bail!(
            "the habit's snapshot and salt aren't in this seal: the file was changed or is damaged"
        );
    }
    let v: Value = serde_json::from_slice(&snapshot).context("habit snapshot is not valid JSON")?;
    if v.get("schema").and_then(Value::as_str) != Some(WEEK_SCHEMA) {
        bail!("unsupported habit snapshot schema (expected {WEEK_SCHEMA:?})");
    }
    if v.get("week_start") != index.get("week_start") {
        bail!("the habit's week isn't the seal's week");
    }
    Ok(VerifiedHabit {
        name: v
            .pointer("/habit/name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .into(),
        week_start: v
            .get("week_start")
            .and_then(Value::as_str)
            .unwrap_or("")
            .into(),
        ticks: v.get("ticks").and_then(Value::as_u64).unwrap_or(0),
        target: v
            .pointer("/habit/weekly_target")
            .and_then(Value::as_u64)
            .unwrap_or(0),
        met: v.get("met").and_then(Value::as_bool).unwrap_or(false),
    })
}

/// Seals for a backup (salts included: without them nothing can be proved).
pub fn backup_json(conn: &Connection) -> Result<Value> {
    Ok(seals(conn)?
        .iter()
        .map(|s| {
            json!({
                "notarization_id": s.notarization_id,
                "week_start": s.week_start.format("%Y-%m-%d").to_string(),
                "start_of_week": s.start_of_week,
                "leaves": s.leaves.iter().map(|l| json!({
                    "habit_id": l.habit_id,
                    "salt": to_hex(&l.salt),
                    "snapshot": notary::to_base64(&l.snapshot),
                })).collect::<Vec<_>>(),
            })
        })
        .collect::<Vec<_>>()
        .into())
}

/// Restore seals from a v5 backup, after habits and notarizations.
pub fn restore_json(tx: &rusqlite::Transaction<'_>, seals: &Value) -> Result<()> {
    tx.execute("DELETE FROM habit_seals", [])?;
    for s in seals.as_array().into_iter().flatten() {
        let id = s
            .get("notarization_id")
            .and_then(Value::as_i64)
            .context("seal without notarization")?;
        let week = s
            .get("week_start")
            .and_then(Value::as_str)
            .context("seal without week")?;
        let sow = s
            .get("start_of_week")
            .and_then(Value::as_str)
            .unwrap_or("monday");
        tx.execute(
            "INSERT INTO habit_seals (notarization_id, week_start, start_of_week) VALUES (?1,?2,?3)",
            params![id, week, sow],
        )?;
        for l in s
            .get("leaves")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let salt = from_hex32(l.get("salt").and_then(Value::as_str).unwrap_or(""))
                .context("seal leaf salt")?;
            let snapshot =
                notary::from_base64(l.get("snapshot").and_then(Value::as_str).unwrap_or(""))
                    .context("seal leaf snapshot")?;
            let habit = l.get("habit_id").and_then(Value::as_i64);
            let habit_exists = match habit {
                Some(h) => tx
                    .query_row("SELECT 1 FROM habits WHERE id=?1", [h], |_| Ok(()))
                    .optional()?
                    .is_some(),
                None => false,
            };
            tx.execute(
                "INSERT INTO habit_seal_leaves (notarization_id, habit_id, salt, snapshot) VALUES (?1,?2,?3,?4)",
                params![id, habit.filter(|_| habit_exists), &salt[..], snapshot],
            )?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::habit::HabitDraft;

    fn store() -> Store {
        Store::open(Connection::open_in_memory().unwrap()).unwrap()
    }

    /// Golden vector: the leaf formula is SHA-256(salt ‖ pad32(domain) ‖ SHA-256(snapshot)).
    #[test]
    fn leaf_golden_vector() {
        let salt = [7u8; 32];
        let l = leaf(&salt, b"{}");
        let mut pre = Vec::new();
        pre.extend_from_slice(&salt);
        pre.extend_from_slice(b"metis:habit:leaf:v1");
        pre.extend_from_slice(&[0u8; 13]);
        pre.extend_from_slice(&Sha256::digest(b"{}"));
        assert_eq!(l, <[u8; 32]>::from(Sha256::digest(&pre)));
        // Computed independently (Python hashlib).
        assert_eq!(
            to_hex(&l),
            "881723db127e689183a96a838cd9f7874cad908c6aa133cb5c48880ed771da00"
        );
    }

    #[test]
    fn seal_proof_round_trip_reveals_one_habit_only() {
        let mut s = store();
        let today = crate::store::today();
        let start = week_start(today, StartOfWeek::Monday);
        let a = s
            .add_habit(&HabitDraft {
                name: "Run".into(),
                weekly_target: 1,
                ..Default::default()
            })
            .unwrap();
        let b = s
            .add_habit(&HabitDraft {
                name: "Secret".into(),
                weekly_target: 3,
                ..Default::default()
            })
            .unwrap();
        s.set_habit_day(a, start, true, today).unwrap();
        let p = s
            .prepare_habit_seal(start, StartOfWeek::Monday, "undeployed", "ab")
            .unwrap();
        let (seal, n) = s.habit_seal(start).unwrap();
        assert_eq!(n.id, p.id);
        assert_eq!(seal.leaves.len(), 2);

        let proof = export_habit_proof(&seal, n, a).unwrap();
        let text = serde_json::to_string(&proof).unwrap();
        assert!(!text.contains("Secret"));
        let ok = notary::verify_offline(&ProofFile::parse(text.as_bytes()).unwrap()).unwrap();
        assert_eq!(ok.kind, notary::SnapshotKind::HabitWeek);
        assert!(ok.title.starts_with("Run, week of"), "{}", ok.title);
        assert_eq!(ok.commitment, p.commitment);

        // A changed tick no longer matches its leaf.
        let mut bad = proof.clone();
        let mut snap: Value = serde_json::from_slice(
            &notary::from_base64(&bad.habit.as_ref().unwrap().snapshot).unwrap(),
        )
        .unwrap();
        snap["ticks"] = 5.into();
        bad.habit.as_mut().unwrap().snapshot = notary::to_base64(&canonical_json(&snap));
        assert!(notary::verify_offline(&bad).is_err());

        // Changed after seal.
        assert_eq!(s.habit_changed_after_seal(&seal, a), Some(false));
        s.set_habit_day(a, start, false, today).unwrap();
        assert_eq!(s.habit_changed_after_seal(&seal, a), Some(true));
        assert_eq!(s.habit_changed_after_seal(&seal, b), Some(false));
    }

    #[test]
    fn seals_need_habits_and_a_started_week() {
        let mut s = store();
        let today = crate::store::today();
        let start = week_start(today, StartOfWeek::Monday);
        assert!(
            s.prepare_habit_seal(start, StartOfWeek::Monday, "undeployed", "ab")
                .is_err()
        );
        s.add_habit(&HabitDraft {
            name: "Run".into(),
            weekly_target: 1,
            ..Default::default()
        })
        .unwrap();
        assert!(
            s.prepare_habit_seal(
                start + chrono::Days::new(7),
                StartOfWeek::Monday,
                "undeployed",
                "ab"
            )
            .is_err()
        );
        assert!(
            s.prepare_habit_seal(
                start + chrono::Days::new(1),
                StartOfWeek::Monday,
                "undeployed",
                "ab"
            )
            .is_err()
        );
        assert!(
            s.prepare_habit_seal(start, StartOfWeek::Monday, "undeployed", "ab")
                .is_ok()
        );
    }

    #[test]
    fn seals_survive_a_backup() {
        let mut s = store();
        let today = crate::store::today();
        let start = week_start(today, StartOfWeek::Monday);
        let a = s
            .add_habit(&HabitDraft {
                name: "Run".into(),
                weekly_target: 1,
                ..Default::default()
            })
            .unwrap();
        s.prepare_habit_seal(start, StartOfWeek::Monday, "undeployed", "ab")
            .unwrap();
        let json = s.to_backup_json();
        let mut t = store();
        t.restore_from_json(&json).unwrap();
        let (seal, n) = t.habit_seal(start).unwrap();
        let proof = export_habit_proof(&seal, n, a).unwrap();
        assert!(notary::verify_offline(&proof).is_ok());
    }
}
