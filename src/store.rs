//! Local data store.
//!
//! Same object model as Planify (`core/Objects`): projects (nestable), sections,
//! items (tasks, nestable as subtasks) and labels. Everything lives in a single
//! SQLite file; the whole dataset is cached in memory and every mutation is
//! written through immediately.

use std::path::PathBuf;

use anyhow::{Context as _, Result};
use chrono::{Local, NaiveDate};
use rusqlite::{Connection, params};

pub type Id = i64;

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
    /// 1 (highest) – 4 (none), like Planify/Todoist.
    pub priority: u8,
    /// Due date, `YYYY-MM-DD`.
    pub due: Option<NaiveDate>,
    pub pinned: bool,
    pub checked: bool,
    pub completed_at: Option<String>,
    pub added_at: String,
    pub child_order: i64,
    pub labels: Vec<Id>,
}

#[derive(Clone, Debug)]
pub struct Label {
    pub id: Id,
    pub name: String,
    pub color: String,
}

/// Arguments for [`Store::add_item`].
pub struct NewItem<'a> {
    pub project_id: Id,
    pub section_id: Option<Id>,
    pub parent_id: Option<Id>,
    pub content: &'a str,
    pub priority: u8,
    pub due: Option<NaiveDate>,
    pub labels: &'a [Id],
    /// Insert before existing items ("New Task Position: Start").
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
            labels: &[],
            at_start: false,
        }
    }
}

/// Seed row: (section, content, description, priority, due, pinned).
type SeedRow<'a> = (Option<Id>, &'a str, &'a str, u8, Option<String>, bool);

pub struct Store {
    conn: Connection,
    pub projects: Vec<Project>,
    pub sections: Vec<Section>,
    pub items: Vec<Item>,
    pub labels: Vec<Label>,
}

pub fn today() -> NaiveDate {
    Local::now().date_naive()
}

fn now_string() -> String {
    Local::now().format("%Y-%m-%dT%H:%M:%S").to_string()
}

