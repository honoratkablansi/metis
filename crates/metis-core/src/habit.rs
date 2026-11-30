//! Habits (`docs/HABITS.md`): things to do N days a week, ticked per day.
//!
//! Stored in `habits` and `habit_checks`, cached in [`Store`] like the rest of
//! the data, every change written through. Habits are separate from tasks:
//! they never count towards task goals, streaks or notarizations.

use std::collections::{BTreeSet, HashMap};

use anyhow::{Result, bail};
use chrono::{Datelike as _, Days, NaiveDate};
use rusqlite::{Connection, params};

use crate::settings::StartOfWeek;
use crate::store::{Id, Store, now_string};

const DAY_FMT: &str = "%Y-%m-%d";

#[derive(Clone, Debug, PartialEq)]
pub struct Habit {
    pub id: Id,
    /// `None`: a global habit.
    pub project_id: Option<Id>,
    pub name: String,
    pub emoji: String,
    pub color: String,
    /// Days per week, 1..=7.
    pub weekly_target: u8,
    pub child_order: i64,
    pub is_archived: bool,
    pub added_at: String,
    /// Set the first time a week is shared with a team (`habit.week`).
    pub share_uuid: Option<String>,
}

/// The editable fields of a habit.
#[derive(Clone, Debug, Default)]
pub struct HabitDraft {
    pub name: String,
    pub emoji: String,
    pub color: String,
    pub weekly_target: u8,
    pub project_id: Option<Id>,
}

/// Ticked days per habit.
pub type Checks = HashMap<Id, BTreeSet<NaiveDate>>;

/// First day of the week containing `day`.
pub fn week_start(day: NaiveDate, sow: StartOfWeek) -> NaiveDate {
    let back = match sow {
        StartOfWeek::Monday => day.weekday().num_days_from_monday(),
        StartOfWeek::Sunday => day.weekday().num_days_from_sunday(),
    };
    day - Days::new(back as u64)
}

/// The seven days of the week starting at `start`.
pub fn week_days(start: NaiveDate) -> [NaiveDate; 7] {
    std::array::from_fn(|i| start + Days::new(i as u64))
}

pub fn migrate(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS habits (
            id            INTEGER PRIMARY KEY,
            project_id    INTEGER REFERENCES projects(id) ON DELETE SET NULL,
            name          TEXT NOT NULL,
            emoji         TEXT NOT NULL DEFAULT '',
            color         TEXT NOT NULL DEFAULT '',
            weekly_target INTEGER NOT NULL DEFAULT 7 CHECK (weekly_target BETWEEN 1 AND 7),
            child_order   INTEGER NOT NULL DEFAULT 0,
            is_archived   INTEGER NOT NULL DEFAULT 0,
            added_at      TEXT NOT NULL
         );
         CREATE TABLE IF NOT EXISTS habit_checks (
            habit_id INTEGER NOT NULL REFERENCES habits(id) ON DELETE CASCADE,
            day      TEXT NOT NULL,
            PRIMARY KEY (habit_id, day)
         );",
    )?;
    let has_share: bool = conn
        .prepare("SELECT 1 FROM pragma_table_info('habits') WHERE name='share_uuid'")?
        .exists([])?;
    if !has_share {
        conn.execute("ALTER TABLE habits ADD COLUMN share_uuid TEXT", [])?;
    }
    Ok(())
}

