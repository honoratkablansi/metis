//! Import from another task app.
//!
//! Two sources are supported:
//! - its SQLite database (see [`EXTERNAL_APP_ID`] for the location,
//!   or the Flatpak equivalent), opened **read-only**;
//! - one of its backup files (JSON written by its Backups page).
//!
//! Both are normalised into [`ExternalData`] and then inserted in one
//! transaction. The other app's ids are strings; Metis assigns new integer ids.
//! Its Inbox merges into the Metis Inbox; every other project is added.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, bail};
use rusqlite::{Connection, OpenFlags, params};

use crate::store::{Id, Store, format_due, now_string, parse_due};

#[derive(Debug, Default)]
pub struct ExternalData {
    pub labels: Vec<PLabel>,
    pub projects: Vec<PProject>,
    pub sections: Vec<PSection>,
    pub items: Vec<PItem>,
    pub reminders: Vec<PReminder>,
}

#[derive(Debug, Default, Clone)]
pub struct PLabel {
    pub id: String,
    pub name: String,
    pub color: String,
}

#[derive(Debug, Default, Clone)]
pub struct PProject {
    pub id: String,
    pub name: String,
    pub color: String,
    pub emoji: String,
    pub description: String,
    pub parent_id: String,
    pub child_order: i64,
    pub inbox: bool,
    pub archived: bool,
    pub favorite: bool,
    pub collapsed: bool,
    pub board: bool,
}

#[derive(Debug, Default, Clone)]
pub struct PSection {
    pub id: String,
    pub project_id: String,
    pub name: String,
    pub order: i64,
    pub collapsed: bool,
}

#[derive(Debug, Default, Clone)]
pub struct PItem {
    pub id: String,
    pub project_id: String,
    pub section_id: String,
    pub parent_id: String,
    pub content: String,
    pub description: String,
    /// The other app's stored priority: 4 = highest … 1 = none.
    pub priority: i64,
    /// Raw `due` value: the DueDate JSON (or a bare date string).
    pub due: String,
    pub added_at: String,
    pub completed_at: String,
    pub child_order: i64,
    pub checked: bool,
    pub pinned: bool,
    /// Label references: ids (database) or names (backup).
    pub labels: Vec<String>,
    /// `deadline_date` (may be empty).
    pub deadline: String,
}

#[derive(Debug, Default, Clone)]
pub struct PReminder {
    pub item_id: String,
    pub due: String,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct ImportReport {
    pub projects: usize,
    pub sections: usize,
    pub tasks: usize,
    pub labels: usize,
    pub reminders: usize,
    /// Existing tasks updated to match the backup.
    pub replaced: usize,
    /// Existing tasks left unchanged.
    pub skipped: usize,
    /// Subtasks whose parent is not in the file; imported as normal tasks.
    pub orphaned_subtasks: usize,
}

impl std::fmt::Display for ImportReport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let plural =
            |n: usize, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
        let mut parts = Vec::new();
        for (n, one, many) in [
            (self.tasks, "new task", "new tasks"),
            (self.replaced, "task replaced", "tasks replaced"),
            (self.skipped, "existing task kept", "existing tasks kept"),
            (self.projects, "new project", "new projects"),
            (self.sections, "new section", "new sections"),
            (self.labels, "new label", "new labels"),
            (self.reminders, "reminder", "reminders"),
        ] {
            if n > 0 {
                parts.push(plural(n, one, many));
            }
        }
        if parts.is_empty() {
            parts.push("nothing new".to_string());
        }
        write!(f, "{}", parts.join(", "))?;
        if self.orphaned_subtasks > 0 {
            write!(
                f,
                " ({} whose parent is missing kept as normal task{})",
                plural(self.orphaned_subtasks, "subtask", "subtasks"),
                if self.orphaned_subtasks == 1 { "" } else { "s" }
            )?;
        }
        Ok(())
    }
}

/// The other app's application ID. Its data lives in a folder of this name
/// (`~/.local/share/<id>/`, or under `~/.var/app/<id>/` for the Flatpak), so
/// the name has to appear here to find it.
pub const EXTERNAL_APP_ID: &str = "io.github.alainm23.planify";

/// Prefix of the provenance stored for imported rows (`<prefix><their id>`).
/// Kept as first written: existing databases hold it, and re-imports match
/// on it.
pub const EXTERNAL_REF_PREFIX: &str = "planify:";

/// Default locations of the other app's database (native, then Flatpak).
pub fn external_db_candidates() -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Some(data) = dirs::data_dir() {
        out.push(data.join(EXTERNAL_APP_ID).join("database.db"));
    }
    if let Some(home) = dirs::home_dir() {
        out.push(home.join(format!(
            ".var/app/{EXTERNAL_APP_ID}/data/{EXTERNAL_APP_ID}/database.db"
        )));
    }
    out
}

/// A backup file of the other app found on disk.
#[derive(Clone, Debug)]
pub struct ExternalBackupFile {
    pub path: PathBuf,
    /// The other app's own export date (`date` field), if present.
    pub date: String,
    pub tasks: usize,
    pub projects: usize,
}

/// The other app's backup folders (native, then Flatpak).
pub fn external_backup_dirs() -> Vec<PathBuf> {
    external_db_candidates()
        .into_iter()
        .filter_map(|db| db.parent().map(|d| d.join("backups")))
        .collect()
}

/// Every readable backup of the other app, newest first.
pub fn find_external_backups() -> Vec<ExternalBackupFile> {
    let mut out: Vec<(std::time::SystemTime, ExternalBackupFile)> = Vec::new();
    for dir in external_backup_dirs() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for path in entries.filter_map(|e| e.ok().map(|e| e.path())) {
            if path.extension().is_none_or(|e| e != "json") {
                continue;
            }
            let Some(json) = std::fs::read(&path)
                .ok()
                .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
            else {
                continue;
            };
            let Ok(data) = read_external_backup(&json) else {
                continue;
            };
            let modified = std::fs::metadata(&path)
                .and_then(|m| m.modified())
                .unwrap_or(std::time::UNIX_EPOCH);
            out.push((
                modified,
                ExternalBackupFile {
                    date: json
                        .get("date")
                        .and_then(|d| d.as_str())
                        .unwrap_or("")
                        .to_string(),
                    tasks: data.items.len(),
                    projects: data.projects.iter().filter(|p| !p.inbox).count(),
                    path,
                },
            ));
        }
    }
    out.sort_by_key(|a| std::cmp::Reverse(a.0));
    out.into_iter().map(|(_, f)| f).collect()
}

