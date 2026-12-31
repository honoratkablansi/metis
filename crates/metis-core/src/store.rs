//! Local data store.
//!
//! Object model: projects (nestable), sections,
//! items (tasks, nestable as subtasks), labels and reminders. Everything lives
//! in a single SQLite file; the whole dataset is cached in memory and every
//! mutation is written through immediately.

use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, bail};
use chrono::{Duration, Local, NaiveDate, NaiveDateTime, NaiveTime};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

pub type Id = i64;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ViewStyle {
    #[default]
    List,
    Board,
}

impl ViewStyle {
    fn as_str(self) -> &'static str {
        match self {
            ViewStyle::List => "list",
            ViewStyle::Board => "board",
        }
    }

    fn parse(s: &str) -> Self {
        if s == "board" {
            ViewStyle::Board
        } else {
            ViewStyle::List
        }
    }
}

#[derive(Clone, Debug)]
pub struct Project {
    pub id: Id,
    pub name: String,
    pub description: String,
    pub color: String,
    pub emoji: String,
    pub parent_id: Option<Id>,
    pub child_order: i64,
    pub is_inbox: bool,
    pub is_favorite: bool,
    pub is_archived: bool,
    pub collapsed: bool,
    pub view_style: ViewStyle,
}

#[derive(Clone, Debug)]
pub struct Section {
    pub id: Id,
    pub project_id: Id,
    pub name: String,
    pub section_order: i64,
    pub collapsed: bool,
}

#[derive(Clone, Debug)]
pub struct Item {
    pub id: Id,
    pub project_id: Id,
    pub section_id: Option<Id>,
    pub parent_id: Option<Id>,
    pub content: String,
    pub description: String,
    /// 1 (highest) – 4 (none).
    pub priority: u8,
    pub due: Option<NaiveDate>,
    /// Optional time of day for `due`.
    pub due_time: Option<NaiveTime>,
    pub pinned: bool,
    pub checked: bool,
    pub completed_at: Option<String>,
    pub added_at: String,
    pub child_order: i64,
    pub labels: Vec<Id>,
    /// Latest acceptable completion date ("Deadline").
    pub deadline: Option<NaiveDate>,
}

/// A local file attached to a task (path only; the file is not copied).
#[derive(Clone, Debug)]
pub struct Attachment {
    pub id: Id,
    pub item_id: Id,
    pub path: String,
}

impl Item {
    pub fn due_datetime(&self) -> Option<NaiveDateTime> {
        Some(self.due?.and_time(self.due_time?))
    }

    pub fn completed_date(&self) -> Option<NaiveDate> {
        let s = self.completed_at.as_deref()?;
        NaiveDate::parse_from_str(s.get(..10)?, "%Y-%m-%d").ok()
    }
}

#[derive(Clone, Debug)]
pub struct Label {
    pub id: Id,
    pub name: String,
    pub color: String,
}

#[derive(Clone, Debug)]
pub struct Reminder {
    pub id: Id,
    pub item_id: Id,
    pub remind_at: NaiveDateTime,
    pub fired: bool,
}

/// Where a notarization stands (`docs/NOTARIZE.md` §5).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NotarizationStatus {
    /// Commitment computed and stored, not sent yet.
    #[default]
    Pending,
    Submitted,
    Confirmed,
    Failed,
}

impl NotarizationStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            NotarizationStatus::Pending => "pending",
            NotarizationStatus::Submitted => "submitted",
            NotarizationStatus::Confirmed => "confirmed",
            NotarizationStatus::Failed => "failed",
        }
    }

    /// Unknown values read as `Pending`, so the row can be checked again.
    pub fn parse(s: &str) -> Self {
        match s {
            "submitted" => NotarizationStatus::Submitted,
            "confirmed" => NotarizationStatus::Confirmed,
            "failed" => NotarizationStatus::Failed,
            _ => NotarizationStatus::Pending,
        }
    }
}

/// A snapshot of a task or project and its commitment. The snapshot bytes
/// and the salt are kept exactly: without them no proof can be produced.
#[derive(Clone, Debug)]
pub struct Notarization {
    pub id: Id,
    /// Cleared when the task is deleted; the notarization stays valid.
    pub item_id: Option<Id>,
    pub project_id: Option<Id>,
    /// Exact canonical `metis.snapshot.v1` bytes.
    pub snapshot: Vec<u8>,
    /// Secret.
    pub salt: [u8; 32],
    pub commitment: [u8; 32],
    pub network: String,
    /// Empty until a contract is known.
    pub contract_address: String,
    pub status: NotarizationStatus,
    pub tx_hash: Option<String>,
    pub block_height: Option<i64>,
    pub block_time_ms: Option<i64>,
    pub error: Option<String>,
    pub created_at: String,
}

/// Arguments for [`Store::add_notarization`]. The row starts as `pending`.
pub struct NewNotarization<'a> {
    pub item_id: Option<Id>,
    pub project_id: Option<Id>,
    pub snapshot: &'a [u8],
    pub salt: &'a [u8; 32],
    pub commitment: &'a [u8; 32],
    pub network: &'a str,
    pub contract_address: &'a str,
}

/// Transaction details recorded once a notarization is sent or confirmed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NotarizationTx {
    pub tx_hash: Option<String>,
    pub block_height: Option<i64>,
    pub block_time_ms: Option<i64>,
}

/// A reminder that is due now.
#[derive(Clone, Debug, PartialEq)]
pub enum DueReminder {
    /// An explicit reminder row.
    Explicit { reminder_id: Id, item_id: Id },
    /// "Automatic reminders": derived from the task's due date and time.
    Automatic { item_id: Id, due: NaiveDateTime },
}

impl DueReminder {
    pub fn item_id(&self) -> Id {
        match self {
            DueReminder::Explicit { item_id, .. } | DueReminder::Automatic { item_id, .. } => {
                *item_id
            }
        }
    }
}

/// Arguments for [`Store::add_item`].
pub struct NewItem<'a> {
    pub project_id: Id,
    pub section_id: Option<Id>,
    pub parent_id: Option<Id>,
    pub content: &'a str,
    pub priority: u8,
    pub due: Option<NaiveDate>,
    pub due_time: Option<NaiveTime>,
    pub labels: &'a [Id],
    /// Insert before existing siblings ("New Task Position: Start").
    pub at_start: bool,
}

#[cfg(test)]
impl<'a> NewItem<'a> {
    pub fn new(project_id: Id, content: &'a str) -> Self {
        Self {
            project_id,
            section_id: None,
            parent_id: None,
            content,
            priority: 4,
            due: None,
            due_time: None,
            labels: &[],
            at_start: false,
        }
    }
}

/// Seed row: (section, content, description, priority, due, pinned).
type SeedRow<'a> = (Option<Id>, &'a str, &'a str, u8, Option<String>, bool);

pub struct Store {
    pub conn: Connection,
    pub projects: Vec<Project>,
    pub sections: Vec<Section>,
    pub items: Vec<Item>,
    pub labels: Vec<Label>,
    pub reminders: Vec<Reminder>,
    pub attachments: Vec<Attachment>,
    pub notarizations: Vec<Notarization>,
    pub habits: Vec<crate::habit::Habit>,
    pub habit_checks: crate::habit::Checks,
}

pub fn today() -> NaiveDate {
    Local::now().date_naive()
}

pub fn now() -> NaiveDateTime {
    Local::now().naive_local()
}

pub fn now_string() -> String {
    Local::now().format("%Y-%m-%dT%H:%M:%S").to_string()
}

pub fn format_due(date: Option<NaiveDate>, time: Option<NaiveTime>) -> Option<String> {
    date.map(|d| match time {
        Some(t) => format!("{}T{}", d.format("%Y-%m-%d"), t.format("%H:%M")),
        None => d.format("%Y-%m-%d").to_string(),
    })
}

/// Parse `YYYY-MM-DD`, `YYYY-MM-DDTHH:MM[:SS]` or `YYYY-MM-DD HH:MM[:SS]`.
pub fn parse_due(s: &str) -> (Option<NaiveDate>, Option<NaiveTime>) {
    let s = s.trim();
    let date = s
        .get(..10)
        .and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok());
    let time = s
        .get(11..16)
        .filter(|_| date.is_some())
        .and_then(|t| NaiveTime::parse_from_str(t, "%H:%M").ok());
    (date, time)
}

const DT_FMT: &str = "%Y-%m-%dT%H:%M:%S";

/// `due` and `deadline` per item, as stored.
pub type StoredDates = std::collections::HashMap<Id, (Option<String>, Option<String>)>;

