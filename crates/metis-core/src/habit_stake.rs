//! Habit stakes, the local side (`docs/HABITS.md` §9.4): which stake
//! belongs to which habit, and this computer's referee secret. The stake
//! itself (amounts, weeks, outcomes) lives in the stake contract and is read
//! back from the chain (`native::stake::view`).

use anyhow::{Context as _, Result, bail};
use rusqlite::{Connection, OptionalExtension as _, params};

use crate::notary::{from_hex32, to_hex};
use crate::store::{Id, Store, now_string};

pub fn migrate(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS habit_stakes (
            stake_id   TEXT PRIMARY KEY,
            habit_id   INTEGER REFERENCES habits(id) ON DELETE SET NULL,
            network    TEXT NOT NULL,
            contract   TEXT NOT NULL,
            tx_hash    TEXT,
            created_at TEXT NOT NULL
         );
         CREATE TABLE IF NOT EXISTS stake_referee (
            id     INTEGER PRIMARY KEY CHECK (id = 1),
            secret BLOB NOT NULL
         );",
    )?;
    Ok(())
}

/// A stake this computer made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalStake {
    pub stake_id: [u8; 32],
    pub habit_id: Option<Id>,
    pub network: String,
    pub contract: String,
    pub tx_hash: Option<String>,
}

impl Store {
    pub fn add_habit_stake(&mut self, s: &LocalStake) -> Result<()> {
        self.conn.execute(
            "INSERT INTO habit_stakes (stake_id, habit_id, network, contract, tx_hash, created_at)
             VALUES (?1,?2,?3,?4,?5,?6)",
            params![
                to_hex(&s.stake_id),
                s.habit_id,
                s.network,
                s.contract,
                s.tx_hash,
                now_string()
            ],
        )?;
        Ok(())
    }

    /// Stakes made here on `network`, newest first.
    pub fn habit_stakes(&self, network: &str) -> Result<Vec<LocalStake>> {
        let mut st = self.conn.prepare(
            "SELECT stake_id, habit_id, network, contract, tx_hash FROM habit_stakes
             WHERE network=?1 ORDER BY created_at DESC",
        )?;
        let rows = st
            .query_map([network], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<(String, Option<Id>, String, String, Option<String>)>>>(
            )?;
        rows.into_iter()
            .map(|(id, habit_id, network, contract, tx_hash)| {
                Ok(LocalStake {
                    stake_id: from_hex32(&id)?,
                    habit_id,
                    network,
                    contract,
                    tx_hash,
                })
            })
            .collect()
    }

    /// This computer's referee secret, made on first use (32 random bytes;
    /// a guessable secret would let anyone settle as the referee).
    pub fn referee_secret(&mut self) -> Result<[u8; 32]> {
        let existing: Option<Vec<u8>> = self
            .conn
            .query_row("SELECT secret FROM stake_referee WHERE id=1", [], |r| {
                r.get(0)
            })
            .optional()?;
        if let Some(v) = existing {
            return v.try_into().ok().context("damaged referee secret");
        }
        let secret = crate::notary::new_salt()?;
        if secret == [0u8; 32] {
            bail!("the random generator returned zeros");
        }
        self.conn.execute(
            "INSERT INTO stake_referee (id, secret) VALUES (1, ?1)",
            [&secret[..]],
        )?;
        Ok(secret)
    }
}

/// Stake records and the referee secret for a backup (the secret is needed
/// to settle the weeks this computer referees).
pub fn backup_json(conn: &Connection) -> Result<serde_json::Value> {
    let mut st = conn.prepare(
        "SELECT stake_id, habit_id, network, contract, tx_hash, created_at FROM habit_stakes ORDER BY created_at",
    )?;
    let stakes = st
        .query_map([], |r| {
            Ok(serde_json::json!({
                "stake_id": r.get::<_, String>(0)?, "habit_id": r.get::<_, Option<Id>>(1)?,
                "network": r.get::<_, String>(2)?, "contract": r.get::<_, String>(3)?,
                "tx_hash": r.get::<_, Option<String>>(4)?, "created_at": r.get::<_, String>(5)?,
            }))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let secret: Option<Vec<u8>> = conn
        .query_row("SELECT secret FROM stake_referee WHERE id=1", [], |r| {
            r.get(0)
        })
        .optional()?;
    Ok(serde_json::json!({ "stakes": stakes, "referee_secret": secret.map(|s| to_hex(&s)) }))
}

/// Restore from a v5 backup, after habits.
pub fn restore_json(tx: &rusqlite::Transaction<'_>, v: &serde_json::Value) -> Result<()> {
    tx.execute("DELETE FROM habit_stakes", [])?;
    for s in v
        .get("stakes")
        .and_then(|x| x.as_array())
        .into_iter()
        .flatten()
    {
        let str_of = |k: &str| s.get(k).and_then(|x| x.as_str()).map(String::from);
        let habit = s.get("habit_id").and_then(|x| x.as_i64()).filter(|h| {
            tx.query_row("SELECT 1 FROM habits WHERE id=?1", [h], |_| Ok(()))
                .optional()
                .ok()
                .flatten()
                .is_some()
        });
        tx.execute(
            "INSERT OR IGNORE INTO habit_stakes (stake_id, habit_id, network, contract, tx_hash, created_at)
             VALUES (?1,?2,?3,?4,?5,?6)",
            params![
                str_of("stake_id").context("stake without id")?,
                habit,
                str_of("network").unwrap_or_default(),
                str_of("contract").unwrap_or_default(),
                str_of("tx_hash"),
                str_of("created_at").unwrap_or_else(now_string)
            ],
        )?;
    }
    if let Some(secret) = v.get("referee_secret").and_then(|x| x.as_str()) {
        let secret = from_hex32(secret).context("damaged referee secret in the backup")?;
        tx.execute(
            "INSERT OR REPLACE INTO stake_referee (id, secret) VALUES (1, ?1)",
            [&secret[..]],
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn referee_secret_is_made_once_and_stakes_are_listed() {
        let mut s = Store::open(Connection::open_in_memory().unwrap()).unwrap();
        let a = s.referee_secret().unwrap();
        assert_eq!(s.referee_secret().unwrap(), a);
        assert_ne!(a, [0u8; 32]);
        let st = LocalStake {
            stake_id: [5; 32],
            habit_id: None,
            network: "undeployed".into(),
            contract: "ab".into(),
            tx_hash: Some("cd".into()),
        };
        s.add_habit_stake(&st).unwrap();
        assert_eq!(s.habit_stakes("undeployed").unwrap(), vec![st.clone()]);
        assert!(s.habit_stakes("preview").unwrap().is_empty());

        // Both survive a backup.
        let json = s.to_backup_json();
        let mut t = Store::open(Connection::open_in_memory().unwrap()).unwrap();
        t.restore_from_json(&json).unwrap();
        assert_eq!(t.habit_stakes("undeployed").unwrap(), vec![st]);
        assert_eq!(t.referee_secret().unwrap(), a);
    }
}