impl Store {
    pub fn data_dir() -> PathBuf {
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
             );",
        )?;
        let mut store = Store {
            conn,
            projects: vec![],
            sections: vec![],
            items: vec![],
            labels: vec![],
        };
        store.reload()?;
        if !store.projects.iter().any(|p| p.is_inbox) {
            store.seed()?;
            store.reload()?;
        }
        Ok(store)
    }

    fn reload(&mut self) -> Result<()> {
        let mut stmt = self.conn.prepare(
            "SELECT id,name,description,color,emoji,parent_id,child_order,is_inbox,is_favorite,is_archived,collapsed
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
            "SELECT id,project_id,section_id,parent_id,content,description,priority,due,pinned,checked,completed_at,added_at,child_order
             FROM items ORDER BY child_order, id",
        )?;
        let mut items: Vec<Item> = stmt
            .query_map([], |r| {
                let due: Option<String> = r.get(7)?;
                Ok(Item {
                    id: r.get(0)?,
                    project_id: r.get(1)?,
                    section_id: r.get(2)?,
                    parent_id: r.get(3)?,
                    content: r.get(4)?,
                    description: r.get(5)?,
                    priority: r.get::<_, i64>(6)?.clamp(1, 4) as u8,
                    due: due.and_then(|d| {
                        NaiveDate::parse_from_str(&d[..10.min(d.len())], "%Y-%m-%d").ok()
                    }),
                    pinned: r.get(8)?,
                    checked: r.get(9)?,
                    completed_at: r.get(10)?,
                    added_at: r.get(11)?,
                    child_order: r.get(12)?,
                    labels: vec![],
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
        Ok(())
    }

    /// First-run content, the Metis counterpart of Planify's "Meet Planify".
    fn seed(&mut self) -> Result<()> {
        let tx = self.conn.transaction()?;
        tx.execute(
            "INSERT INTO projects (name,color,emoji,is_inbox,child_order) VALUES ('Inbox','blue','',1,0)",
            [],
        )?;
        tx.execute(
            "INSERT INTO projects (name,description,color,emoji,child_order) VALUES (?1,?2,'grape','🚀',1)",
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
        tx.execute("INSERT INTO sections (project_id,name,section_order) VALUES (?1,'Boost your productivity',1)", [meet])?;
        let boost = tx.last_insert_rowid();
        for (name, color) in [("work", "blue"), ("home", "green"), ("errand", "orange")] {
            tx.execute(
                "INSERT INTO labels (name,color) VALUES (?1,?2)",
                params![name, color],
            )?;
        }
        let today = today();
        let fmt = |d: NaiveDate| d.format("%Y-%m-%d").to_string();
        let rows: [SeedRow; 9] = [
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
            (Some(boost), "Set timely reminders!", "", 4, None, false),
        ];
        let now = now_string();
        for (order, (section, content, desc, prio, due, pinned)) in rows.iter().enumerate() {
            tx.execute(
                "INSERT INTO items (project_id,section_id,content,description,priority,due,pinned,added_at,child_order)
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)",
                params![meet, section, content, desc, prio, due, pinned, now, order as i64],
            )?;
        }
        tx.execute("INSERT INTO item_labels (item_id,label_id) SELECT i.id, l.id FROM items i, labels l WHERE i.content='Add labels to your tasks!' AND l.name IN ('work','home')", [])?;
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

    // ----- mutations -------------------------------------------------------

    pub fn add_item(&mut self, new: NewItem<'_>) -> Result<Id> {
        let NewItem {
            project_id,
            section_id,
            parent_id,
            content,
            priority,
            due,
            labels,
            at_start,
        } = new;
        let order = if at_start {
            self.items.iter().map(|i| i.child_order).min().unwrap_or(0) - 1
        } else {
            self.items.iter().map(|i| i.child_order).max().unwrap_or(0) + 1
        };
        self.conn.execute(
            "INSERT INTO items (project_id,section_id,parent_id,content,priority,due,added_at,child_order)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
            params![
                project_id,
                section_id,
                parent_id,
                content,
                priority,
                due.map(|d| d.format("%Y-%m-%d").to_string()),
                now_string(),
                order
            ],
        )?;
        let id = self.conn.last_insert_rowid();
        for label in labels {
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
        self.conn.execute(
            "UPDATE items SET content=?2, description=?3, priority=?4, due=?5, pinned=?6, project_id=?7, section_id=?8 WHERE id=?1",
            params![
                item.id,
                item.content,
                item.description,
                item.priority,
                item.due.map(|d| d.format("%Y-%m-%d").to_string()),
                item.pinned,
                item.project_id,
                item.section_id
            ],
        )?;
        self.conn
            .execute("DELETE FROM item_labels WHERE item_id=?1", [item.id])?;
        for label in &item.labels {
            self.conn.execute(
                "INSERT OR IGNORE INTO item_labels (item_id,label_id) VALUES (?1,?2)",
                params![item.id, label],
            )?;
        }
        self.reload()
    }

    pub fn delete_item(&mut self, id: Id) -> Result<()> {
        self.conn.execute("DELETE FROM items WHERE id=?1", [id])?;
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

    /// Write a JSON backup of the whole database. Returns the file path.
    pub fn backup_to(&self, dir: &std::path::Path) -> Result<PathBuf> {
        std::fs::create_dir_all(dir)?;
        let path = dir.join(format!(
            "metis-backup-{}.json",
            Local::now().format("%Y%m%d-%H%M%S")
        ));
        let json = serde_json::json!({
            "version": 1,
            "projects": self.projects.iter().map(|p| serde_json::json!({
                "id": p.id, "name": p.name, "description": p.description, "color": p.color,
                "emoji": p.emoji, "parent_id": p.parent_id, "child_order": p.child_order,
                "is_inbox": p.is_inbox, "is_favorite": p.is_favorite, "is_archived": p.is_archived,
            })).collect::<Vec<_>>(),
            "sections": self.sections.iter().map(|s| serde_json::json!({
                "id": s.id, "project_id": s.project_id, "name": s.name, "section_order": s.section_order,
            })).collect::<Vec<_>>(),
            "items": self.items.iter().map(|i| serde_json::json!({
                "id": i.id, "project_id": i.project_id, "section_id": i.section_id, "parent_id": i.parent_id,
                "content": i.content, "description": i.description, "priority": i.priority,
                "due": i.due.map(|d| d.format("%Y-%m-%d").to_string()), "pinned": i.pinned,
                "checked": i.checked, "completed_at": i.completed_at, "added_at": i.added_at,
                "labels": i.labels,
            })).collect::<Vec<_>>(),
            "labels": self.labels.iter().map(|l| serde_json::json!({
                "id": l.id, "name": l.name, "color": l.color,
            })).collect::<Vec<_>>(),
        });
        std::fs::write(&path, serde_json::to_vec_pretty(&json)?)?;
        Ok(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> Store {
        Store::open(Connection::open_in_memory().unwrap()).unwrap()
    }

    #[test]
    fn seeds_inbox_and_welcome_project() {
        let s = store();
        assert!(s.projects.iter().any(|p| p.is_inbox));
        assert!(s.projects.iter().any(|p| p.name == "Meet Metis"));
        assert!(!s.items.is_empty());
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
}