/// Read a 32-byte BLOB column (salt, commitment).
fn bytes32(r: &rusqlite::Row<'_>, idx: usize) -> rusqlite::Result<[u8; 32]> {
    let v: Vec<u8> = r.get(idx)?;
    v.try_into().map_err(|v: Vec<u8>| {
        rusqlite::Error::FromSqlConversionFailure(
            idx,
            rusqlite::types::Type::Blob,
            format!("expected 32 bytes, got {}", v.len()).into(),
        )
    })
}

impl Store {
    pub fn data_dir() -> PathBuf {
        if let Some(dir) = crate::paths::data() {
            return dir;
        }
        std::env::var_os("METIS_DATA_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                dirs::data_dir()
                    .unwrap_or_else(|| PathBuf::from("."))
                    .join("metis")
            })
    }

    pub fn db_path() -> PathBuf {
        Self::data_dir().join("metis.db")
    }

    pub fn open_default() -> Result<Self> {
        let path = Self::db_path();
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
        }
        Self::open(Connection::open(&path).with_context(|| format!("opening {}", path.display()))?)
    }

    pub fn open(conn: Connection) -> Result<Self> {
        conn.execute_batch(
            "PRAGMA foreign_keys = ON;
             PRAGMA journal_mode = WAL;
             CREATE TABLE IF NOT EXISTS projects (
                id INTEGER PRIMARY KEY,
                name TEXT NOT NULL,
                description TEXT NOT NULL DEFAULT '',
                color TEXT NOT NULL DEFAULT 'blue',
                emoji TEXT NOT NULL DEFAULT '',
                parent_id INTEGER REFERENCES projects(id) ON DELETE CASCADE,
                child_order INTEGER NOT NULL DEFAULT 0,
                is_inbox INTEGER NOT NULL DEFAULT 0,
                is_favorite INTEGER NOT NULL DEFAULT 0,
                is_archived INTEGER NOT NULL DEFAULT 0,
                collapsed INTEGER NOT NULL DEFAULT 0
             );
             CREATE TABLE IF NOT EXISTS sections (
                id INTEGER PRIMARY KEY,
                project_id INTEGER NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
                name TEXT NOT NULL,
                section_order INTEGER NOT NULL DEFAULT 0,
                collapsed INTEGER NOT NULL DEFAULT 0
             );
             CREATE TABLE IF NOT EXISTS items (
                id INTEGER PRIMARY KEY,
                project_id INTEGER NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
                section_id INTEGER REFERENCES sections(id) ON DELETE CASCADE,
                parent_id INTEGER REFERENCES items(id) ON DELETE CASCADE,
                content TEXT NOT NULL,
                description TEXT NOT NULL DEFAULT '',
                priority INTEGER NOT NULL DEFAULT 4,
                due TEXT,
                pinned INTEGER NOT NULL DEFAULT 0,
                checked INTEGER NOT NULL DEFAULT 0,
                completed_at TEXT,
                added_at TEXT NOT NULL,
                child_order INTEGER NOT NULL DEFAULT 0
             );
             CREATE TABLE IF NOT EXISTS labels (
                id INTEGER PRIMARY KEY,
                name TEXT NOT NULL UNIQUE,
                color TEXT NOT NULL DEFAULT 'charcoal'
             );
             CREATE TABLE IF NOT EXISTS item_labels (
                item_id INTEGER NOT NULL REFERENCES items(id) ON DELETE CASCADE,
                label_id INTEGER NOT NULL REFERENCES labels(id) ON DELETE CASCADE,
                PRIMARY KEY (item_id, label_id)
             );
             CREATE TABLE IF NOT EXISTS reminders (
                id INTEGER PRIMARY KEY,
                item_id INTEGER NOT NULL REFERENCES items(id) ON DELETE CASCADE,
                remind_at TEXT NOT NULL,
                fired INTEGER NOT NULL DEFAULT 0
             );
             CREATE TABLE IF NOT EXISTS auto_reminders_fired (
                item_id INTEGER NOT NULL REFERENCES items(id) ON DELETE CASCADE,
                due TEXT NOT NULL,
                PRIMARY KEY (item_id, due)
             );",
        )?;
        // Migrations for databases created by earlier versions.
        let has_view_style: bool = conn
            .prepare("SELECT 1 FROM pragma_table_info('projects') WHERE name='view_style'")?
            .exists([])?;
        if !has_view_style {
            conn.execute(
                "ALTER TABLE projects ADD COLUMN view_style TEXT NOT NULL DEFAULT 'list'",
                [],
            )?;
        }

        // Provenance of imported rows (`import::EXTERNAL_REF_PREFIX` + id), used to recognise
        // tasks that already exist when the same backup is imported again.
        for table in ["projects", "sections", "items"] {
            let has: bool = conn
                .prepare(&format!(
                    "SELECT 1 FROM pragma_table_info('{table}') WHERE name='source_ref'"
                ))?
                .exists([])?;
            if !has {
                conn.execute(
                    &format!("ALTER TABLE {table} ADD COLUMN source_ref TEXT"),
                    [],
                )?;
            }
        }

        let has_deadline: bool = conn
            .prepare("SELECT 1 FROM pragma_table_info('items') WHERE name='deadline'")?
            .exists([])?;
        if !has_deadline {
            conn.execute("ALTER TABLE items ADD COLUMN deadline TEXT", [])?;
        }
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS attachments (
                id INTEGER PRIMARY KEY,
                item_id INTEGER NOT NULL REFERENCES items(id) ON DELETE CASCADE,
                path TEXT NOT NULL,
                added_at TEXT NOT NULL
             );
             CREATE TABLE IF NOT EXISTS notarizations (
                id INTEGER PRIMARY KEY,
                item_id    INTEGER REFERENCES items(id)    ON DELETE SET NULL,
                project_id INTEGER REFERENCES projects(id) ON DELETE SET NULL,
                snapshot   BLOB NOT NULL,
                salt       BLOB NOT NULL,
                commitment BLOB NOT NULL UNIQUE,
                network TEXT NOT NULL, contract_address TEXT NOT NULL,
                status TEXT NOT NULL,
                tx_hash TEXT, block_height INTEGER, block_time_ms INTEGER,
                error TEXT, created_at TEXT NOT NULL
             );",
        )?;

        crate::team::db::migrate(&conn)?;
        crate::habit::migrate(&conn)?;
        crate::habit_seal::migrate(&conn)?;
        crate::habit_stake::migrate(&conn)?;
        crate::git_sync::db::migrate(&conn)?;

        let mut store = Store {
            conn,
            projects: vec![],
            sections: vec![],
            items: vec![],
            labels: vec![],
            reminders: vec![],
            attachments: vec![],
            notarizations: vec![],
            habits: vec![],
            habit_checks: Default::default(),
        };
        store.reload()?;
        if !store.projects.iter().any(|p| p.is_inbox) {
            store.seed()?;
            store.reload()?;
        }
        Ok(store)
    }

    pub fn reload(&mut self) -> Result<()> {
        let mut stmt = self.conn.prepare(
            "SELECT id,name,description,color,emoji,parent_id,child_order,is_inbox,is_favorite,is_archived,collapsed,view_style
             FROM projects ORDER BY child_order, id",
        )?;
        self.projects = stmt
            .query_map([], |r| {
                Ok(Project {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    description: r.get(2)?,
                    color: r.get(3)?,
                    emoji: r.get(4)?,
                    parent_id: r.get(5)?,
                    child_order: r.get(6)?,
                    is_inbox: r.get(7)?,
                    is_favorite: r.get(8)?,
                    is_archived: r.get(9)?,
                    collapsed: r.get(10)?,
                    view_style: ViewStyle::parse(&r.get::<_, String>(11)?),
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        drop(stmt);

        let mut stmt = self.conn.prepare(
            "SELECT id,project_id,name,section_order,collapsed FROM sections ORDER BY section_order, id",
        )?;
        self.sections = stmt
            .query_map([], |r| {
                Ok(Section {
                    id: r.get(0)?,
                    project_id: r.get(1)?,
                    name: r.get(2)?,
                    section_order: r.get(3)?,
                    collapsed: r.get(4)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        drop(stmt);

        let mut stmt = self.conn.prepare(
            "SELECT id,project_id,section_id,parent_id,content,description,priority,due,pinned,checked,completed_at,added_at,child_order,deadline
             FROM items ORDER BY child_order, id",
        )?;
        let mut items: Vec<Item> = stmt
            .query_map([], |r| {
                let due: Option<String> = r.get(7)?;
                let (due, due_time) = due.as_deref().map(parse_due).unwrap_or((None, None));
                Ok(Item {
                    id: r.get(0)?,
                    project_id: r.get(1)?,
                    section_id: r.get(2)?,
                    parent_id: r.get(3)?,
                    content: r.get(4)?,
                    description: r.get(5)?,
                    priority: r.get::<_, i64>(6)?.clamp(1, 4) as u8,
                    due,
                    due_time,
                    pinned: r.get(8)?,
                    checked: r.get(9)?,
                    completed_at: r.get(10)?,
                    added_at: r.get(11)?,
                    child_order: r.get(12)?,
                    labels: vec![],
                    deadline: r.get::<_, Option<String>>(13)?.and_then(|d| {
                        NaiveDate::parse_from_str(d.get(..10).unwrap_or(""), "%Y-%m-%d").ok()
                    }),
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        drop(stmt);

        let mut stmt = self
            .conn
            .prepare("SELECT item_id,label_id FROM item_labels")?;
        let pairs: Vec<(Id, Id)> = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        drop(stmt);
        for (item_id, label_id) in pairs {
            if let Some(item) = items.iter_mut().find(|i| i.id == item_id) {
                item.labels.push(label_id);
            }
        }
        self.items = items;

        let mut stmt = self
            .conn
            .prepare("SELECT id,name,color FROM labels ORDER BY name COLLATE NOCASE")?;
        self.labels = stmt
            .query_map([], |r| {
                Ok(Label {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    color: r.get(2)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        drop(stmt);

        let mut stmt = self
            .conn
            .prepare("SELECT id,item_id,remind_at,fired FROM reminders ORDER BY remind_at")?;
        self.reminders = stmt
            .query_map([], |r| {
                let at: String = r.get(2)?;
                Ok((r.get(0)?, r.get(1)?, at, r.get(3)?))
            })?
            .collect::<rusqlite::Result<Vec<(Id, Id, String, bool)>>>()?
            .into_iter()
            .filter_map(|(id, item_id, at, fired)| {
                Some(Reminder {
                    id,
                    item_id,
                    remind_at: NaiveDateTime::parse_from_str(&at, DT_FMT).ok()?,
                    fired,
                })
            })
            .collect();
        let mut stmt = self
            .conn
            .prepare("SELECT id,item_id,path FROM attachments ORDER BY id")?;
        self.attachments = stmt
            .query_map([], |r| {
                Ok(Attachment {
                    id: r.get(0)?,
                    item_id: r.get(1)?,
                    path: r.get(2)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        drop(stmt);

        let mut stmt = self.conn.prepare(
            "SELECT id,item_id,project_id,snapshot,salt,commitment,network,contract_address,status,tx_hash,block_height,block_time_ms,error,created_at
             FROM notarizations ORDER BY id",
        )?;
        self.notarizations = stmt
            .query_map([], |r| {
                Ok(Notarization {
                    id: r.get(0)?,
                    item_id: r.get(1)?,
                    project_id: r.get(2)?,
                    snapshot: r.get(3)?,
                    salt: bytes32(r, 4)?,
                    commitment: bytes32(r, 5)?,
                    network: r.get(6)?,
                    contract_address: r.get(7)?,
                    status: NotarizationStatus::parse(&r.get::<_, String>(8)?),
                    tx_hash: r.get(9)?,
                    block_height: r.get(10)?,
                    block_time_ms: r.get(11)?,
                    error: r.get(12)?,
                    created_at: r.get(13)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        drop(stmt);
        // Field by field: earlier statements still borrow `self.conn`.
        let (habits, checks) = crate::habit::load(&self.conn)?;
        self.habits = habits;
        self.habit_checks = checks;
        Ok(())
    }

    /// First-run content ("Meet Metis").
    fn seed(&mut self) -> Result<()> {
        let tx = self.conn.transaction()?;
        tx.execute(
            "INSERT INTO projects (name,color,emoji,is_inbox,child_order) VALUES ('Inbox','blue','',1,0)",
            [],
        )?;
        tx.execute(
            "INSERT INTO projects (name,description,color,emoji,child_order) VALUES (?1,?2,'grape','',1)",
            params![
                "Meet Metis",
                "This project shows you everything you need to know to hit the ground running. Don't hesitate to play around with it."
            ],
        )?;
        let meet = tx.last_insert_rowid();
        tx.execute(
            "INSERT INTO sections (project_id,name,section_order) VALUES (?1,'Tune your setup',0)",
            [meet],
        )?;
        let tune = tx.last_insert_rowid();
        tx.execute(
            "INSERT INTO sections (project_id,name,section_order) VALUES (?1,'Boost your productivity',1)",
            [meet],
        )?;
        let boost = tx.last_insert_rowid();
        for (name, color) in [("work", "blue"), ("home", "green"), ("errand", "orange")] {
            tx.execute(
                "INSERT INTO labels (name,color) VALUES (?1,?2)",
                params![name, color],
            )?;
        }
        let today = today();
        let fmt = |d: NaiveDate| d.format("%Y-%m-%d").to_string();
        let rows: [SeedRow; 10] = [
            (
                None,
                "Tap this task",
                "Click a task to expand it and edit its details inline.",
                4,
                Some(fmt(today)),
                false,
            ),
            (
                None,
                "Create a new task",
                "Press 'a' or click the + button at the bottom right.",
                1,
                Some(fmt(today)),
                false,
            ),
            (
                None,
                "Plan this to-do for today or later",
                "Use the Date button on an expanded task.",
                2,
                Some(fmt(today + chrono::Days::new(1))),
                false,
            ),
            (
                None,
                "Create a project",
                "Press 'p' or click + next to On This Computer.",
                3,
                None,
                true,
            ),
            (
                None,
                "Open Preferences with Ctrl+,",
                "",
                4,
                Some(fmt(today + chrono::Days::new(4))),
                false,
            ),
            (
                None,
                "Drag tasks to reorder them",
                "Drop a task on a section, a project in the sidebar or a day in Scheduled.",
                4,
                None,
                false,
            ),
            (
                Some(tune),
                "Pick a style in Appearance",
                "Light, Dark or Dark Blue, plus an accent colour.",
                4,
                None,
                false,
            ),
            (
                Some(tune),
                "Choose which views show in the sidebar",
                "Preferences → Sidebar.",
                4,
                None,
                false,
            ),
            (
                Some(boost),
                "Add labels to your tasks!",
                "",
                3,
                Some(fmt(today - chrono::Days::new(1))),
                false,
            ),
            (
                Some(boost),
                "Set timely reminders!",
                "Give a task a time, then use the alarm button.",
                4,
                Some(format!("{}T18:00", fmt(today + chrono::Days::new(1)))),
                false,
            ),
        ];
        let now = now_string();
        for (order, (section, content, desc, prio, due, pinned)) in rows.iter().enumerate() {
            tx.execute(
                "INSERT INTO items (project_id,section_id,content,description,priority,due,pinned,added_at,child_order)
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)",
                params![meet, section, content, desc, prio, due, pinned, now, order as i64],
            )?;
        }
        tx.execute(
            "INSERT INTO item_labels (item_id,label_id) SELECT i.id, l.id FROM items i, labels l
             WHERE i.content='Add labels to your tasks!' AND l.name IN ('work','home')",
            [],
        )?;
        let parent: Id = tx.query_row(
            "SELECT id FROM items WHERE content='Create a project'",
            [],
            |r| r.get(0),
        )?;
        tx.execute(
            "INSERT INTO items (project_id,parent_id,content,added_at,child_order) VALUES (?1,?2,'Give it a colour and an emoji',?3,0)",
            params![meet, parent, now],
        )?;
        tx.execute(
            "INSERT INTO items (project_id,content,priority,due,added_at,child_order) SELECT id,'Review the week',2,?1,?2,0 FROM projects WHERE is_inbox=1",
            params![fmt(today), now],
        )?;
        tx.commit()?;
        Ok(())
    }

    // ----- queries ---------------------------------------------------------

    pub fn inbox_id(&self) -> Id {
        self.projects
            .iter()
            .find(|p| p.is_inbox)
            .map(|p| p.id)
            .unwrap_or(1)
    }

    pub fn project(&self, id: Id) -> Option<&Project> {
        self.projects.iter().find(|p| p.id == id)
    }

    pub fn item(&self, id: Id) -> Option<&Item> {
        self.items.iter().find(|i| i.id == id)
    }

    pub fn label(&self, id: Id) -> Option<&Label> {
        self.labels.iter().find(|l| l.id == id)
    }

    pub fn section(&self, id: Id) -> Option<&Section> {
        self.sections.iter().find(|s| s.id == id)
    }

    /// Non-inbox, non-archived top-level projects in sidebar order.
    pub fn sidebar_projects(&self) -> Vec<&Project> {
        self.projects
            .iter()
            .filter(|p| !p.is_inbox && !p.is_archived && p.parent_id.is_none())
            .collect()
    }

    pub fn subprojects(&self, parent: Id) -> Vec<&Project> {
        self.projects
            .iter()
            .filter(|p| p.parent_id == Some(parent) && !p.is_archived)
            .collect()
    }

    pub fn sections_of(&self, project: Id) -> Vec<&Section> {
        self.sections
            .iter()
            .filter(|s| s.project_id == project)
            .collect()
    }

    /// Top-level items of a project/section (no subtasks).
    pub fn root_items(
        &self,
        project: Id,
        section: Option<Id>,
        include_checked: bool,
    ) -> Vec<&Item> {
        self.items
            .iter()
            .filter(|i| {
                i.project_id == project
                    && i.section_id == section
                    && i.parent_id.is_none()
                    && (include_checked || !i.checked)
            })
            .collect()
    }

    pub fn children(&self, parent: Id) -> Vec<&Item> {
        self.items
            .iter()
            .filter(|i| i.parent_id == Some(parent))
            .collect()
    }

    pub fn attachments_of(&self, item: Id) -> Vec<&Attachment> {
        self.attachments
            .iter()
            .filter(|a| a.item_id == item)
            .collect()
    }

    pub fn reminders_of(&self, item: Id) -> Vec<&Reminder> {
        self.reminders
            .iter()
            .filter(|r| r.item_id == item)
            .collect()
    }

    /// Unchecked items in a project (all depths), used for sidebar counts.
    pub fn open_count(&self, project: Id) -> usize {
        self.items
            .iter()
            .filter(|i| i.project_id == project && !i.checked)
            .count()
    }

    pub fn open_items(&self) -> impl Iterator<Item = &Item> {
        self.items.iter().filter(|i| !i.checked)
    }

    pub fn view_count(&self, view: &str) -> usize {
        let today = today();
        match view {
            "inbox" => self.open_count(self.inbox_id()),
            "today" => self
                .open_items()
                .filter(|i| i.due.is_some_and(|d| d <= today))
                .count(),
            "scheduled" => self
                .open_items()
                .filter(|i| i.due.is_some_and(|d| d > today))
                .count(),
            "tomorrow" => self
                .open_items()
                .filter(|i| i.due == Some(today + chrono::Days::new(1)))
                .count(),
            "pinboard" => self.open_items().filter(|i| i.pinned).count(),
            "labels" => self.labels.len(),
            "completed" => self.items.iter().filter(|i| i.checked).count(),
            "anytime" => self.open_items().filter(|i| i.due.is_none()).count(),
            "unlabeled" => self.open_items().filter(|i| i.labels.is_empty()).count(),
            "all-items" => self.open_items().count(),
            _ => 0,
        }
    }

    pub fn overdue_count(&self) -> usize {
        let today = today();
        self.open_items()
            .filter(|i| i.due.is_some_and(|d| d < today))
            .count()
    }

    /// Reminders due at or before `now`. `auto_offset_minutes` is the
    /// "Automatic reminders" lead time, or `None` if disabled.
    pub fn due_reminders(
        &self,
        now: NaiveDateTime,
        auto_offset_minutes: Option<i64>,
    ) -> Result<Vec<DueReminder>> {
        let mut out: Vec<DueReminder> = self
            .reminders
            .iter()
            .filter(|r| !r.fired && r.remind_at <= now)
            .filter(|r| self.item(r.item_id).is_some_and(|i| !i.checked))
            .map(|r| DueReminder::Explicit {
                reminder_id: r.id,
                item_id: r.item_id,
            })
            .collect();
        if let Some(offset) = auto_offset_minutes {
            for item in self.open_items() {
                let Some(due) = item.due_datetime() else {
                    continue;
                };
                // Only remind within a day of the trigger; never resurrect old tasks.
                let trigger = due - Duration::minutes(offset);
                if trigger <= now && now - trigger < Duration::hours(24) {
                    let key = due.format(DT_FMT).to_string();
                    let fired: bool = self
                        .conn
                        .prepare_cached(
                            "SELECT 1 FROM auto_reminders_fired WHERE item_id=?1 AND due=?2",
                        )?
                        .exists(params![item.id, key])?;
                    if !fired {
                        out.push(DueReminder::Automatic {
                            item_id: item.id,
                            due,
                        });
                    }
                }
            }
        }
        Ok(out)
    }

    // ----- mutations -------------------------------------------------------

    pub fn add_item(&mut self, new: NewItem<'_>) -> Result<Id> {
        let siblings: Vec<i64> = self
            .items
            .iter()
            .filter(|i| {
                i.project_id == new.project_id
                    && i.section_id == new.section_id
                    && i.parent_id == new.parent_id
            })
            .map(|i| i.child_order)
            .collect();
        let order = if new.at_start {
            siblings.iter().min().copied().unwrap_or(0) - 1
        } else {
            siblings.iter().max().copied().unwrap_or(-1) + 1
        };
        self.conn.execute(
            "INSERT INTO items (project_id,section_id,parent_id,content,priority,due,added_at,child_order)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
            params![
                new.project_id,
                new.section_id,
                new.parent_id,
                new.content,
                new.priority,
                format_due(new.due, new.due_time),
                now_string(),
                order
            ],
        )?;
        let id = self.conn.last_insert_rowid();
        for label in new.labels {
            self.conn.execute(
                "INSERT OR IGNORE INTO item_labels (item_id,label_id) VALUES (?1,?2)",
                params![id, label],
            )?;
        }
        self.reload()?;
        Ok(id)
    }

    pub fn set_checked(&mut self, id: Id, checked: bool) -> Result<()> {
        let completed_at = checked.then(now_string);
        self.conn.execute(
            "UPDATE items SET checked=?2, completed_at=?3 WHERE id=?1",
            params![id, checked, completed_at],
        )?;
        self.reload()
    }

    pub fn update_item(&mut self, item: &Item) -> Result<()> {
        // Subtasks follow their parent when it moves to another project/section.
        let previous = self.item(item.id).map(|i| (i.project_id, i.section_id));
        let tx = self.conn.transaction()?;
        tx.execute(
            "UPDATE items SET content=?2, description=?3, priority=?4, due=?5, pinned=?6, project_id=?7, section_id=?8, deadline=?9 WHERE id=?1",
            params![
                item.id,
                item.content,
                item.description,
                item.priority,
                format_due(item.due, item.due_time),
                item.pinned,
                item.project_id,
                item.section_id,
                item.deadline.map(|d| d.format("%Y-%m-%d").to_string())
            ],
        )?;
        if previous.is_some_and(|p| p != (item.project_id, item.section_id)) {
            tx.execute(
                "WITH RECURSIVE sub(id) AS (SELECT id FROM items WHERE parent_id=?1
                   UNION ALL SELECT i.id FROM items i JOIN sub ON i.parent_id = sub.id)
                 UPDATE items SET project_id=?2, section_id=?3 WHERE id IN (SELECT id FROM sub)",
                params![item.id, item.project_id, item.section_id],
            )?;
        }
        tx.execute("DELETE FROM item_labels WHERE item_id=?1", [item.id])?;
        for label in &item.labels {
            tx.execute(
                "INSERT OR IGNORE INTO item_labels (item_id,label_id) VALUES (?1,?2)",
                params![item.id, label],
            )?;
        }
        tx.commit()?;
        self.reload()
    }

    pub fn delete_item(&mut self, id: Id) -> Result<()> {
        self.conn.execute("DELETE FROM items WHERE id=?1", [id])?;
        self.reload()
    }

    /// Move a root task to `project`/`section`, placed before `before` (or at
    /// the end). Sibling order is rewritten densely. Subtasks follow.
    pub fn move_item(
        &mut self,
        id: Id,
        project: Id,
        section: Option<Id>,
        before: Option<Id>,
    ) -> Result<()> {
        if before == Some(id) {
            return Ok(());
        }
        let Some(mut item) = self.item(id).cloned() else {
            bail!("task {id} not found")
        };
        let mut siblings: Vec<Id> = self
            .items
            .iter()
            .filter(|i| {
                i.project_id == project
                    && i.section_id == section
                    && i.parent_id.is_none()
                    && i.id != id
            })
            .map(|i| i.id)
            .collect();
        let at = before
            .and_then(|b| siblings.iter().position(|s| *s == b))
            .unwrap_or(siblings.len());
        siblings.insert(at, id);
        item.project_id = project;
        item.section_id = section;
        item.parent_id = None;
        self.conn
            .execute("UPDATE items SET parent_id=NULL WHERE id=?1", [id])?;
        self.update_item(&item)?;
        let tx = self.conn.transaction()?;
        for (ix, sid) in siblings.iter().enumerate() {
            tx.execute(
                "UPDATE items SET child_order=?2 WHERE id=?1",
                params![sid, ix as i64],
            )?;
        }
        tx.commit()?;
        self.reload()
    }

    pub fn add_project(&mut self, name: &str, emoji: &str, color: &str) -> Result<Id> {
        let order = self
            .projects
            .iter()
            .map(|p| p.child_order)
            .max()
            .unwrap_or(0)
            + 1;
        self.conn.execute(
            "INSERT INTO projects (name,emoji,color,child_order) VALUES (?1,?2,?3,?4)",
            params![name, emoji, color, order],
        )?;
        let id = self.conn.last_insert_rowid();
        self.reload()?;
        Ok(id)
    }

    pub fn set_view_style(&mut self, project: Id, style: ViewStyle) -> Result<()> {
        self.conn.execute(
            "UPDATE projects SET view_style=?2 WHERE id=?1",
            params![project, style.as_str()],
        )?;
        self.reload()
    }

    pub fn add_section(&mut self, project_id: Id, name: &str) -> Result<Id> {
        let order = self
            .sections
            .iter()
            .map(|s| s.section_order)
            .max()
            .unwrap_or(0)
            + 1;
        self.conn.execute(
            "INSERT INTO sections (project_id,name,section_order) VALUES (?1,?2,?3)",
            params![project_id, name, order],
        )?;
        let id = self.conn.last_insert_rowid();
        self.reload()?;
        Ok(id)
    }

    pub fn toggle_section_collapsed(&mut self, id: Id) -> Result<()> {
        self.conn.execute(
            "UPDATE sections SET collapsed = NOT collapsed WHERE id=?1",
            [id],
        )?;
        self.reload()
    }

    pub fn toggle_project_collapsed(&mut self, id: Id) -> Result<()> {
        self.conn.execute(
            "UPDATE projects SET collapsed = NOT collapsed WHERE id=?1",
            [id],
        )?;
        self.reload()
    }

    pub fn add_label(&mut self, name: &str) -> Result<Id> {
        self.conn.execute(
            "INSERT OR IGNORE INTO labels (name,color) VALUES (?1,'charcoal')",
            [name],
        )?;
        let id = self
            .conn
            .query_row("SELECT id FROM labels WHERE name=?1", [name], |r| r.get(0))?;
        self.reload()?;
        Ok(id)
    }

    pub fn add_reminder(&mut self, item: Id, at: NaiveDateTime) -> Result<Id> {
        self.conn.execute(
            "INSERT INTO reminders (item_id,remind_at) VALUES (?1,?2)",
            params![item, at.format(DT_FMT).to_string()],
        )?;
        let id = self.conn.last_insert_rowid();
        self.reload()?;
        Ok(id)
    }

    pub fn add_attachment(&mut self, item: Id, path: &str) -> Result<Id> {
        self.conn.execute(
            "INSERT INTO attachments (item_id,path,added_at) VALUES (?1,?2,?3)",
            params![item, path, now_string()],
        )?;
        let id = self.conn.last_insert_rowid();
        self.reload()?;
        Ok(id)
    }

    pub fn delete_attachment(&mut self, id: Id) -> Result<()> {
        self.conn
            .execute("DELETE FROM attachments WHERE id=?1", [id])?;
        self.reload()
    }

    pub fn delete_reminder(&mut self, id: Id) -> Result<()> {
        self.conn
            .execute("DELETE FROM reminders WHERE id=?1", [id])?;
        self.reload()
    }

    pub fn mark_fired(&mut self, reminder: &DueReminder) -> Result<()> {
        match reminder {
            DueReminder::Explicit { reminder_id, .. } => {
                self.conn
                    .execute("UPDATE reminders SET fired=1 WHERE id=?1", [reminder_id])?;
            }
            DueReminder::Automatic { item_id, due } => {
                self.conn.execute(
                    "INSERT OR IGNORE INTO auto_reminders_fired (item_id,due) VALUES (?1,?2)",
                    params![item_id, due.format(DT_FMT).to_string()],
                )?;
            }
        }
        self.reload()
    }

    // ----- notarizations ---------------------------------------------------

    /// `due` and `deadline` of every item exactly as stored (the cache keeps
    /// parsed values only). Used for canonical snapshots.
    pub fn stored_dates(&self) -> Result<StoredDates> {
        let mut stmt = self.conn.prepare("SELECT id,due,deadline FROM items")?;
        let dates = stmt
            .query_map([], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?))))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(dates)
    }

    /// Store a new `pending` notarization.
    pub fn add_notarization(&mut self, new: NewNotarization<'_>) -> Result<Id> {
        self.conn.execute(
            "INSERT INTO notarizations (item_id,project_id,snapshot,salt,commitment,network,contract_address,status,created_at)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)",
            params![
                new.item_id,
                new.project_id,
                new.snapshot,
                &new.salt[..],
                &new.commitment[..],
                new.network,
                new.contract_address,
                NotarizationStatus::Pending.as_str(),
                now_string()
            ],
        )?;
        let id = self.conn.last_insert_rowid();
        self.reload()?;
        Ok(id)
    }
}

/// Read and update notarizations; the sidecar (N2) and the UI (N3) call these.
impl Store {
    pub fn notarization(&self, id: Id) -> Option<&Notarization> {
        self.notarizations.iter().find(|n| n.id == id)
    }

    /// Notarizations of a task, oldest first.
    pub fn notarizations_of_item(&self, item: Id) -> Vec<&Notarization> {
        self.notarizations
            .iter()
            .filter(|n| n.item_id == Some(item))
            .collect()
    }

    /// Notarizations of a project as a whole, oldest first.
    pub fn notarizations_of_project(&self, project: Id) -> Vec<&Notarization> {
        self.notarizations
            .iter()
            .filter(|n| n.project_id == Some(project))
            .collect()
    }

    /// Record progress: the new status, the transaction details known so far
    /// and the error (for `failed`). Fields left `None` are cleared.
    pub fn update_notarization(
        &mut self,
        id: Id,
        status: NotarizationStatus,
        tx: &NotarizationTx,
        error: Option<&str>,
    ) -> Result<()> {
        let changed = self.conn.execute(
            "UPDATE notarizations SET status=?2, tx_hash=?3, block_height=?4, block_time_ms=?5, error=?6 WHERE id=?1",
            params![
                id,
                status.as_str(),
                tx.tx_hash,
                tx.block_height,
                tx.block_time_ms,
                error
            ],
        )?;
        if changed == 0 {
            bail!("no notarization with id {id}");
        }
        self.reload()
    }
}

impl Store {
    // ----- backup / restore ------------------------------------------------

    /// Serialise the whole database (backup format version 4: version 3 plus
    /// teams, with team keys and events; version 3 added notarizations, salts
    /// included).
    pub fn to_backup_json(&self) -> serde_json::Value {
        let refs = |table: &str| -> std::collections::HashMap<Id, String> {
            self.conn
                .prepare(&format!(
                    "SELECT id, source_ref FROM {table} WHERE source_ref IS NOT NULL"
                ))
                .and_then(|mut st| {
                    st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                        .collect::<rusqlite::Result<_>>()
                })
                .unwrap_or_default()
        };
        let (project_refs, section_refs, item_refs) =
            (refs("projects"), refs("sections"), refs("items"));
        let team_uuids: std::collections::HashMap<Id, String> = self
            .conn
            .prepare("SELECT id, team_uuid FROM items WHERE team_uuid IS NOT NULL")
            .and_then(|mut st| {
                st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                    .collect::<rusqlite::Result<_>>()
            })
            .unwrap_or_default();
        let (habits, habit_checks) = crate::habit::backup_json(self);
        serde_json::json!({
            "app": "metis",
            "version": 5,
            "date": now_string(),
            "projects": self.projects.iter().map(|p| serde_json::json!({
                "id": p.id, "name": p.name, "description": p.description, "color": p.color,
                "emoji": p.emoji, "parent_id": p.parent_id, "child_order": p.child_order,
                "is_inbox": p.is_inbox, "is_favorite": p.is_favorite, "is_archived": p.is_archived,
                "collapsed": p.collapsed, "view_style": p.view_style,
                "source_ref": project_refs.get(&p.id),
            })).collect::<Vec<_>>(),
            "sections": self.sections.iter().map(|s| serde_json::json!({
                "id": s.id, "project_id": s.project_id, "name": s.name,
                "section_order": s.section_order, "collapsed": s.collapsed,
                "source_ref": section_refs.get(&s.id),
            })).collect::<Vec<_>>(),
            "items": self.items.iter().map(|i| serde_json::json!({
                "id": i.id, "project_id": i.project_id, "section_id": i.section_id, "parent_id": i.parent_id,
                "content": i.content, "description": i.description, "priority": i.priority,
                "due": format_due(i.due, i.due_time), "pinned": i.pinned,
                "checked": i.checked, "completed_at": i.completed_at, "added_at": i.added_at,
                "child_order": i.child_order, "labels": i.labels,
                "source_ref": item_refs.get(&i.id),
                "deadline": i.deadline.map(|d| d.format("%Y-%m-%d").to_string()),
                "team_uuid": team_uuids.get(&i.id),
            })).collect::<Vec<_>>(),
            "attachments": self.attachments.iter().map(|a| serde_json::json!({
                "id": a.id, "item_id": a.item_id, "path": a.path,
            })).collect::<Vec<_>>(),
            "labels": self.labels.iter().map(|l| serde_json::json!({
                "id": l.id, "name": l.name, "color": l.color,
            })).collect::<Vec<_>>(),
            "reminders": self.reminders.iter().map(|r| serde_json::json!({
                "id": r.id, "item_id": r.item_id, "remind_at": r.remind_at.format(DT_FMT).to_string(),
                "fired": r.fired,
            })).collect::<Vec<_>>(),
            "notarizations": self.notarizations.iter().map(|n| serde_json::json!({
                "id": n.id, "item_id": n.item_id, "project_id": n.project_id,
                "snapshot": crate::notary::to_base64(&n.snapshot),
                "salt": crate::notary::to_hex(&n.salt), "commitment": crate::notary::to_hex(&n.commitment),
                "network": n.network, "contract_address": n.contract_address, "status": n.status.as_str(),
                "tx_hash": n.tx_hash, "block_height": n.block_height, "block_time_ms": n.block_time_ms,
                "error": n.error, "created_at": n.created_at,
            })).collect::<Vec<_>>(),
            "teams": crate::team::db::backup_json(&self.conn).unwrap_or_else(|e| {
                log::error!("backing up teams: {e:#}");
                serde_json::Value::Null
            }),
            "habits": habits,
            "habit_checks": habit_checks,
            "habit_seals": crate::habit_seal::backup_json(&self.conn).unwrap_or_else(|e| {
                log::error!("backing up habit seals: {e:#}");
                serde_json::Value::Null
            }),
            "habit_stakes": crate::habit_stake::backup_json(&self.conn).unwrap_or_else(|e| {
                log::error!("backing up habit stakes: {e:#}");
                serde_json::Value::Null
            }),
        })
    }

    /// Write a JSON backup of the whole database. Returns the file path.
    pub fn backup_to(&self, dir: &Path) -> Result<PathBuf> {
        std::fs::create_dir_all(dir)?;
        let stamp = Local::now().format("%Y%m%d-%H%M%S").to_string();
        let bytes = serde_json::to_vec_pretty(&self.to_backup_json())?;
        // Never overwrite an existing backup (two backups can share a second,
        // e.g. the safety backup written right before restoring another one).
        for n in 1.. {
            let name = if n == 1 {
                format!("metis-backup-{stamp}.json")
            } else {
                format!("metis-backup-{stamp}-{n}.json")
            };
            let path = dir.join(name);
            let mut opts = std::fs::OpenOptions::new();
            opts.write(true).create_new(true);
            // Backups hold every task, and team keys and invite secrets:
            // readable by their owner only.
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt as _;
                opts.mode(0o600);
            }
            match opts.open(&path) {
                Ok(mut file) => {
                    use std::io::Write as _;
                    file.write_all(&bytes)?;
                    return Ok(path);
                }
                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(err) => return Err(err.into()),
            }
        }
        unreachable!("an unused backup name always exists")
    }

    /// Replace every row with the contents of a Metis backup (v1 to v5).
    ///
    /// Habits are replaced only by a v5 backup. With an older one they are
    /// kept and made global (project ids change).
    ///
    /// Teams are replaced only by a v4 backup. With an older one they are
    /// kept, but unlinked from projects (project ids change).
    ///
    /// Notarizations are replaced only by a v3 backup. Older backups predate
    /// them, so existing notarizations are kept (their salts can't be
    /// recovered otherwise); their links to tasks and projects are cleared,
    /// since every task and project is replaced.
    pub fn restore_from_json(&mut self, json: &serde_json::Value) -> Result<()> {
        let version = json.get("version").and_then(|v| v.as_i64()).unwrap_or(0);
        if !(1..=5).contains(&version) || json.get("projects").is_none() {
            bail!("not a Metis backup file");
        }
        let arr = |key: &str| {
            json.get(key)
                .and_then(|v| v.as_array())
                .cloned()
                .unwrap_or_default()
        };
        let s = |v: &serde_json::Value, k: &str| {
            v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string()
        };
        let i = |v: &serde_json::Value, k: &str| v.get(k).and_then(|x| x.as_i64());
        let b =
            |v: &serde_json::Value, k: &str| v.get(k).and_then(|x| x.as_bool()).unwrap_or(false);
        let projects = arr("projects");
        if !projects.iter().any(|p| b(p, "is_inbox")) {
            bail!("backup has no Inbox project");
        }

        // Decode notarizations before touching the database.
        let notarizations = if version >= 3 {
            arr("notarizations")
                .iter()
                .map(backup_notarization)
                .collect::<Result<Vec<_>>>()?
        } else {
            vec![]
        };

        let tx = self.conn.transaction()?;
        if version >= 3 {
            tx.execute("DELETE FROM notarizations", [])?;
        }
        tx.execute_batch(
            "PRAGMA defer_foreign_keys = ON;
             DELETE FROM auto_reminders_fired; DELETE FROM reminders; DELETE FROM attachments; DELETE FROM item_labels;
             DELETE FROM items; DELETE FROM sections; DELETE FROM labels; DELETE FROM projects;",
        )?;
        for p in &projects {
            tx.execute(
                "INSERT INTO projects (id,name,description,color,emoji,parent_id,child_order,is_inbox,is_favorite,is_archived,collapsed,view_style,source_ref)
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)",
                params![
                    i(p, "id"), s(p, "name"), s(p, "description"), s(p, "color"), s(p, "emoji"),
                    i(p, "parent_id"), i(p, "child_order").unwrap_or(0), b(p, "is_inbox"), b(p, "is_favorite"),
                    b(p, "is_archived"), b(p, "collapsed"),
                    p.get("view_style").and_then(|v| v.as_str()).unwrap_or("list"),
                    p.get("source_ref").and_then(|v| v.as_str())
                ],
            )?;
        }
        for sec in arr("sections") {
            tx.execute(
                "INSERT INTO sections (id,project_id,name,section_order,collapsed,source_ref) VALUES (?1,?2,?3,?4,?5,?6)",
                params![
                    i(&sec, "id"), i(&sec, "project_id"), s(&sec, "name"), i(&sec, "section_order").unwrap_or(0),
                    b(&sec, "collapsed"), sec.get("source_ref").and_then(|v| v.as_str())
                ],
            )?;
        }
        for l in arr("labels") {
            tx.execute(
                "INSERT INTO labels (id,name,color) VALUES (?1,?2,?3)",
                params![i(&l, "id"), s(&l, "name"), s(&l, "color")],
            )?;
        }
        for it in arr("items") {
            tx.execute(
                "INSERT INTO items (id,project_id,section_id,parent_id,content,description,priority,due,pinned,checked,completed_at,added_at,child_order,source_ref,deadline,team_uuid)
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16)",
                params![
                    i(&it, "id"), i(&it, "project_id"), i(&it, "section_id"), i(&it, "parent_id"),
                    s(&it, "content"), s(&it, "description"), i(&it, "priority").unwrap_or(4),
                    it.get("due").and_then(|v| v.as_str()), b(&it, "pinned"), b(&it, "checked"),
                    it.get("completed_at").and_then(|v| v.as_str()),
                    it.get("added_at").and_then(|v| v.as_str()).map(String::from).unwrap_or_else(now_string),
                    i(&it, "child_order").unwrap_or(0),
                    it.get("source_ref").and_then(|v| v.as_str()),
                    it.get("deadline").and_then(|v| v.as_str()),
                    it.get("team_uuid").and_then(|v| v.as_str())
                ],
            )?;
            for l in it
                .get("labels")
                .and_then(|v| v.as_array())
                .cloned()
                .unwrap_or_default()
            {
                tx.execute(
                    "INSERT OR IGNORE INTO item_labels (item_id,label_id) VALUES (?1,?2)",
                    params![i(&it, "id"), l.as_i64()],
                )?;
            }
        }
        for a in arr("attachments") {
            tx.execute(
                "INSERT INTO attachments (id,item_id,path,added_at) VALUES (?1,?2,?3,?4)",
                params![i(&a, "id"), i(&a, "item_id"), s(&a, "path"), now_string()],
            )?;
        }
        for r in arr("reminders") {
            tx.execute(
                "INSERT INTO reminders (id,item_id,remind_at,fired) VALUES (?1,?2,?3,?4)",
                params![
                    i(&r, "id"),
                    i(&r, "item_id"),
                    s(&r, "remind_at"),
                    b(&r, "fired")
                ],
            )?;
        }
        for n in &notarizations {
            tx.execute(
                "INSERT INTO notarizations (id,item_id,project_id,snapshot,salt,commitment,network,contract_address,status,tx_hash,block_height,block_time_ms,error,created_at)
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14)",
                params![
                    n.id, n.item_id, n.project_id, n.snapshot, &n.salt[..], &n.commitment[..],
                    n.network, n.contract_address, n.status.as_str(), n.tx_hash, n.block_height,
                    n.block_time_ms, n.error, n.created_at
                ],
            )?;
        }
        if version >= 5 {
            let project_ids = projects.iter().filter_map(|p| i(p, "id")).collect();
            let report = crate::habit::restore_json(&tx, json, &project_ids)?;
            if report != Default::default() {
                log::warn!("restoring habits: {report:?}");
            }
            if let Some(seals) = json.get("habit_seals").filter(|s| !s.is_null()) {
                crate::habit_seal::restore_json(&tx, seals)?;
            }
            if let Some(stakes) = json.get("habit_stakes").filter(|s| !s.is_null()) {
                crate::habit_stake::restore_json(&tx, stakes)?;
            }
        } else {
            tx.execute("UPDATE habits SET project_id = NULL", [])?;
        }
        match json.get("teams").filter(|t| version >= 4 && !t.is_null()) {
            Some(teams) => crate::team::db::restore_json(&tx, teams)?,
            None => {
                tx.execute("UPDATE teams SET project_id = NULL", [])?;
            }
        }
        // Validates every reference before committing.
        let broken: Option<String> = tx
            .query_row(
                "SELECT \"table\" FROM pragma_foreign_key_check LIMIT 1",
                [],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(table) = broken {
            bail!("backup is inconsistent (broken reference in {table})");
        }
        tx.commit()?;
        self.reload()
    }

    /// Delete everything and start again with an empty Inbox.
    pub fn clear_all(&mut self) -> Result<()> {
        let tx = self.conn.transaction()?;
        tx.execute_batch(
            "DELETE FROM auto_reminders_fired; DELETE FROM reminders; DELETE FROM attachments; DELETE FROM item_labels;
             DELETE FROM items; DELETE FROM sections; DELETE FROM labels; DELETE FROM projects;
             UPDATE teams SET project_id = NULL;
             DELETE FROM habit_checks; DELETE FROM habits;
             INSERT INTO projects (name,color,emoji,is_inbox,child_order) VALUES ('Inbox','blue','',1,0);",
        )?;
        tx.commit()?;
        self.reload()
    }

    pub fn restore_from_file(&mut self, path: &Path) -> Result<()> {
        let text =
            std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
        let json: serde_json::Value =
            serde_json::from_str(&text).context("backup is not valid JSON")?;
        self.restore_from_json(&json)
    }

    // ----- productivity ----------------------------------------------------

    /// Tasks completed on each of the last `days` days (oldest first).
    pub fn completed_per_day(&self, days: u64, until: NaiveDate) -> Vec<(NaiveDate, usize)> {
        (0..days)
            .rev()
            .map(|back| {
                let d = until - chrono::Days::new(back);
                (
                    d,
                    self.items
                        .iter()
                        .filter(|i| i.checked && i.completed_date() == Some(d))
                        .count(),
                )
            })
            .collect()
    }

    pub fn completed_between(&self, from: NaiveDate, to: NaiveDate) -> usize {
        self.items
            .iter()
            .filter(|i| i.checked && i.completed_date().is_some_and(|d| d >= from && d <= to))
            .count()
    }

    /// Consecutive days, ending today (or yesterday if today has none yet),
    /// with at least `goal` completions (minimum 1).
    pub fn streak(&self, goal: usize, today: NaiveDate) -> usize {
        let goal = goal.max(1);
        let count = |d: NaiveDate| {
            self.items
                .iter()
                .filter(|i| i.checked && i.completed_date() == Some(d))
                .count()
        };
        let mut day = if count(today) >= goal {
            today
        } else {
            today - chrono::Days::new(1)
        };
        let mut streak = 0;
        while count(day) >= goal {
            streak += 1;
            day = day - chrono::Days::new(1);
        }
        streak
    }
}

/// One notarization from a v3 backup. Strict: a damaged salt or snapshot
/// would silently make the proof impossible to produce.
fn backup_notarization(v: &serde_json::Value) -> Result<Notarization> {
    let s = |k: &str| v.get(k).and_then(|x| x.as_str());
    let i = |k: &str| v.get(k).and_then(|x| x.as_i64());
    let req = |k: &str| s(k).with_context(|| format!("notarization without {k}"));
    let id = i("id").context("notarization without id")?;
    let bad = |k: &str| format!("notarization {id}: bad {k}");
    Ok(Notarization {
        id,
        item_id: i("item_id"),
        project_id: i("project_id"),
        snapshot: crate::notary::from_base64(req("snapshot")?).with_context(|| bad("snapshot"))?,
        salt: crate::notary::from_hex32(req("salt")?).with_context(|| bad("salt"))?,
        commitment: crate::notary::from_hex32(req("commitment")?)
            .with_context(|| bad("commitment"))?,
        network: req("network")?.to_string(),
        contract_address: s("contract_address").unwrap_or("").to_string(),
        status: NotarizationStatus::parse(s("status").unwrap_or("")),
        tx_hash: s("tx_hash").map(String::from),
        block_height: i("block_height"),
        block_time_ms: i("block_time_ms"),
        error: s("error").map(String::from),
        created_at: s("created_at").map(String::from).unwrap_or_else(now_string),
    })
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn store() -> Store {
        Store::open(Connection::open_in_memory().unwrap()).unwrap()
    }

    #[test]
    fn seeds_inbox_and_welcome_project() {
        let s = store();
        assert!(s.projects.iter().any(|p| p.is_inbox));
        assert!(s.projects.iter().any(|p| p.name == "Meet Metis"));
        assert!(!s.items.is_empty());
        // No emoji, so a fresh install in Midnight Mono has no colour.
        assert!(s.projects.iter().all(|p| p.emoji.is_empty()));
    }

    #[test]
    fn add_complete_and_delete_item() {
        let mut s = store();
        let inbox = s.inbox_id();
        let before = s.open_count(inbox);
        let id = s
            .add_item(NewItem {
                priority: 2,
                due: Some(today()),
                ..NewItem::new(inbox, "Buy milk")
            })
            .unwrap();
        assert_eq!(s.open_count(inbox), before + 1);
        assert_eq!(s.item(id).unwrap().priority, 2);
        s.set_checked(id, true).unwrap();
        assert_eq!(s.open_count(inbox), before);
        assert!(s.item(id).unwrap().completed_at.is_some());
        s.delete_item(id).unwrap();
        assert!(s.item(id).is_none());
    }

    #[test]
    fn due_time_round_trips() {
        let mut s = store();
        let inbox = s.inbox_id();
        let t = NaiveTime::from_hms_opt(9, 30, 0).unwrap();
        let id = s
            .add_item(NewItem {
                due: Some(today()),
                due_time: Some(t),
                ..NewItem::new(inbox, "call")
            })
            .unwrap();
        assert_eq!(s.item(id).unwrap().due_time, Some(t));
        assert_eq!(
            s.item(id).unwrap().due_datetime(),
            Some(today().and_time(t))
        );
    }

    #[test]
    fn deleting_parent_cascades_to_subtasks() {
        let mut s = store();
        let inbox = s.inbox_id();
        let parent = s.add_item(NewItem::new(inbox, "parent")).unwrap();
        let child = s
            .add_item(NewItem {
                parent_id: Some(parent),
                ..NewItem::new(inbox, "child")
            })
            .unwrap();
        s.delete_item(parent).unwrap();
        assert!(s.item(child).is_none());
    }

    #[test]
    fn labels_round_trip() {
        let mut s = store();
        let inbox = s.inbox_id();
        let l = s.add_label("deep-work").unwrap();
        let id = s
            .add_item(NewItem {
                labels: &[l],
                ..NewItem::new(inbox, "focus")
            })
            .unwrap();
        assert_eq!(s.item(id).unwrap().labels, vec![l]);
        let mut item = s.item(id).unwrap().clone();
        item.labels.clear();
        s.update_item(&item).unwrap();
        assert!(s.item(id).unwrap().labels.is_empty());
    }

    #[test]
    fn new_task_position_start_sorts_first() {
        let mut s = store();
        let inbox = s.inbox_id();
        let first = s
            .add_item(NewItem {
                at_start: true,
                ..NewItem::new(inbox, "top")
            })
            .unwrap();
        assert_eq!(s.root_items(inbox, None, false)[0].id, first);
    }

    #[test]
    fn move_item_reorders_and_changes_section() {
        let mut s = store();
        let p = s.add_project("P", "", "blue").unwrap();
        let sec = s.add_section(p, "S").unwrap();
        let a = s.add_item(NewItem::new(p, "a")).unwrap();
        let b = s.add_item(NewItem::new(p, "b")).unwrap();
        let c = s.add_item(NewItem::new(p, "c")).unwrap();
        let sub = s
            .add_item(NewItem {
                parent_id: Some(c),
                ..NewItem::new(p, "c.1")
            })
            .unwrap();
        // c before a
        s.move_item(c, p, None, Some(a)).unwrap();
        let order: Vec<Id> = s.root_items(p, None, true).iter().map(|i| i.id).collect();
        assert_eq!(order, vec![c, a, b]);
        // b into the section; its order there is first
        s.move_item(b, p, Some(sec), None).unwrap();
        assert_eq!(s.item(b).unwrap().section_id, Some(sec));
        // subtasks follow a move to another project
        let q = s.add_project("Q", "", "red").unwrap();
        s.move_item(c, q, None, None).unwrap();
        assert_eq!(s.item(sub).unwrap().project_id, q);
    }

    #[test]
    fn explicit_and_automatic_reminders() {
        let mut s = store();
        let inbox = s.inbox_id();
        let t = NaiveTime::from_hms_opt(10, 0, 0).unwrap();
        let day = NaiveDate::from_ymd_opt(2030, 1, 1).unwrap();
        let id = s
            .add_item(NewItem {
                due: Some(day),
                due_time: Some(t),
                ..NewItem::new(inbox, "meet")
            })
            .unwrap();
        let r = s
            .add_reminder(id, day.and_hms_opt(9, 0, 0).unwrap())
            .unwrap();
        let at = |h, m| day.and_hms_opt(h, m, 0).unwrap();
        assert!(s.due_reminders(at(8, 59), Some(30)).unwrap().is_empty());
        assert_eq!(
            s.due_reminders(at(9, 0), Some(30)).unwrap(),
            vec![DueReminder::Explicit {
                reminder_id: r,
                item_id: id
            }]
        );
        let due = s.due_reminders(at(9, 31), Some(30)).unwrap();
        assert_eq!(due.len(), 2);
        for d in &due {
            s.mark_fired(d).unwrap();
        }
        assert!(s.due_reminders(at(9, 45), Some(30)).unwrap().is_empty());
        // Disabled automatic reminders → only explicit ones count.
        let id2 = s
            .add_item(NewItem {
                due: Some(day),
                due_time: Some(t),
                ..NewItem::new(inbox, "b")
            })
            .unwrap();
        assert!(s.due_reminders(at(10, 0), None).unwrap().is_empty());
        assert_eq!(s.due_reminders(at(10, 0), Some(0)).unwrap().len(), 1);
        let _ = id2;
    }

    #[test]
    fn backup_restore_round_trip() {
        let mut s = store();
        let inbox = s.inbox_id();
        let l = s.add_label("x").unwrap();
        let id = s
            .add_item(NewItem {
                labels: &[l],
                ..NewItem::new(inbox, "keep me")
            })
            .unwrap();
        s.add_reminder(id, now()).unwrap();
        let mut item = s.item(id).unwrap().clone();
        item.deadline = Some(today());
        s.update_item(&item).unwrap();
        s.add_attachment(id, "/tmp/plan.pdf").unwrap();
        let notarized = crate::notary::prepare(&mut s, crate::notary::Target::Task(id))
            .unwrap()
            .id;
        let tx = NotarizationTx {
            tx_hash: Some("ab".repeat(32)),
            block_height: Some(7),
            block_time_ms: None,
        };
        s.update_notarization(notarized, NotarizationStatus::Submitted, &tx, None)
            .unwrap();
        let before = s.notarization(notarized).unwrap().clone();
        let json = s.to_backup_json();
        assert_eq!(json["version"], 5);
        let count = s.items.len();
        s.add_item(NewItem::new(inbox, "added after backup"))
            .unwrap();
        crate::notary::prepare(&mut s, crate::notary::Target::Task(id)).unwrap();
        s.restore_from_json(&json).unwrap();
        assert_eq!(s.items.len(), count);
        assert_eq!(s.item(id).unwrap().labels, vec![l]);
        assert_eq!(s.reminders_of(id).len(), 1);
        assert_eq!(s.item(id).unwrap().deadline, Some(today()));
        assert_eq!(s.attachments_of(id)[0].path, "/tmp/plan.pdf");
        // Notarizations are replaced by the backup's, salt and all.
        assert_eq!(s.notarizations.len(), 1);
        let after = s.notarization(notarized).unwrap();
        assert_eq!(after.item_id, Some(id));
        assert_eq!(
            (&after.snapshot, after.salt, after.commitment),
            (&before.snapshot, before.salt, before.commitment)
        );
        assert_eq!(after.status, NotarizationStatus::Submitted);
        assert_eq!((&after.tx_hash, after.block_height), (&tx.tx_hash, Some(7)));
        assert_eq!(after.created_at, before.created_at);
    }

    #[test]
    fn older_backups_keep_existing_notarizations() {
        let mut s = store();
        let inbox = s.inbox_id();
        let mut json = s.to_backup_json();
        json["version"] = 2.into();
        json.as_object_mut().unwrap().remove("notarizations");
        let id = s.add_item(NewItem::new(inbox, "t")).unwrap();
        let n = crate::notary::prepare(&mut s, crate::notary::Target::Task(id))
            .unwrap()
            .id;
        s.restore_from_json(&json).unwrap();
        assert!(s.item(id).is_none());
        let kept = s.notarization(n).expect("v2 restore keeps notarizations");
        assert_eq!(kept.item_id, None, "link to the replaced task is cleared");
    }

    #[test]
    fn restore_rejects_damaged_notarizations() {
        let mut s = store();
        let inbox = s.inbox_id();
        let id = s.add_item(NewItem::new(inbox, "t")).unwrap();
        crate::notary::prepare(&mut s, crate::notary::Target::Task(id)).unwrap();
        let mut json = s.to_backup_json();
        json["notarizations"][0]["salt"] = "abcd".into();
        let err = s.restore_from_json(&json).unwrap_err();
        assert!(format!("{err:#}").contains("bad salt"), "{err:#}");
        assert_eq!(
            s.notarizations.len(),
            1,
            "failed restore leaves data untouched"
        );
    }

    #[test]
    fn backups_never_overwrite_each_other() {
        let s = store();
        let dir = std::env::temp_dir().join(format!("metis-backup-names-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let paths: Vec<PathBuf> = (0..3).map(|_| s.backup_to(&dir).unwrap()).collect();
        assert_eq!(
            paths.iter().collect::<std::collections::HashSet<_>>().len(),
            3
        );
        assert!(paths.iter().all(|p| p.exists()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn restore_rejects_foreign_json() {
        let mut s = store();
        let before = s.items.len();
        assert!(
            s.restore_from_json(&serde_json::json!({"hello": 1}))
                .is_err()
        );
        let broken = serde_json::json!({"version": 2, "projects": [{"id": 1, "name": "Inbox", "is_inbox": true}],
            "items": [{"id": 5, "project_id": 99, "content": "orphan"}]});
        assert!(s.restore_from_json(&broken).is_err());
        assert_eq!(
            s.items.len(),
            before,
            "failed restore leaves data untouched"
        );
    }

    #[test]
    fn productivity_counts_and_streak() {
        let mut s = store();
        let inbox = s.inbox_id();
        let today = NaiveDate::from_ymd_opt(2030, 5, 10).unwrap();
        for (days_ago, n) in [(0u64, 2usize), (1, 3), (2, 1), (4, 5)] {
            for k in 0..n {
                let id = s
                    .add_item(NewItem::new(inbox, &format!("t{days_ago}{k}")))
                    .unwrap();
                let d = today - chrono::Days::new(days_ago);
                s.conn
                    .execute(
                        "UPDATE items SET checked=1, completed_at=?2 WHERE id=?1",
                        params![id, format!("{}T12:00:00", d.format("%Y-%m-%d"))],
                    )
                    .unwrap();
            }
        }
        s.reload().unwrap();
        let per_day = s.completed_per_day(5, today);
        assert_eq!(
            per_day.iter().map(|(_, n)| *n).collect::<Vec<_>>(),
            vec![5, 0, 1, 3, 2]
        );
        assert_eq!(s.completed_between(today - chrono::Days::new(2), today), 6);
        assert_eq!(s.streak(1, today), 3);
        assert_eq!(s.streak(2, today), 2);
    }
}