/// What a file dropped on the window is.
#[derive(Debug, PartialEq, Eq)]
pub enum FileKind {
    MetisBackup,
    External,
    Unknown,
}

pub fn detect_file(path: &Path) -> FileKind {
    let Ok(bytes) = std::fs::read(path) else {
        return FileKind::Unknown;
    };
    if bytes.starts_with(b"SQLite format 3\0") {
        return if read_external_db(path).is_ok() {
            FileKind::External
        } else {
            FileKind::Unknown
        };
    }
    let Ok(json) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
        return FileKind::Unknown;
    };
    if json.get("app").and_then(|a| a.as_str()) == Some("metis")
        || (json.get("version").and_then(|v| v.as_i64()).is_some()
            && json.get("projects").is_some())
    {
        FileKind::MetisBackup
    } else if read_external_backup(&json).is_ok() {
        FileKind::External
    } else {
        FileKind::Unknown
    }
}

pub fn find_external_db() -> Option<PathBuf> {
    external_db_candidates().into_iter().find(|p| p.is_file())
}

/// Extract the `date` field from the DueDate JSON (or accept a bare date).
fn due_date_string(raw: &str) -> String {
    let raw = raw.trim();
    if raw.starts_with('{') {
        serde_json::from_str::<serde_json::Value>(raw)
            .ok()
            .and_then(|v| v.get("date").and_then(|d| d.as_str()).map(String::from))
            .unwrap_or_default()
    } else {
        raw.to_string()
    }
}

/// The other app writes midnight for date-only dues; treat 00:00 as "no time".
fn convert_due(raw: &str) -> Option<String> {
    let (date, time) = parse_due(&due_date_string(raw));
    let time = time.filter(|t| *t != chrono::NaiveTime::MIN);
    format_due(date, time)
}

/// Keep `YYYY-MM-DDTHH:MM:SS`, dropping any timezone suffix.
fn convert_datetime(raw: &str) -> Option<String> {
    let raw = raw.trim().replace(' ', "T");
    if raw.len() >= 19
        && chrono::NaiveDateTime::parse_from_str(&raw[..19], "%Y-%m-%dT%H:%M:%S").is_ok()
    {
        Some(raw[..19].to_string())
    } else if raw.len() >= 10 && chrono::NaiveDate::parse_from_str(&raw[..10], "%Y-%m-%d").is_ok() {
        Some(format!("{}T00:00:00", &raw[..10]))
    } else {
        None
    }
}

// ----- readers ----------------------------------------------------------------

fn has_column(conn: &Connection, table: &str, column: &str) -> Result<bool> {
    Ok(conn
        .prepare(&format!(
            "SELECT 1 FROM pragma_table_info('{table}') WHERE name=?1"
        ))?
        .exists([column])?)
}