pub fn load(conn: &Connection) -> Result<(Vec<Habit>, Checks)> {
    let mut stmt = conn.prepare(
        "SELECT id,project_id,name,emoji,color,weekly_target,child_order,is_archived,added_at,share_uuid
         FROM habits ORDER BY child_order, id",
    )?;
    let habits = stmt
        .query_map([], |r| {
            Ok(Habit {
                id: r.get(0)?,
                project_id: r.get(1)?,
                name: r.get(2)?,
                emoji: r.get(3)?,
                color: r.get(4)?,
                weekly_target: r.get::<_, i64>(5)?.clamp(1, 7) as u8,
                child_order: r.get(6)?,
                is_archived: r.get(7)?,
                added_at: r.get(8)?,
                share_uuid: r.get(9)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    drop(stmt);
    let mut stmt = conn.prepare("SELECT habit_id, day FROM habit_checks")?;
    let mut checks = Checks::new();
    for row in stmt.query_map([], |r| Ok((r.get::<_, Id>(0)?, r.get::<_, String>(1)?)))? {
        let (id, day) = row?;
        if let Ok(d) = NaiveDate::parse_from_str(&day, DAY_FMT) {
            checks.entry(id).or_default().insert(d);
        }
    }
    Ok((habits, checks))
}

/// Habits and checks for a backup (`version` ≥ 5).
pub fn backup_json(store: &Store) -> (serde_json::Value, serde_json::Value) {
    let habits = store
        .habits
        .iter()
        .map(|h| {
            serde_json::json!({
                "id": h.id, "project_id": h.project_id, "name": h.name, "emoji": h.emoji,
                "color": h.color, "weekly_target": h.weekly_target, "child_order": h.child_order,
                "is_archived": h.is_archived, "added_at": h.added_at,
                "share_uuid": h.share_uuid,
            })
        })
        .collect::<Vec<_>>();
    let mut checks = store
        .habit_checks
        .iter()
        .flat_map(|(id, days)| {
            days.iter().map(
                move |d| serde_json::json!({"habit_id": id, "day": d.format(DAY_FMT).to_string()}),
            )
        })
        .collect::<Vec<_>>();
    checks.sort_by_key(|c| c.to_string());
    (habits.into(), checks.into())
}

/// What restoring habits did with entries that didn't fit.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct RestoreReport {
    /// Habits whose project isn't in the backup (made global).
    pub unlinked: usize,
    /// Checks of a habit that isn't in the backup, or with a bad date (skipped).
    pub skipped_checks: usize,
}

/// Replace habits with the ones in a v5 backup. `project_ids` are the
/// projects being restored. Runs inside the restore transaction.
pub fn restore_json(
    tx: &rusqlite::Transaction<'_>,
    json: &serde_json::Value,
    project_ids: &BTreeSet<Id>,
) -> Result<RestoreReport> {
    let arr = |k: &str| {
        json.get(k)
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default()
    };
    let mut report = RestoreReport::default();
    tx.execute("DELETE FROM habit_checks", [])?;
    tx.execute("DELETE FROM habits", [])?;
    let mut ids = BTreeSet::new();
    for h in arr("habits") {
        let Some(id) = h.get("id").and_then(|v| v.as_i64()) else {
            bail!("a habit without id");
        };
        let name = h.get("name").and_then(|v| v.as_str()).unwrap_or("").trim();
        if name.is_empty() {
            bail!("habit {id} has no name");
        }
        let mut project = h.get("project_id").and_then(|v| v.as_i64());
        if project.is_some_and(|p| !project_ids.contains(&p)) {
            project = None;
            report.unlinked += 1;
        }
        let s = |k: &str| h.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
        tx.execute(
            "INSERT INTO habits (id,project_id,name,emoji,color,weekly_target,child_order,is_archived,added_at,share_uuid)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",
            params![
                id,
                project,
                name,
                s("emoji"),
                s("color"),
                h.get("weekly_target").and_then(|v| v.as_i64()).unwrap_or(7).clamp(1, 7),
                h.get("child_order").and_then(|v| v.as_i64()).unwrap_or(0),
                h.get("is_archived").and_then(|v| v.as_bool()).unwrap_or(false),
                h.get("added_at")
                    .and_then(|v| v.as_str())
                    .map(String::from)
                    .unwrap_or_else(now_string),
                h.get("share_uuid").and_then(|v| v.as_str()),
            ],
        )?;
        ids.insert(id);
    }
    for c in arr("habit_checks") {
        let id = c.get("habit_id").and_then(|v| v.as_i64());
        let day = c
            .get("day")
            .and_then(|v| v.as_str())
            .and_then(|d| NaiveDate::parse_from_str(d, DAY_FMT).ok());
        match (id, day) {
            (Some(id), Some(day)) if ids.contains(&id) => {
                tx.execute(
                    "INSERT OR IGNORE INTO habit_checks (habit_id, day) VALUES (?1, ?2)",
                    params![id, day.format(DAY_FMT).to_string()],
                )?;
            }
            _ => report.skipped_checks += 1,
        }
    }
    Ok(report)
}

impl Store {
    pub fn habit(&self, id: Id) -> Option<&Habit> {
        self.habits.iter().find(|h| h.id == id)
    }

    /// Habits to show: not archived, and not in an archived project.
    pub fn active_habits(&self) -> impl Iterator<Item = &Habit> {
        self.habits.iter().filter(|h| {
            !h.is_archived
                && h.project_id
                    .and_then(|p| self.projects.iter().find(|x| x.id == p))
                    .is_none_or(|p| !p.is_archived)
        })
    }

    pub fn add_habit(&mut self, draft: &HabitDraft) -> Result<Id> {
        let name = draft.name.trim();
        if name.is_empty() {
            bail!("a habit needs a name");
        }
        let order = self
            .habits
            .iter()
            .map(|h| h.child_order)
            .max()
            .unwrap_or(-1)
            + 1;
        self.conn.execute(
            "INSERT INTO habits (project_id,name,emoji,color,weekly_target,child_order,added_at)
             VALUES (?1,?2,?3,?4,?5,?6,?7)",
            params![
                draft.project_id,
                name,
                draft.emoji,
                draft.color,
                draft.weekly_target.clamp(1, 7),
                order,
                now_string()
            ],
        )?;
        let id = self.conn.last_insert_rowid();
        self.reload_habits()?;
        Ok(id)
    }

    pub fn update_habit(&mut self, id: Id, draft: &HabitDraft) -> Result<()> {
        let name = draft.name.trim();
        if name.is_empty() {
            bail!("a habit needs a name");
        }
        self.conn.execute(
            "UPDATE habits SET project_id=?2, name=?3, emoji=?4, color=?5, weekly_target=?6 WHERE id=?1",
            params![
                id,
                draft.project_id,
                name,
                draft.emoji,
                draft.color,
                draft.weekly_target.clamp(1, 7)
            ],
        )?;
        self.reload_habits()
    }

    pub fn set_habit_project(&mut self, id: Id, project: Option<Id>) -> Result<()> {
        self.conn.execute(
            "UPDATE habits SET project_id=?2 WHERE id=?1",
            params![id, project],
        )?;
        self.reload_habits()
    }

    pub fn set_habit_archived(&mut self, id: Id, archived: bool) -> Result<()> {
        self.conn.execute(
            "UPDATE habits SET is_archived=?2 WHERE id=?1",
            params![id, archived],
        )?;
        self.reload_habits()
    }

    /// Delete a habit and its ticks.
    pub fn delete_habit(&mut self, id: Id) -> Result<()> {
        self.conn.execute("DELETE FROM habits WHERE id=?1", [id])?;
        self.reload_habits()
    }

    /// Move `id` to just before `before` (or to the end), renumbering densely.
    pub fn move_habit(&mut self, id: Id, before: Option<Id>) -> Result<()> {
        let mut order: Vec<Id> = self
            .habits
            .iter()
            .map(|h| h.id)
            .filter(|&h| h != id)
            .collect();
        let at = before
            .and_then(|b| order.iter().position(|&h| h == b))
            .unwrap_or(order.len());
        order.insert(at, id);
        let tx = self.conn.transaction()?;
        for (n, h) in order.iter().enumerate() {
            tx.execute(
                "UPDATE habits SET child_order=?2 WHERE id=?1",
                params![h, n as i64],
            )?;
        }
        tx.commit()?;
        self.reload_habits()
    }

    pub fn habit_checked(&self, id: Id, day: NaiveDate) -> bool {
        self.habit_checks.get(&id).is_some_and(|d| d.contains(&day))
    }

    /// Tick or untick `day`. Future days (after `today`) are refused.
    /// Returns whether the day is ticked afterwards.
    pub fn toggle_habit_day(&mut self, id: Id, day: NaiveDate, today: NaiveDate) -> Result<bool> {
        let checked = self.habit_checked(id, day);
        self.set_habit_day(id, day, !checked, today)?;
        Ok(!checked)
    }

    pub fn set_habit_day(
        &mut self,
        id: Id,
        day: NaiveDate,
        checked: bool,
        today: NaiveDate,
    ) -> Result<()> {
        if self.habit(id).is_none() {
            bail!("no habit {id}");
        }
        let key = day.format(DAY_FMT).to_string();
        if checked {
            if day > today {
                bail!("can't tick a day in the future");
            }
            self.conn.execute(
                "INSERT OR IGNORE INTO habit_checks (habit_id, day) VALUES (?1, ?2)",
                params![id, key],
            )?;
            self.habit_checks.entry(id).or_default().insert(day);
        } else {
            self.conn.execute(
                "DELETE FROM habit_checks WHERE habit_id=?1 AND day=?2",
                params![id, key],
            )?;
            if let Some(days) = self.habit_checks.get_mut(&id) {
                days.remove(&day);
            }
        }
        Ok(())
    }

    /// Ticks in the week starting at `start`.
    pub fn habit_week_count(&self, id: Id, start: NaiveDate) -> usize {
        let end = start + Days::new(6);
        self.habit_checks
            .get(&id)
            .map_or(0, |d| d.range(start..=end).count())
    }

    pub fn habit_week_met(&self, id: Id, start: NaiveDate) -> bool {
        self.habit(id)
            .is_some_and(|h| self.habit_week_count(id, start) >= h.weekly_target as usize)
    }

    /// Consecutive weeks meeting the target, ending with the current week if
    /// it's already met, otherwise with last week. A week that isn't over
    /// never breaks the streak.
    pub fn habit_streak(&self, id: Id, today: NaiveDate, sow: StartOfWeek) -> usize {
        let Some(first) = self.habit_checks.get(&id).and_then(|d| d.first().copied()) else {
            return 0;
        };
        let mut week = week_start(today, sow);
        if !self.habit_week_met(id, week) {
            week = week - Days::new(7);
        }
        let mut n = 0;
        while week + Days::new(6) >= first && self.habit_week_met(id, week) {
            n += 1;
            week = week - Days::new(7);
        }
        n
    }

    /// The longest run of met weeks in the habit's history.
    pub fn habit_best_streak(&self, id: Id, sow: StartOfWeek) -> usize {
        let Some(days) = self.habit_checks.get(&id) else {
            return 0;
        };
        let (Some(first), Some(last)) = (days.first(), days.last()) else {
            return 0;
        };
        let mut week = week_start(*first, sow);
        let (mut best, mut run) = (0, 0);
        while week <= *last {
            if self.habit_week_met(id, week) {
                run += 1;
                best = best.max(run);
            } else {
                run = 0;
            }
            week = week + Days::new(7);
        }
        best
    }

    /// Active habits that met their target in the week starting at `start`,
    /// and how many active habits there are.
    pub fn habits_on_track(&self, start: NaiveDate) -> (usize, usize) {
        let active: Vec<Id> = self.active_habits().map(|h| h.id).collect();
        let met = active
            .iter()
            .filter(|&&h| self.habit_week_met(h, start))
            .count();
        (met, active.len())
    }

    /// Active habits still short of their target this week (the sidebar count).
    pub fn habits_short(&self, today: NaiveDate, sow: StartOfWeek) -> usize {
        let (met, total) = self.habits_on_track(week_start(today, sow));
        total - met
    }

    /// The habit's share id for team events, made on first use.
    pub fn habit_share_uuid(&mut self, id: Id) -> Result<String> {
        if let Some(u) = self.habit(id).and_then(|h| h.share_uuid.clone()) {
            return Ok(u);
        }
        let u = uuid::Uuid::new_v4().to_string();
        self.conn.execute(
            "UPDATE habits SET share_uuid=?2 WHERE id=?1",
            params![id, u],
        )?;
        self.reload_habits()?;
        Ok(u)
    }

    pub fn reload_habits(&mut self) -> Result<()> {
        let (habits, checks) = load(&self.conn)?;
        self.habits = habits;
        self.habit_checks = checks;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> Store {
        Store::open(Connection::open_in_memory().unwrap()).unwrap()
    }

    fn d(s: &str) -> NaiveDate {
        NaiveDate::parse_from_str(s, DAY_FMT).unwrap()
    }

    fn habit(s: &mut Store, target: u8) -> Id {
        s.add_habit(&HabitDraft {
            name: "Run".into(),
            weekly_target: target,
            ..Default::default()
        })
        .unwrap()
    }

    // 2026-11-16 is a Monday, 2026-11-15 a Sunday.
    const TODAY: &str = "2026-11-20"; // Friday

    #[test]
    fn week_start_follows_the_setting() {
        assert_eq!(
            week_start(d("2026-11-20"), StartOfWeek::Monday),
            d("2026-11-16")
        );
        assert_eq!(
            week_start(d("2026-11-20"), StartOfWeek::Sunday),
            d("2026-11-15")
        );
        assert_eq!(
            week_start(d("2026-11-15"), StartOfWeek::Monday),
            d("2026-11-09")
        );
        assert_eq!(
            week_start(d("2026-11-15"), StartOfWeek::Sunday),
            d("2026-11-15")
        );
        assert_eq!(week_days(d("2026-11-16"))[6], d("2026-11-22"));
    }

    #[test]
    fn toggling_twice_leaves_no_tick() {
        let mut s = store();
        let h = habit(&mut s, 3);
        assert!(s.toggle_habit_day(h, d("2026-11-18"), d(TODAY)).unwrap());
        assert!(s.habit_checked(h, d("2026-11-18")));
        assert!(!s.toggle_habit_day(h, d("2026-11-18"), d(TODAY)).unwrap());
        assert!(!s.habit_checked(h, d("2026-11-18")));
        s.reload_habits().unwrap();
        assert_eq!(s.habit_week_count(h, d("2026-11-16")), 0);
    }

    #[test]
    fn future_days_are_refused_and_past_days_allowed() {
        let mut s = store();
        let h = habit(&mut s, 3);
        assert!(s.toggle_habit_day(h, d("2026-11-21"), d(TODAY)).is_err());
        assert!(!s.habit_checked(h, d("2026-11-21")));
        // Before the habit existed: catching up with history is allowed.
        s.toggle_habit_day(h, d("2025-01-01"), d(TODAY)).unwrap();
        s.toggle_habit_day(h, d(TODAY), d(TODAY)).unwrap();
        s.reload_habits().unwrap();
        assert!(s.habit_checked(h, d("2025-01-01")) && s.habit_checked(h, d(TODAY)));
    }

    #[test]
    fn names_are_required_and_targets_clamped() {
        let mut s = store();
        assert!(s.add_habit(&HabitDraft::default()).is_err());
        let h = s
            .add_habit(&HabitDraft {
                name: " Read ".into(),
                weekly_target: 12,
                ..Default::default()
            })
            .unwrap();
        assert_eq!(s.habit(h).unwrap().name, "Read");
        assert_eq!(s.habit(h).unwrap().weekly_target, 7);
        s.update_habit(
            h,
            &HabitDraft {
                name: "Read".into(),
                weekly_target: 0,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(s.habit(h).unwrap().weekly_target, 1);
    }

    fn tick(s: &mut Store, h: Id, days: &[&str]) {
        for day in days {
            s.set_habit_day(h, d(day), true, d(TODAY)).unwrap();
        }
    }

    #[test]
    fn streak_counts_met_weeks_and_ignores_the_unfinished_one() {
        let mut s = store();
        let h = habit(&mut s, 2);
        let mon = StartOfWeek::Monday;
        // Weeks (Mon start): Oct 26, Nov 2, Nov 9 met; Nov 16 (current) has 1.
        tick(
            &mut s,
            h,
            &[
                "2026-10-26",
                "2026-10-28",
                "2026-11-03",
                "2026-11-08",
                "2026-11-10",
                "2026-11-11",
                "2026-11-17",
            ],
        );
        assert_eq!(s.habit_streak(h, d(TODAY), mon), 3);
        // Meeting the current week extends it.
        tick(&mut s, h, &["2026-11-19"]);
        assert_eq!(s.habit_streak(h, d(TODAY), mon), 4);
        assert_eq!(s.habit_best_streak(h, mon), 4);
        // A missed week breaks it.
        s.set_habit_day(h, d("2026-11-10"), false, d(TODAY))
            .unwrap();
        assert_eq!(s.habit_streak(h, d(TODAY), mon), 1);
        assert_eq!(s.habit_best_streak(h, mon), 2);
    }

    #[test]
    fn streak_depends_on_the_start_of_the_week() {
        let mut s = store();
        let h = habit(&mut s, 2);
        // Sun Nov 8 + Mon Nov 9: same week if weeks start on Sunday, not on Monday.
        tick(&mut s, h, &["2026-11-08", "2026-11-09"]);
        assert_eq!(s.habit_week_count(h, d("2026-11-08")), 2);
        // Sunday start: the Nov 15 week isn't met yet, the Nov 8 week is.
        assert_eq!(s.habit_streak(h, d(TODAY), StartOfWeek::Sunday), 1);
        // Monday start: one tick in the Nov 2 week, one in the Nov 9 week.
        assert_eq!(s.habit_streak(h, d(TODAY), StartOfWeek::Monday), 0);
    }

    #[test]
    fn target_change_applies_to_past_weeks() {
        let mut s = store();
        let h = habit(&mut s, 3);
        tick(&mut s, h, &["2026-11-09", "2026-11-10"]);
        assert_eq!(s.habit_streak(h, d(TODAY), StartOfWeek::Monday), 0);
        s.update_habit(
            h,
            &HabitDraft {
                name: "Run".into(),
                weekly_target: 2,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(s.habit_streak(h, d(TODAY), StartOfWeek::Monday), 1);
    }

    #[test]
    fn deleting_a_project_keeps_its_habits_global() {
        let mut s = store();
        let p = s.add_project("Health", "", "red").unwrap();
        let h = s
            .add_habit(&HabitDraft {
                name: "Walk".into(),
                weekly_target: 5,
                project_id: Some(p),
                ..Default::default()
            })
            .unwrap();
        tick(&mut s, h, &["2026-11-17"]);
        s.conn
            .execute("DELETE FROM projects WHERE id=?1", [p])
            .unwrap();
        s.reload_habits().unwrap();
        assert_eq!(s.habit(h).unwrap().project_id, None);
        assert!(s.habit_checked(h, d("2026-11-17")));
    }

    #[test]
    fn archived_habits_and_projects_are_hidden() {
        let mut s = store();
        let p = s.add_project("Health", "", "red").unwrap();
        let a = habit(&mut s, 3);
        let b = s
            .add_habit(&HabitDraft {
                name: "Walk".into(),
                weekly_target: 5,
                project_id: Some(p),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(s.active_habits().count(), 2);
        s.set_habit_archived(a, true).unwrap();
        assert_eq!(s.active_habits().map(|h| h.id).collect::<Vec<_>>(), vec![b]);
        s.conn
            .execute("UPDATE projects SET is_archived=1 WHERE id=?1", [p])
            .unwrap();
        s.reload().unwrap();
        assert_eq!(s.active_habits().count(), 0);
    }

    #[test]
    fn deleting_a_habit_deletes_its_ticks_and_order_is_dense() {
        let mut s = store();
        let a = habit(&mut s, 3);
        let b = habit(&mut s, 3);
        let c = habit(&mut s, 3);
        s.move_habit(c, Some(a)).unwrap();
        assert_eq!(
            s.habits.iter().map(|h| h.id).collect::<Vec<_>>(),
            vec![c, a, b]
        );
        tick(&mut s, a, &["2026-11-17"]);
        s.delete_habit(a).unwrap();
        let n: i64 = s
            .conn
            .query_row("SELECT COUNT(*) FROM habit_checks", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 0);
        assert!(s.habit_checks.get(&a).is_none_or(|d| d.is_empty()));
    }

    #[test]
    fn backup_v5_round_trip_and_older_backups_keep_habits() {
        let mut s = store();
        let p = s.add_project("Health", "", "red").unwrap();
        let h = s
            .add_habit(&HabitDraft {
                name: "Walk".into(),
                emoji: "🚶".into(),
                weekly_target: 4,
                project_id: Some(p),
                ..Default::default()
            })
            .unwrap();
        tick(&mut s, h, &["2026-11-17", "2026-11-18"]);
        let json = s.to_backup_json();
        assert_eq!(json["version"], 5);

        let mut t = store();
        habit(&mut t, 1);
        t.restore_from_json(&json).unwrap();
        assert_eq!(t.habits.len(), 1);
        assert_eq!(t.habits[0], s.habits[0]);
        assert_eq!(t.habit_checks, s.habit_checks);

        // A v4 backup has no habits: existing ones stay, made global.
        let mut old = json.clone();
        old["version"] = 4.into();
        old.as_object_mut().unwrap().remove("habits");
        t.restore_from_json(&old).unwrap();
        assert_eq!(t.habits.len(), 1);
        assert_eq!(t.habits[0].project_id, None);
        assert_eq!(t.habit_week_count(h, d("2026-11-16")), 2);
    }

    #[test]
    fn restore_reports_orphans_instead_of_failing() {
        let mut s = store();
        let mut json = s.to_backup_json();
        json["habits"] =
            serde_json::json!([{"id": 7, "name": "Read", "project_id": 999, "weekly_target": 3}]);
        json["habit_checks"] = serde_json::json!([
            {"habit_id": 7, "day": "2026-11-17"},
            {"habit_id": 8, "day": "2026-11-17"},
            {"habit_id": 7, "day": "not a day"}
        ]);
        s.restore_from_json(&json).unwrap();
        assert_eq!(s.habit(7).unwrap().project_id, None);
        assert_eq!(s.habit_checks[&7].len(), 1);
        // A habit without a name is refused, and nothing changes.
        json["habits"] = serde_json::json!([{"id": 7, "name": " "}]);
        assert!(s.restore_from_json(&json).is_err());
        assert_eq!(s.habit(7).unwrap().name, "Read");
    }

    #[test]
    fn clearing_everything_removes_habits() {
        let mut s = store();
        let h = habit(&mut s, 3);
        tick(&mut s, h, &["2026-11-17"]);
        s.clear_all().unwrap();
        assert!(s.habits.is_empty() && s.habit_checks.is_empty());
    }
}