/// Read the other app's database without modifying it.
pub fn read_external_db(path: &Path) -> Result<ExternalData> {
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .with_context(|| format!("opening {}", path.display()))?;
    let tables: Vec<String> = conn
        .prepare("SELECT name FROM sqlite_master WHERE type='table'")?
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    for t in ["Projects", "Items", "Labels", "Sections"] {
        if !tables.iter().any(|x| x == t) {
            bail!(
                "{} is not a supported database (missing table {t})",
                path.display()
            );
        }
    }
    let text = |r: &rusqlite::Row, i: usize| -> rusqlite::Result<String> {
        Ok(r.get::<_, Option<String>>(i)?.unwrap_or_default())
    };
    let int = |r: &rusqlite::Row, i: usize| -> rusqlite::Result<i64> {
        Ok(r.get::<_, Option<i64>>(i)?.unwrap_or(0))
    };

    let labels = conn
        .prepare("SELECT id,name,color FROM Labels WHERE COALESCE(is_deleted,0)=0")?
        .query_map([], |r| {
            Ok(PLabel {
                id: text(r, 0)?,
                name: text(r, 1)?,
                color: text(r, 2)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    let projects = conn
        .prepare(
            "SELECT id,name,color,emoji,description,parent_id,child_order,inbox_project,is_archived,is_favorite,collapsed,view_style
             FROM Projects WHERE COALESCE(is_deleted,0)=0",
        )?
        .query_map([], |r| {
            Ok(PProject {
                id: text(r, 0)?,
                name: text(r, 1)?,
                color: text(r, 2)?,
                emoji: text(r, 3)?,
                description: text(r, 4)?,
                parent_id: text(r, 5)?,
                child_order: int(r, 6)?,
                inbox: int(r, 7)? != 0,
                archived: int(r, 8)? != 0,
                favorite: int(r, 9)? != 0,
                collapsed: int(r, 10)? != 0,
                board: text(r, 11)?.to_lowercase().contains("board"),
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    let sections = conn
        .prepare(
            "SELECT id,project_id,name,section_order,collapsed FROM Sections
             WHERE COALESCE(is_deleted,0)=0 AND COALESCE(is_archived,0)=0",
        )?
        .query_map([], |r| {
            Ok(PSection {
                id: text(r, 0)?,
                project_id: text(r, 1)?,
                name: text(r, 2)?,
                order: int(r, 3)?,
                collapsed: int(r, 4)? != 0,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    let deadline_col = if has_column(&conn, "Items", "deadline_date")? {
        "deadline_date"
    } else {
        "''"
    };
    let trash = if has_column(&conn, "Items", "is_trash")? {
        "AND COALESCE(is_trash,0)=0"
    } else {
        ""
    };
    let items = conn
        .prepare(&format!(
            "SELECT id,project_id,section_id,parent_id,content,description,priority,due,added_at,completed_at,child_order,checked,pinned,labels,{deadline_col}
             FROM Items WHERE COALESCE(is_deleted,0)=0 {trash}"
        ))?
        .query_map([], |r| {
            Ok(PItem {
                id: text(r, 0)?,
                project_id: text(r, 1)?,
                section_id: text(r, 2)?,
                parent_id: text(r, 3)?,
                content: text(r, 4)?,
                description: text(r, 5)?,
                priority: int(r, 6)?,
                due: text(r, 7)?,
                added_at: text(r, 8)?,
                completed_at: text(r, 9)?,
                child_order: int(r, 10)?,
                checked: int(r, 11)? != 0,
                pinned: int(r, 12)? != 0,
                labels: text(r, 13)?.split(';').filter(|s| !s.is_empty()).map(String::from).collect(),
                deadline: text(r, 14)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    let reminders = if tables.iter().any(|t| t == "Reminders") {
        conn.prepare("SELECT item_id,due FROM Reminders WHERE COALESCE(is_deleted,0)=0")?
            .query_map([], |r| {
                Ok(PReminder {
                    item_id: text(r, 0)?,
                    due: text(r, 1)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?
    } else {
        Vec::new()
    };
    Ok(ExternalData {
        labels,
        projects,
        sections,
        items,
        reminders,
    })
}

/// Read the other app's backup (JSON).
pub fn read_external_backup(json: &serde_json::Value) -> Result<ExternalData> {
    if json.get("items").is_none() || json.get("projects").is_none() || json.get("app").is_some() {
        bail!("not a supported backup file");
    }
    let arr = |key: &str| {
        json.get(key)
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default()
    };
    let s = |v: &serde_json::Value, k: &str| match v.get(k) {
        Some(serde_json::Value::String(x)) => x.clone(),
        Some(serde_json::Value::Number(n)) => n.to_string(),
        _ => String::new(),
    };
    let i = |v: &serde_json::Value, k: &str| v.get(k).and_then(|x| x.as_i64()).unwrap_or(0);
    let b = |v: &serde_json::Value, k: &str| v.get(k).and_then(|x| x.as_bool()).unwrap_or(false);
    let live = |v: &serde_json::Value| !b(v, "is_deleted") && !b(v, "is_trash");

    let labels = arr("labels")
        .iter()
        .filter(|v| live(v))
        .map(|v| PLabel {
            id: s(v, "id"),
            name: s(v, "name"),
            color: s(v, "color"),
        })
        .collect();
    let projects = arr("projects")
        .iter()
        .filter(|v| live(v))
        .map(|v| PProject {
            id: s(v, "id"),
            name: s(v, "name"),
            color: s(v, "color"),
            emoji: s(v, "emoji"),
            description: s(v, "description"),
            parent_id: s(v, "parent_id"),
            child_order: i(v, "child_order"),
            inbox: b(v, "inbox_project"),
            archived: b(v, "is_archived"),
            favorite: b(v, "is_favorite"),
            collapsed: b(v, "collapsed"),
            board: s(v, "view_style").to_lowercase().contains("board"),
        })
        .collect();
    let sections = arr("sections")
        .iter()
        .filter(|v| live(v) && !b(v, "is_archived"))
        .map(|v| PSection {
            id: s(v, "id"),
            project_id: s(v, "project_id"),
            name: s(v, "name"),
            order: i(v, "section_order"),
            collapsed: b(v, "collapsed") || b(v, "is_collapsed"),
        })
        .collect();
    let items = arr("items")
        .iter()
        .filter(|v| live(v))
        .map(|v| PItem {
            id: s(v, "id"),
            project_id: s(v, "project_id"),
            section_id: s(v, "section_id"),
            parent_id: s(v, "parent_id"),
            content: s(v, "content"),
            description: s(v, "description"),
            priority: i(v, "priority"),
            due: s(v, "due"),
            added_at: s(v, "added_at"),
            completed_at: s(v, "completed_at"),
            child_order: i(v, "child_order"),
            checked: b(v, "checked"),
            pinned: b(v, "pinned"),
            labels: v
                .get("labels")
                .and_then(|l| l.as_array())
                .map(|l| {
                    l.iter()
                        .filter_map(|x| x.as_str().map(String::from))
                        .collect()
                })
                .unwrap_or_default(),
            deadline: s(v, "deadline_date"),
        })
        .collect();
    Ok(ExternalData {
        labels,
        projects,
        sections,
        items,
        reminders: Vec::new(),
    })
}

/// Detect the format of `path` and read it.
pub fn read_external_file(path: &Path) -> Result<ExternalData> {
    let bytes = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    if bytes.starts_with(b"SQLite format 3\0") {
        read_external_db(path)
    } else {
        let json: serde_json::Value = serde_json::from_slice(&bytes)
            .context("file is neither a supported database nor JSON")?;
        read_external_backup(&json)
    }
}

// ----- writer -------------------------------------------------------------------

/// What to do with tasks from the backup that already exist in Metis.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OnExisting {
    /// Update existing tasks to match the backup.
    Replace,
    /// Leave existing tasks alone; import only new ones.
    Skip,
}

fn external_ref(id: &str) -> String {
    format!("{EXTERNAL_REF_PREFIX}{id}")
}

/// How backup objects map onto rows that already exist in Metis.
#[derive(Debug, Default)]
struct Matches {
    projects: HashMap<String, Id>,
    sections: HashMap<String, Id>,
    items: HashMap<String, Id>,
}

/// Find existing Metis rows for backup objects: first by recorded provenance
/// (`source_ref`), then by name (projects, sections) or by title within the
/// same project (tasks) — the latter covers data imported before provenance
/// was recorded.
fn find_matches(store: &Store, data: &ExternalData) -> Result<Matches> {
    let refs = |table: &str| -> Result<HashMap<String, Id>> {
        let mut stmt = store.conn.prepare(&format!(
            "SELECT source_ref, id FROM {table} WHERE source_ref IS NOT NULL"
        ))?;
        let rows = stmt
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Id>(1)?)))?
            .collect::<rusqlite::Result<HashMap<_, _>>>()?;
        Ok(rows)
    };
    let (project_refs, section_refs, item_refs) =
        (refs("projects")?, refs("sections")?, refs("items")?);
    let inbox = store.inbox_id();
    let mut m = Matches::default();

    for p in &data.projects {
        let found = if p.inbox {
            Some(inbox)
        } else {
            project_refs.get(&external_ref(&p.id)).copied().or_else(|| {
                store
                    .projects
                    .iter()
                    .find(|x| !x.is_inbox && x.name.trim().eq_ignore_ascii_case(p.name.trim()))
                    .map(|x| x.id)
            })
        };
        if let Some(id) = found {
            m.projects.insert(p.id.clone(), id);
        }
    }
    for s in &data.sections {
        let found = section_refs.get(&external_ref(&s.id)).copied().or_else(|| {
            let project = m.projects.get(&s.project_id)?;
            store
                .sections
                .iter()
                .find(|x| {
                    x.project_id == *project && x.name.trim().eq_ignore_ascii_case(s.name.trim())
                })
                .map(|x| x.id)
        });
        if let Some(id) = found {
            m.sections.insert(s.id.clone(), id);
        }
    }
    let mut taken: std::collections::HashSet<Id> = std::collections::HashSet::new();
    for it in &data.items {
        let found = item_refs.get(&external_ref(&it.id)).copied().or_else(|| {
            let project = m.projects.get(&it.project_id)?;
            store
                .items
                .iter()
                .find(|x| {
                    x.project_id == *project
                        && x.content.trim() == it.content.trim()
                        && !taken.contains(&x.id)
                })
                .map(|x| x.id)
        });
        if let Some(id) = found
            && taken.insert(id)
        {
            m.items.insert(it.id.clone(), id);
        }
    }
    Ok(m)
}

/// Backup values of a task, converted to Metis conventions.
struct Converted {
    deadline: Option<String>,
    priority: i64,
    due: Option<String>,
    completed_at: Option<String>,
    added_at: String,
}

fn convert_item(it: &PItem) -> Converted {
    Converted {
        deadline: parse_due(&it.deadline)
            .0
            .map(|d| d.format("%Y-%m-%d").to_string()),
        priority: (5 - it.priority.clamp(1, 4)).clamp(1, 4),
        due: convert_due(&it.due),
        completed_at: if it.checked {
            convert_datetime(&it.completed_at).or_else(|| Some(now_string()))
        } else {
            None
        },
        added_at: convert_datetime(&it.added_at).unwrap_or_else(now_string),
    }
}

/// Labels of a backup task, as Metis label names (lower-cased for comparison).
fn backup_label_names(data: &ExternalData, it: &PItem) -> Vec<String> {
    let mut names: Vec<String> = it
        .labels
        .iter()
        .map(|r| {
            data.labels
                .iter()
                .find(|l| &l.id == r)
                .map(|l| l.name.clone())
                .unwrap_or_else(|| r.clone())
        })
        .map(|n| n.trim().to_lowercase())
        .filter(|n| !n.is_empty())
        .collect();
    names.sort();
    names.dedup();
    names
}

/// Does the existing task differ from the backup version?
fn differs(store: &Store, data: &ExternalData, it: &PItem, existing: &crate::store::Item) -> bool {
    let c = convert_item(it);
    let existing_due = crate::store::format_due(existing.due, existing.due_time);
    let mut existing_labels: Vec<String> = existing
        .labels
        .iter()
        .filter_map(|l| store.label(*l).map(|l| l.name.trim().to_lowercase()))
        .collect();
    existing_labels.sort();
    existing.content.trim() != it.content.trim()
        || existing.description != it.description
        || existing.priority as i64 != c.priority
        || existing_due != c.due
        || existing.checked != it.checked
        || existing.pinned != it.pinned
        || existing.deadline.map(|d| d.format("%Y-%m-%d").to_string()) != c.deadline
        || existing_labels != backup_label_names(data, it)
}

/// Preview of an import, shown before anything is written.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ImportPlan {
    pub new_projects: usize,
    pub new_sections: usize,
    pub new_tasks: usize,
    /// Tasks in the backup that already exist in Metis…
    pub existing_tasks: usize,
    /// …of which this many differ from the backup (would change on Replace).
    pub changed_tasks: usize,
    pub labels: usize,
    pub reminders: usize,
}

impl ImportPlan {
    pub fn is_empty(&self) -> bool {
        self.new_tasks == 0
            && self.existing_tasks == 0
            && self.new_projects == 0
            && self.labels == 0
    }

    /// True when the user must choose between replacing and skipping.
    pub fn needs_choice(&self) -> bool {
        self.existing_tasks > 0
    }
}

pub fn plan(store: &Store, data: &ExternalData) -> Result<ImportPlan> {
    let m = find_matches(store, data)?;
    let mut plan = ImportPlan {
        new_projects: data
            .projects
            .iter()
            .filter(|p| !p.inbox && !m.projects.contains_key(&p.id))
            .count(),
        new_sections: data
            .sections
            .iter()
            .filter(|s| {
                !m.sections.contains_key(&s.id)
                    && (data.projects.iter().any(|p| p.id == s.project_id))
            })
            .count(),
        labels: data
            .labels
            .iter()
            .filter(|l| !l.name.trim().is_empty())
            .count(),
        reminders: data.reminders.len(),
        ..Default::default()
    };
    for it in &data.items {
        match m.items.get(&it.id).and_then(|id| store.item(*id)) {
            Some(existing) => {
                plan.existing_tasks += 1;
                if differs(store, data, it, existing) {
                    plan.changed_tasks += 1;
                }
            }
            None => plan.new_tasks += 1,
        }
    }
    Ok(plan)
}

/// Insert `data` into the Metis store in one transaction. Tasks that already
/// exist are replaced or skipped according to `on_existing`.
pub fn apply(
    store: &mut Store,
    data: &ExternalData,
    on_existing: OnExisting,
) -> Result<ImportReport> {
    let inbox = store.inbox_id();
    let matches = find_matches(store, data)?;
    let mut report = ImportReport::default();
    let tx = store.conn.transaction()?;

    // Labels merge by name.
    let mut label_by_ref: HashMap<String, Id> = HashMap::new();
    for l in &data.labels {
        if l.name.trim().is_empty() {
            continue;
        }
        let color = if l.color.is_empty() {
            "charcoal"
        } else {
            &l.color
        };
        report.labels += tx.execute(
            "INSERT OR IGNORE INTO labels (name,color) VALUES (?1,?2)",
            params![l.name.trim(), color],
        )?;
        let id: Id = tx.query_row(
            "SELECT id FROM labels WHERE name=?1",
            [l.name.trim()],
            |r| r.get(0),
        )?;
        label_by_ref.insert(l.id.clone(), id);
        label_by_ref.insert(l.name.trim().to_string(), id);
    }

    // Projects: reuse matches (the other app's Inbox → Metis Inbox); append the rest.
    let mut project_map: HashMap<String, Id> = matches.projects.clone();
    let base_order: i64 = tx.query_row(
        "SELECT COALESCE(MAX(child_order),0) FROM projects",
        [],
        |r| r.get(0),
    )?;
    let mut projects = data.projects.clone();
    projects.sort_by_key(|p| p.child_order);
    for (ix, p) in projects.iter().enumerate() {
        if let Some(id) = project_map.get(&p.id) {
            if !p.inbox {
                tx.execute(
                    "UPDATE projects SET source_ref=?2 WHERE id=?1 AND source_ref IS NULL",
                    params![id, external_ref(&p.id)],
                )?;
            }
            continue;
        }
        tx.execute(
            "INSERT INTO projects (name,description,color,emoji,child_order,is_favorite,is_archived,collapsed,view_style,source_ref)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",
            params![
                if p.name.is_empty() { "Untitled" } else { &p.name },
                p.description,
                if p.color.is_empty() { "blue" } else { &p.color },
                p.emoji,
                base_order + 1 + ix as i64,
                p.favorite,
                p.archived,
                p.collapsed,
                if p.board { "board" } else { "list" },
                external_ref(&p.id)
            ],
        )?;
        project_map.insert(p.id.clone(), tx.last_insert_rowid());
        report.projects += 1;
    }
    for p in projects
        .iter()
        .filter(|p| !p.inbox && !p.parent_id.is_empty() && !matches.projects.contains_key(&p.id))
    {
        if let (Some(id), Some(parent)) = (project_map.get(&p.id), project_map.get(&p.parent_id))
            && parent != &inbox
        {
            tx.execute(
                "UPDATE projects SET parent_id=?2 WHERE id=?1",
                params![id, parent],
            )?;
        }
    }

    let mut section_map: HashMap<String, Id> = matches.sections.clone();
    for s in &data.sections {
        if let Some(id) = section_map.get(&s.id) {
            tx.execute(
                "UPDATE sections SET source_ref=?2 WHERE id=?1 AND source_ref IS NULL",
                params![id, external_ref(&s.id)],
            )?;
            continue;
        }
        let Some(project) = project_map.get(&s.project_id) else {
            continue;
        };
        tx.execute(
            "INSERT INTO sections (project_id,name,section_order,collapsed,source_ref) VALUES (?1,?2,?3,?4,?5)",
            params![project, s.name, s.order, s.collapsed, external_ref(&s.id)],
        )?;
        section_map.insert(s.id.clone(), tx.last_insert_rowid());
        report.sections += 1;
    }

    let set_labels = |tx: &rusqlite::Transaction, id: Id, it: &PItem| -> rusqlite::Result<()> {
        tx.execute("DELETE FROM item_labels WHERE item_id=?1", [id])?;
        for l in &it.labels {
            if let Some(label) = label_by_ref.get(l) {
                tx.execute(
                    "INSERT OR IGNORE INTO item_labels (item_id,label_id) VALUES (?1,?2)",
                    params![id, label],
                )?;
            }
        }
        Ok(())
    };

    let mut item_map: HashMap<String, Id> = HashMap::new();
    let mut new_items: std::collections::HashSet<Id> = std::collections::HashSet::new();
    for it in &data.items {
        let project = project_map.get(&it.project_id).copied().unwrap_or(inbox);
        let section = section_map.get(&it.section_id).copied();
        let c = convert_item(it);
        if let Some(&id) = matches.items.get(&it.id) {
            item_map.insert(it.id.clone(), id);
            match on_existing {
                OnExisting::Replace => {
                    tx.execute(
                        "UPDATE items SET content=?2, description=?3, priority=?4, due=?5, pinned=?6, checked=?7,
                           completed_at=?8, project_id=?9, section_id=?10, source_ref=?11, deadline=?12 WHERE id=?1",
                        params![id, it.content, it.description, c.priority, c.due, it.pinned, it.checked, c.completed_at, project, section, external_ref(&it.id), c.deadline],
                    )?;
                    set_labels(&tx, id, it)?;
                    report.replaced += 1;
                }
                OnExisting::Skip => {
                    tx.execute(
                        "UPDATE items SET source_ref=?2 WHERE id=?1 AND source_ref IS NULL",
                        params![id, external_ref(&it.id)],
                    )?;
                    report.skipped += 1;
                }
            }
            continue;
        }
        tx.execute(
            "INSERT INTO items (project_id,section_id,content,description,priority,due,pinned,checked,completed_at,added_at,child_order,source_ref,deadline)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)",
            params![project, section, it.content, it.description, c.priority, c.due, it.pinned, it.checked, c.completed_at, c.added_at, it.child_order, external_ref(&it.id), c.deadline],
        )?;
        let id = tx.last_insert_rowid();
        item_map.insert(it.id.clone(), id);
        new_items.insert(id);
        report.tasks += 1;
        set_labels(&tx, id, it)?;
    }
    // Subtasks: link new (or replaced) tasks to their parents; they inherit
    // the parent's project and section. Skipped tasks are left as they are.
    for it in data.items.iter().filter(|i| !i.parent_id.is_empty()) {
        let Some(&id) = item_map.get(&it.id) else {
            continue;
        };
        let relink = new_items.contains(&id) || on_existing == OnExisting::Replace;
        if !relink {
            continue;
        }
        let Some(&parent) = item_map.get(&it.parent_id) else {
            report.orphaned_subtasks += 1;
            continue;
        };
        if parent == id {
            continue;
        }
        tx.execute(
            "UPDATE items SET parent_id=?2,
               project_id=(SELECT project_id FROM items WHERE id=?2),
               section_id=(SELECT section_id FROM items WHERE id=?2)
             WHERE id=?1",
            params![id, parent],
        )?;
    }
    for r in &data.reminders {
        let Some(item) = item_map.get(&r.item_id) else {
            continue;
        };
        if !new_items.contains(item) && on_existing == OnExisting::Skip {
            continue;
        }
        let (date, time) = parse_due(&due_date_string(&r.due));
        if let (Some(d), Some(t)) = (date, time) {
            let at = d.and_time(t).format("%Y-%m-%dT%H:%M:%S").to_string();
            let exists: bool = tx
                .prepare("SELECT 1 FROM reminders WHERE item_id=?1 AND remind_at=?2")?
                .exists(params![item, at])?;
            if !exists {
                tx.execute(
                    "INSERT INTO reminders (item_id,remind_at) VALUES (?1,?2)",
                    params![item, at],
                )?;
                report.reminders += 1;
            }
        }
    }
    tx.commit()?;
    store.reload()?;
    Ok(report)
}

/// Replace **all** Metis data with the contents of another app's backup or
/// database ("restore from another app's backup"). If the import fails, the
/// previous data is put back.
pub fn restore_from_external(store: &mut Store, data: &ExternalData) -> Result<ImportReport> {
    let snapshot = store.to_backup_json();
    store.clear_all()?;
    match apply(store, data, OnExisting::Replace) {
        Ok(report) => Ok(report),
        Err(err) => {
            store
                .restore_from_json(&snapshot)
                .context("restoring the previous data after a failed restore")?;
            Err(err)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> Store {
        Store::open(Connection::open_in_memory().unwrap()).unwrap()
    }

    /// A miniature database using the other app's real column names.
    fn external_db(path: &Path) {
        let c = Connection::open(path).unwrap();
        c.execute_batch(
            r#"
            CREATE TABLE Projects (id TEXT PRIMARY KEY, name TEXT, color TEXT, backend_type TEXT, inbox_project INTEGER,
              team_inbox INTEGER, child_order INTEGER, is_deleted INTEGER, is_archived INTEGER, is_favorite INTEGER,
              shared INTEGER, view_style TEXT, sort_order INTEGER, parent_id TEXT, collapsed INTEGER, icon_style TEXT,
              emoji TEXT, show_completed INTEGER, description TEXT, due_date TEXT);
            CREATE TABLE Sections (id TEXT PRIMARY KEY, name TEXT, archived_at TEXT, added_at TEXT, project_id TEXT,
              section_order INTEGER, collapsed INTEGER, is_deleted INTEGER, is_archived INTEGER, color TEXT,
              description TEXT, hidded INTEGER);
            CREATE TABLE Items (id TEXT PRIMARY KEY, content TEXT, description TEXT, due TEXT, added_at TEXT,
              completed_at TEXT, updated_at TEXT, section_id TEXT, project_id TEXT, parent_id TEXT, priority INTEGER,
              child_order INTEGER, checked INTEGER, is_deleted INTEGER, day_order INTEGER, collapsed INTEGER,
              pinned INTEGER, labels TEXT, extra_data TEXT, item_type TEXT, is_trash INTEGER);
            CREATE TABLE Labels (id TEXT PRIMARY KEY, name TEXT, color TEXT, item_order INTEGER, is_deleted INTEGER,
              is_favorite INTEGER, backend_type TEXT, source_id TEXT);
            CREATE TABLE Reminders (id TEXT PRIMARY KEY, notify_uid INTEGER, item_id TEXT, service TEXT, type TEXT,
              due TEXT, mm_offset INTEGER, is_deleted INTEGER, fired_at TEXT);
            INSERT INTO Projects VALUES ('in','Inbox','blue','LOCAL',1,0,0,0,0,0,0,'LIST',0,'',0,'','',0,'','');
            INSERT INTO Projects VALUES ('p1','Home','green','LOCAL',0,0,1,0,0,1,0,'BOARD',0,'',0,'','🏠',0,'Chores','');
            INSERT INTO Projects VALUES ('p2','Garden','teal','LOCAL',0,0,2,0,0,0,0,'LIST',0,'p1',0,'','',0,'','');
            INSERT INTO Projects VALUES ('gone','Deleted','red','LOCAL',0,0,3,1,0,0,0,'LIST',0,'',0,'','',0,'','');
            INSERT INTO Sections VALUES ('s1','Kitchen','','', 'p1',0,0,0,0,'','',0);
            INSERT INTO Labels VALUES ('l1','urgent','red',0,0,0,'LOCAL','');
            INSERT INTO Items VALUES ('i1','Buy milk','2L','{"date":"2026-11-20T00:00:00","is_recurring":false}','2026-11-01T10:00:00+0100','','', '', 'in','',4,0,0,0,0,0,1,'l1','','TASK',0);
            INSERT INTO Items VALUES ('i2','Clean oven','','{"date":"2026-11-21T18:30:00"}','2026-11-01T10:00:00','','', 's1','p1','',1,0,0,0,0,0,0,'','','TASK',0);
            INSERT INTO Items VALUES ('i3','Buy cleaner','','{"date":""}','2026-11-01T10:00:00','2026-11-02T09:00:00','', '', 'p1','i2',3,0,1,0,0,0,0,'','','TASK',0);
            INSERT INTO Items VALUES ('i4','In trash','','','','','', '', 'in','',1,0,0,0,0,0,0,'','','TASK',1);
            INSERT INTO Reminders VALUES ('r1',0,'i2','','ABSOLUTE','{"date":"2026-11-21T18:00:00"}',0,0,'');
            "#,
        )
        .unwrap();
    }

    #[test]
    fn imports_external_database() {
        let dir = std::env::temp_dir().join(format!("metis-import-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("database.db");
        let _ = std::fs::remove_file(&path);
        external_db(&path);

        let mut s = store();
        let inbox_before = s.open_count(s.inbox_id());
        let data = read_external_file(&path).unwrap();
        let report = apply(&mut s, &data, OnExisting::Skip).unwrap();
        assert_eq!(
            report,
            ImportReport {
                projects: 2,
                sections: 1,
                tasks: 3,
                labels: 1,
                reminders: 1,
                replaced: 0,
                skipped: 0,
                orphaned_subtasks: 0,
            }
        );

        let milk = s.items.iter().find(|i| i.content == "Buy milk").unwrap();
        assert_eq!(
            milk.project_id,
            s.inbox_id(),
            "the other app's Inbox merges into Metis Inbox"
        );
        assert_eq!(milk.priority, 1, "stored priority 4 is P1");
        assert_eq!(milk.due.unwrap().to_string(), "2026-11-20");
        assert_eq!(milk.due_time, None, "midnight means no time");
        assert!(milk.pinned);
        assert_eq!(s.label(milk.labels[0]).unwrap().name, "urgent");
        assert_eq!(s.open_count(s.inbox_id()), inbox_before + 1);

        let home = s.projects.iter().find(|p| p.name == "Home").unwrap();
        assert_eq!(home.emoji, "🏠");
        assert_eq!(home.view_style, crate::store::ViewStyle::Board);
        let garden = s.projects.iter().find(|p| p.name == "Garden").unwrap();
        assert_eq!(garden.parent_id, Some(home.id));
        assert!(!s.projects.iter().any(|p| p.name == "Deleted"));

        let oven = s.items.iter().find(|i| i.content == "Clean oven").unwrap();
        assert_eq!(oven.priority, 4);
        assert_eq!(oven.due_time.unwrap().to_string(), "18:30:00");
        assert_eq!(s.section(oven.section_id.unwrap()).unwrap().name, "Kitchen");
        assert_eq!(s.reminders_of(oven.id).len(), 1);
        let cleaner = s.items.iter().find(|i| i.content == "Buy cleaner").unwrap();
        assert_eq!(cleaner.parent_id, Some(oven.id));
        assert_eq!(cleaner.section_id, oven.section_id);
        assert!(cleaner.checked);
        assert_eq!(cleaner.completed_at.as_deref(), Some("2026-11-02T09:00:00"));
        assert!(!s.items.iter().any(|i| i.content == "In trash"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn imports_external_backup_json() {
        let json = serde_json::json!({
            "version": "2.0", "date": "2026-11-18",
            "labels": [{"id": "l1", "name": "work", "color": "blue", "is_deleted": false}],
            "projects": [
                {"id": "in", "name": "Inbox", "inbox_project": true, "is_deleted": false},
                {"id": "p", "name": "Work", "color": "red", "is_deleted": false, "view_style": "LIST"}
            ],
            "sections": [],
            "items": [
                {"id": "a", "content": "Report", "project_id": "p", "section_id": null, "parent_id": null,
                 "priority": 3, "due": "{\"date\":\"2026-12-01T00:00:00\"}", "checked": false, "deadline_date": "2026-12-05T00:00:00",
                 "is_deleted": false, "labels": ["work"], "added_at": "2026-11-18T08:00:00"},
                {"id": "b", "content": "Orphan", "project_id": "p", "section_id": "", "parent_id": "gone",
                 "priority": 1, "due": "", "checked": false, "is_deleted": false, "labels": []}
            ]
        });
        let mut s = store();
        let data = read_external_backup(&json).unwrap();
        let report = apply(&mut s, &data, OnExisting::Skip).unwrap();
        assert_eq!(report.tasks, 2);
        let item = s.items.iter().find(|i| i.content == "Report").unwrap();
        assert_eq!(item.priority, 2);
        assert_eq!(
            item.deadline.map(|d| d.to_string()).as_deref(),
            Some("2026-12-05")
        );
        assert_eq!(report.orphaned_subtasks, 1);
        let orphan = s.items.iter().find(|i| i.content == "Orphan").unwrap();
        assert_eq!(orphan.parent_id, None, "kept as a normal task");
        assert_eq!(s.project(orphan.project_id).unwrap().name, "Work");
        assert_eq!(s.project(item.project_id).unwrap().name, "Work");
        assert_eq!(
            s.label(item.labels[0]).unwrap().name,
            "work",
            "existing label reused by name"
        );
    }

    fn backup(priority: i64, labels: serde_json::Value, extra: bool) -> serde_json::Value {
        let mut items = vec![serde_json::json!({
            "id": "a", "content": "Report", "description": "", "project_id": "p", "section_id": "s",
            "parent_id": "", "priority": priority, "due": "{\"date\":\"2026-12-01T09:00:00\"}",
            "checked": false, "pinned": false, "is_deleted": false, "labels": labels,
        })];
        items.push(serde_json::json!({
            "id": "a1", "content": "Draft", "project_id": "p", "section_id": "s", "parent_id": "a",
            "priority": 1, "due": "", "checked": false, "is_deleted": false, "labels": [],
        }));
        if extra {
            items.push(serde_json::json!({
                "id": "b", "content": "Brand new", "project_id": "p", "section_id": "", "parent_id": "",
                "priority": 1, "due": "", "checked": false, "is_deleted": false, "labels": [],
            }));
        }
        serde_json::json!({
            "version": "2.0", "date": "x",
            "labels": [{"id": "l1", "name": "focus", "color": "red", "is_deleted": false}],
            "projects": [{"id": "in", "name": "Inbox", "inbox_project": true, "is_deleted": false},
                         {"id": "p", "name": "Work", "color": "red", "is_deleted": false}],
            "sections": [{"id": "s", "name": "Now", "project_id": "p", "section_order": 0, "is_deleted": false}],
            "items": items,
        })
    }

    #[test]
    fn restore_from_external_replaces_everything() {
        let mut s = store();
        assert!(s.projects.iter().any(|p| p.name == "Meet Metis"));
        let data = read_external_backup(&backup(4, serde_json::json!(["focus"]), true)).unwrap();
        let report = restore_from_external(&mut s, &data).unwrap();
        assert_eq!(report.tasks, 3);
        assert!(
            !s.projects.iter().any(|p| p.name == "Meet Metis"),
            "old data gone"
        );
        assert_eq!(s.projects.iter().filter(|p| p.is_inbox).count(), 1);
        assert_eq!(s.items.len(), 3);
        assert!(
            s.labels.iter().all(|l| l.name == "focus"),
            "old labels gone"
        );
        let draft = s.items.iter().find(|i| i.content == "Draft").unwrap();
        assert!(draft.parent_id.is_some());
    }

    #[test]
    fn report_lists_only_what_happened() {
        let r = ImportReport {
            tasks: 1,
            replaced: 5,
            ..Default::default()
        };
        assert_eq!(r.to_string(), "1 new task, 5 tasks replaced");
        assert_eq!(ImportReport::default().to_string(), "nothing new");
    }

    #[test]
    fn reimport_detects_existing_and_skip_adds_nothing() {
        let mut s = store();
        let data = read_external_backup(&backup(4, serde_json::json!(["focus"]), false)).unwrap();
        assert_eq!(plan(&s, &data).unwrap().existing_tasks, 0);
        apply(&mut s, &data, OnExisting::Skip).unwrap();
        let (items, projects, sections) = (s.items.len(), s.projects.len(), s.sections.len());

        let again = plan(&s, &data).unwrap();
        assert_eq!(
            (again.new_tasks, again.existing_tasks, again.changed_tasks),
            (0, 2, 0)
        );
        assert_eq!((again.new_projects, again.new_sections), (0, 0));
        assert!(again.needs_choice());

        let report = apply(&mut s, &data, OnExisting::Skip).unwrap();
        assert_eq!((report.tasks, report.skipped), (0, 2));

        // Provenance survives a Metis backup → restore round trip.
        let json = s.to_backup_json();
        s.restore_from_json(&json).unwrap();
        let after = plan(&s, &data).unwrap();
        assert_eq!((after.new_tasks, after.existing_tasks), (0, 2));
        assert_eq!(
            (s.items.len(), s.projects.len(), s.sections.len()),
            (items, projects, sections),
            "no duplicates"
        );
    }

    #[test]
    fn replace_updates_changed_tasks_without_duplicating() {
        let mut s = store();
        let first = read_external_backup(&backup(4, serde_json::json!(["focus"]), false)).unwrap();
        apply(&mut s, &first, OnExisting::Skip).unwrap();
        let count = s.items.len();

        // Same task, now priority 2 (stored 3) and no labels, plus one new task.
        let second = read_external_backup(&backup(3, serde_json::json!([]), true)).unwrap();
        let p = plan(&s, &second).unwrap();
        assert_eq!((p.new_tasks, p.existing_tasks, p.changed_tasks), (1, 2, 1));

        // Skip leaves the existing task untouched but adds the new one.
        let skipped = apply(&mut s, &second, OnExisting::Skip).unwrap();
        assert_eq!((skipped.tasks, skipped.skipped), (1, 2));
        let report = s.items.iter().find(|i| i.content == "Report").unwrap();
        assert_eq!(report.priority, 1);
        assert_eq!(report.labels.len(), 1);
        assert_eq!(s.items.len(), count + 1);

        // Replace updates it in place.
        let replaced = apply(&mut s, &second, OnExisting::Replace).unwrap();
        assert_eq!((replaced.tasks, replaced.replaced), (0, 3));
        let report = s.items.iter().find(|i| i.content == "Report").unwrap();
        assert_eq!(report.priority, 2);
        assert!(report.labels.is_empty());
        assert_eq!(s.items.len(), count + 1, "still no duplicates");
        let draft = s.items.iter().find(|i| i.content == "Draft").unwrap();
        assert_eq!(
            draft.parent_id,
            Some(report.id),
            "subtask still under its parent"
        );
    }

    #[test]
    fn matches_existing_tasks_by_title_without_provenance() {
        let mut s = store();
        // Data that exists in Metis already (e.g. typed in, or imported before
        // provenance was recorded): project "Work" with a task "Report".
        let work = s.add_project("Work", "", "red").unwrap();
        let id = s
            .add_item(crate::store::NewItem {
                priority: 3,
                ..crate::store::NewItem::new(work, "Report")
            })
            .unwrap();
        let data = read_external_backup(&backup(4, serde_json::json!([]), false)).unwrap();
        let p = plan(&s, &data).unwrap();
        assert_eq!(
            (
                p.new_projects,
                p.existing_tasks,
                p.changed_tasks,
                p.new_tasks
            ),
            (0, 1, 1, 1)
        );
        apply(&mut s, &data, OnExisting::Skip).unwrap();
        assert_eq!(
            s.item(id).unwrap().priority,
            3,
            "skip keeps the existing task as is"
        );
        assert_eq!(
            s.projects.iter().filter(|p| p.name == "Work").count(),
            1,
            "project reused, not duplicated"
        );
    }

    #[test]
    fn detects_dropped_file_kind() {
        let dir = std::env::temp_dir().join(format!("metis-detect-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let metis = dir.join("metis.json");
        std::fs::write(
            &metis,
            serde_json::to_vec(&store().to_backup_json()).unwrap(),
        )
        .unwrap();
        let external = dir.join("Other app backup.json");
        std::fs::write(
            &external,
            br#"{"version":"2.0","date":"x","labels":[],"projects":[],"sections":[],"items":[]}"#,
        )
        .unwrap();
        let junk = dir.join("junk.json");
        std::fs::write(&junk, b"[1,2,3]").unwrap();
        assert_eq!(detect_file(&metis), FileKind::MetisBackup);
        assert_eq!(detect_file(&external), FileKind::External);
        assert_eq!(detect_file(&junk), FileKind::Unknown);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rejects_metis_backup_as_external() {
        let s = store();
        assert!(read_external_backup(&s.to_backup_json()).is_err());
    }
}

#[cfg(test)]
mod real_files {
    use super::*;

    /// Manual check against the other app's real backups (never runs in CI):
    /// `METIS_IMPORT_SAMPLES=<dir> cargo test real_external_backups -- --ignored --nocapture`
    /// Imports each file into a throwaway in-memory store and prints counts only.
    #[test]
    #[ignore]
    fn real_external_backups() {
        let Some(dir) = std::env::var_os("METIS_IMPORT_SAMPLES") else {
            return;
        };
        let mut files: Vec<_> = std::fs::read_dir(dir)
            .unwrap()
            .filter_map(|e| e.ok().map(|e| e.path()))
            .collect();
        files.sort();
        for path in files
            .iter()
            .filter(|p| p.extension().is_some_and(|e| e == "json"))
        {
            let mut store = Store::open(Connection::open_in_memory().unwrap()).unwrap();
            let before = store.items.len();
            let max_seed_id = store.items.iter().map(|i| i.id).max().unwrap_or(0);
            let result =
                read_external_file(path).and_then(|d| apply(&mut store, &d, OnExisting::Skip));
            match result {
                Ok(report) => {
                    let imported = store.items.len() - before;
                    let new = || store.items.iter().filter(|i| i.id > max_seed_id);
                    let with_due = new().filter(|i| i.due.is_some()).count();
                    let with_labels = new().filter(|i| !i.labels.is_empty()).count();
                    println!(
                        "OK   {report} | rows {imported}, with due {with_due}, with labels {with_labels}"
                    );
                }
                Err(err) => println!("FAIL {err:#}"),
            }
        }
    }
}
