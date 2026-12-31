//! UniFFI bindings over `metis-core` for the Android app.
//!
//! The Kotlin side holds one [`MetisCore`] for the app's lifetime. Every call
//! takes the inner lock, so calls are serialised; they are all short local
//! SQLite operations, and the app calls them off the main thread.
//!
//! Dates cross the boundary as ISO strings (`YYYY-MM-DD`), times as `HH:MM`,
//! and date-times as `YYYY-MM-DDTHH:MM` (local time, like the desktop app).

use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};

use chrono::{Days, NaiveDate, NaiveDateTime, NaiveTime};
use metis_core::habit::{HabitDraft, week_days, week_start};
use metis_core::settings::{
    AUTO_REMINDER_CHOICES, ClockFormat, CompleteTask, NewTaskPosition, Settings, StartOfWeek,
};
use metis_core::store::{DueReminder, Item, NewItem, Store, ViewStyle, today};
use metis_core::style::{Appearance, StyleSet};

mod git_sync;
mod midnight;
mod teams;
mod views;

pub use git_sync::*;
pub use midnight::*;
pub use teams::*;

uniffi::setup_scaffolding!();

const DATE_FMT: &str = "%Y-%m-%d";
const TIME_FMT: &str = "%H:%M";
const DATETIME_FMT: &str = "%Y-%m-%dT%H:%M";

// ----- errors ----------------------------------------------------------------

/// Every failure crosses the boundary as a message for the user.
/// `flat_error`: Kotlin gets `MetisException.Failed` whose `message` is the
/// `Display` text (a `message` field would clash with `Throwable.message`).
#[derive(Debug, uniffi::Error)]
#[uniffi(flat_error)]
pub enum MetisError {
    Failed { message: String },
}

impl std::fmt::Display for MetisError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            MetisError::Failed { message } => f.write_str(message),
        }
    }
}

impl std::error::Error for MetisError {}

impl From<anyhow::Error> for MetisError {
    fn from(e: anyhow::Error) -> Self {
        MetisError::Failed {
            message: format!("{e:#}"),
        }
    }
}

fn fail(message: impl Into<String>) -> MetisError {
    MetisError::Failed {
        message: message.into(),
    }
}

type Result<T> = std::result::Result<T, MetisError>;

// ----- date helpers ----------------------------------------------------------

fn fmt_date(d: NaiveDate) -> String {
    d.format(DATE_FMT).to_string()
}

fn fmt_time(t: NaiveTime) -> String {
    t.format(TIME_FMT).to_string()
}

fn fmt_datetime(dt: NaiveDateTime) -> String {
    dt.format(DATETIME_FMT).to_string()
}

fn parse_date(s: &str) -> Result<NaiveDate> {
    NaiveDate::parse_from_str(s.trim(), DATE_FMT).map_err(|_| fail(format!("bad date {s:?}")))
}

fn parse_time(s: &str) -> Result<NaiveTime> {
    NaiveTime::parse_from_str(s.trim(), TIME_FMT)
        .or_else(|_| NaiveTime::parse_from_str(s.trim(), "%H:%M:%S"))
        .map_err(|_| fail(format!("bad time {s:?}")))
}

fn parse_datetime(s: &str) -> Result<NaiveDateTime> {
    NaiveDateTime::parse_from_str(s.trim(), DATETIME_FMT)
        .or_else(|_| NaiveDateTime::parse_from_str(s.trim(), "%Y-%m-%dT%H:%M:%S"))
        .map_err(|_| fail(format!("bad date-time {s:?}")))
}

fn opt_date(s: &Option<String>) -> Result<Option<NaiveDate>> {
    s.as_deref()
        .filter(|s| !s.trim().is_empty())
        .map(parse_date)
        .transpose()
}

fn opt_time(s: &Option<String>) -> Result<Option<NaiveTime>> {
    s.as_deref()
        .filter(|s| !s.trim().is_empty())
        .map(parse_time)
        .transpose()
}

// ----- records ---------------------------------------------------------------

#[derive(Debug, Clone, uniffi::Record)]
pub struct ProjectRecord {
    pub id: i64,
    pub name: String,
    pub description: String,
    pub color: String,
    pub emoji: String,
    pub parent_id: Option<i64>,
    pub is_inbox: bool,
    pub is_favorite: bool,
    pub is_archived: bool,
    /// `list` or `board`.
    pub view_style: String,
    pub open_count: i32,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct SectionRecord {
    pub id: i64,
    pub project_id: i64,
    pub name: String,
    pub collapsed: bool,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct LabelRecord {
    pub id: i64,
    pub name: String,
    pub color: String,
    pub open_count: i32,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct TaskRecord {
    pub id: i64,
    pub project_id: i64,
    pub project_name: String,
    pub project_color: String,
    pub project_emoji: String,
    pub section_id: Option<i64>,
    pub parent_id: Option<i64>,
    pub content: String,
    pub description: String,
    /// 1 (highest) – 4 (none).
    pub priority: i32,
    pub due: Option<String>,
    pub due_time: Option<String>,
    pub deadline: Option<String>,
    pub pinned: bool,
    pub checked: bool,
    pub completed_at: Option<String>,
    pub added_at: String,
    pub label_ids: Vec<i64>,
    pub label_names: Vec<String>,
    pub subtask_count: i32,
    pub subtask_done: i32,
    pub has_reminder: bool,
    pub overdue: bool,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct ReminderRecord {
    pub id: i64,
    pub item_id: i64,
    /// `YYYY-MM-DDTHH:MM`.
    pub remind_at: String,
    pub fired: bool,
}

/// A file attached to a task: a path on the desktop, a `content://` URI
/// on Android. The file itself is never copied.
#[derive(Debug, Clone, uniffi::Record)]
pub struct AttachmentRecord {
    pub id: i64,
    pub path: String,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct TaskDetail {
    pub task: TaskRecord,
    pub subtasks: Vec<TaskRecord>,
    pub reminders: Vec<ReminderRecord>,
    pub attachments: Vec<AttachmentRecord>,
    pub section_name: Option<String>,
    pub parent_content: Option<String>,
}

/// A titled run of tasks: a section, a day, "Overdue".
#[derive(Debug, Clone, uniffi::Record)]
pub struct TaskGroup {
    /// Empty for the untitled first group.
    pub title: String,
    /// Set for project sections.
    pub section_id: Option<i64>,
    /// Set for Scheduled's day groups.
    pub date: Option<String>,
    pub tasks: Vec<TaskRecord>,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct ViewCount {
    pub view: String,
    pub title: String,
    pub count: i32,
}

/// What Quick Add would make of `text`, shown as chips while typing.
#[derive(Debug, Clone, uniffi::Record)]
pub struct ParsedPreview {
    pub content: String,
    pub due: Option<String>,
    pub due_time: Option<String>,
    pub priority: Option<i32>,
    pub project: Option<String>,
    pub labels: Vec<String>,
}

/// A Quick Add submission. Explicit fields win over what the text says.
#[derive(Debug, Clone, uniffi::Record)]
pub struct QuickAddRequest {
    pub text: String,
    pub description: String,
    /// Target project; `None` = Inbox.
    pub project_id: Option<i64>,
    pub section_id: Option<i64>,
    pub parent_id: Option<i64>,
    /// The view Quick Add was opened from (`today` defaults the due date).
    pub view: Option<String>,
    /// Added from a label's page: tag the task with it.
    pub label_id: Option<i64>,
    pub priority: Option<i32>,
    pub due: Option<String>,
    pub due_time: Option<String>,
    pub deadline: Option<String>,
    pub pinned: bool,
    pub label_ids: Vec<i64>,
    /// `YYYY-MM-DDTHH:MM` reminder to add with the task.
    pub reminder_at: Option<String>,
}

/// The editable fields of a task (Task Details).
#[derive(Debug, Clone, uniffi::Record)]
pub struct TaskEdit {
    pub id: i64,
    pub content: String,
    pub description: String,
    pub priority: i32,
    pub due: Option<String>,
    pub due_time: Option<String>,
    pub deadline: Option<String>,
    pub pinned: bool,
    pub project_id: i64,
    pub section_id: Option<i64>,
    pub label_ids: Vec<i64>,
}

/// A reminder that should fire, or has fired and waits to be shown.
#[derive(Debug, Clone, uniffi::Record)]
pub struct PendingReminder {
    /// `None` for an automatic reminder (from the due date and time).
    pub reminder_id: Option<i64>,
    pub item_id: i64,
    /// When it fires, `YYYY-MM-DDTHH:MM`.
    pub at: String,
    /// For automatic reminders: the task's due date-time.
    pub due: Option<String>,
    pub title: String,
    pub project_name: String,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct HabitRow {
    pub id: i64,
    pub name: String,
    pub emoji: String,
    pub color: String,
    pub weekly_target: i32,
    pub project_id: Option<i64>,
    pub project_name: Option<String>,
    /// One per day of the week, in order.
    pub checks: Vec<bool>,
    pub count: i32,
    pub met: bool,
    pub streak: i32,
    pub best_streak: i32,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct HabitWeek {
    pub start: String,
    pub days: Vec<String>,
    pub today: String,
    pub habits: Vec<HabitRow>,
    pub on_track: i32,
    pub total: i32,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct HabitDraftRecord {
    pub name: String,
    pub emoji: String,
    pub color: String,
    pub weekly_target: i32,
    pub project_id: Option<i64>,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct DayCount {
    pub date: String,
    pub count: i32,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct StatsRecord {
    pub completed_today: i32,
    pub daily_goal: i32,
    pub completed_week: i32,
    pub weekly_goal: i32,
    pub streak: i32,
    pub last_days: Vec<DayCount>,
}

/// The preferences the Android app shows. Values use the same names as
/// `settings.json`, so a desktop and an Android install read alike.
#[derive(Debug, Clone, uniffi::Record)]
pub struct SettingsRecord {
    /// `Mono`, `Electric`, `Dusk` or `Classic`.
    pub style_set: String,
    /// Follow the system's light/dark mode.
    pub system_appearance: bool,
    /// `Light`, `Dark` or `DarkBlue`.
    pub appearance: String,
    /// `Monday` or `Sunday`.
    pub start_week: String,
    /// `H24` or `H12`.
    pub clock_format: String,
    pub smart_date_recognition: bool,
    pub default_priority: i32,
    /// `Start` or `End`.
    pub new_tasks_position: String,
    pub daily_task_goal: i32,
    pub weekly_task_goal: i32,
    pub automatic_reminders_enabled: bool,
    /// Index into [`auto_reminder_choices`].
    pub automatic_reminders: i32,
    pub home_view: String,
    pub show_tasks_count: bool,
    pub accent: String,
    /// Views shown on Browse, in order (`settings.json` `views_order_visible`).
    pub views_visible: Vec<String>,
    /// Show "Undo" after completing a task.
    pub complete_with_undo: bool,
    pub backup_automatic: bool,
    pub backup_max_count: i32,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct ProofCheck {
    /// 0: valid; 1: invalid or not on chain; 2: usage; 3: couldn't check.
    pub code: i32,
    pub message: String,
}

// ----- the object ------------------------------------------------------------

struct Inner {
    store: Store,
    settings: Settings,
}

#[derive(uniffi::Object)]
pub struct MetisCore {
    inner: Mutex<Inner>,
    cache_dir: PathBuf,
    /// The Midnight wallet engine, kept between calls.
    #[allow(dead_code)]
    notary: Mutex<midnight::NotaryHolder>,
}

#[uniffi::export]
pub fn metis_version() -> String {
    metis_core::VERSION.to_string()
}

/// The "Automatic reminders" choices: labels, in index order.
#[uniffi::export]
pub fn auto_reminder_choices() -> Vec<String> {
    AUTO_REMINDER_CHOICES
        .iter()
        .map(|(l, _)| (*l).to_string())
        .collect()
}

/// Parse Quick Add text without a store (for previews).
#[uniffi::export]
pub fn parse_quick_add(text: String, smart_dates: bool) -> ParsedPreview {
    let p = metis_core::quick_parse::parse(&text, today(), smart_dates);
    ParsedPreview {
        content: p.content,
        due: p.due.map(fmt_date),
        due_time: p.due_time.map(fmt_time),
        priority: p.priority.map(i32::from),
        project: p.project,
        labels: p.labels,
    }
}

impl MetisCore {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        // A panic mid-call leaves the store consistent (SQLite transactions),
        // so keep going rather than poisoning every later call.
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }
}

#[uniffi::export]
impl MetisCore {
    /// Open (or create) the database in `data_dir`, settings in
    /// `config_dir`, caches in `cache_dir`.
    #[uniffi::constructor]
    pub fn open(data_dir: String, config_dir: String, cache_dir: String) -> Result<Arc<Self>> {
        init_logging();
        metis_core::paths::set(metis_core::paths::Paths {
            data: PathBuf::from(&data_dir),
            config: PathBuf::from(&config_dir),
            cache: PathBuf::from(&cache_dir),
        });
        let store = Store::open_default()?;
        let mut settings = Settings::load();
        settings.add_habits_view_once();
        Ok(Arc::new(Self {
            inner: Mutex::new(Inner { store, settings }),
            cache_dir: PathBuf::from(cache_dir),
            notary: Mutex::new(midnight::NotaryHolder::default()),
        }))
    }

    pub fn today(&self) -> String {
        fmt_date(today())
    }

    // ----- projects, sections, labels -----

    pub fn projects(&self, include_archived: bool) -> Vec<ProjectRecord> {
        let g = self.lock();
        let s = &g.store;
        let mut out: Vec<&metis_core::store::Project> = s
            .projects
            .iter()
            .filter(|p| include_archived || !p.is_archived)
            .collect();
        out.sort_by_key(|p| (!p.is_inbox, p.child_order));
        out.into_iter().map(|p| project_record(s, p)).collect()
    }

    pub fn project(&self, id: i64) -> Option<ProjectRecord> {
        let g = self.lock();
        g.store.project(id).map(|p| project_record(&g.store, p))
    }

    pub fn inbox_id(&self) -> i64 {
        self.lock().store.inbox_id()
    }

    /// A new project, top-level or inside `parent_id`.
    pub fn add_project(
        &self,
        name: String,
        emoji: String,
        color: String,
        parent_id: Option<i64>,
    ) -> Result<i64> {
        let name = name.trim();
        if name.is_empty() {
            return Err(fail("a project needs a name"));
        }
        let mut g = self.lock();
        let id = g.store.add_project(name, &emoji, &color)?;
        if parent_id.is_some() {
            g.store.set_project_parent(id, parent_id)?;
        }
        Ok(id)
    }

    pub fn set_project_parent(&self, id: i64, parent_id: Option<i64>) -> Result<()> {
        Ok(self.lock().store.set_project_parent(id, parent_id)?)
    }

    pub fn update_project(
        &self,
        id: i64,
        name: String,
        emoji: String,
        color: String,
        description: String,
    ) -> Result<()> {
        let name = name.trim();
        if name.is_empty() {
            return Err(fail("a project needs a name"));
        }
        Ok(self
            .lock()
            .store
            .update_project(id, name, &emoji, &color, &description)?)
    }

    pub fn set_project_favorite(&self, id: i64, favorite: bool) -> Result<()> {
        Ok(self.lock().store.set_project_favorite(id, favorite)?)
    }

    pub fn set_project_archived(&self, id: i64, archived: bool) -> Result<()> {
        Ok(self.lock().store.set_project_archived(id, archived)?)
    }

    pub fn delete_project(&self, id: i64) -> Result<()> {
        Ok(self.lock().store.delete_project(id)?)
    }

    pub fn set_view_style(&self, project_id: i64, board: bool) -> Result<()> {
        let style = if board {
            ViewStyle::Board
        } else {
            ViewStyle::List
        };
        Ok(self.lock().store.set_view_style(project_id, style)?)
    }

    pub fn sections(&self, project_id: i64) -> Vec<SectionRecord> {
        let g = self.lock();
        g.store
            .sections_of(project_id)
            .into_iter()
            .map(section_record)
            .collect()
    }

    pub fn add_section(&self, project_id: i64, name: String) -> Result<i64> {
        let name = name.trim();
        if name.is_empty() {
            return Err(fail("a section needs a name"));
        }
        Ok(self.lock().store.add_section(project_id, name)?)
    }

    pub fn rename_section(&self, id: i64, name: String) -> Result<()> {
        let name = name.trim();
        if name.is_empty() {
            return Err(fail("a section needs a name"));
        }
        Ok(self.lock().store.rename_section(id, name)?)
    }

    pub fn delete_section(&self, id: i64) -> Result<()> {
        Ok(self.lock().store.delete_section(id)?)
    }

    pub fn toggle_section_collapsed(&self, id: i64) -> Result<()> {
        Ok(self.lock().store.toggle_section_collapsed(id)?)
    }

    pub fn labels(&self) -> Vec<LabelRecord> {
        let g = self.lock();
        let s = &g.store;
        let mut out: Vec<LabelRecord> = s
            .labels
            .iter()
            .map(|l| LabelRecord {
                id: l.id,
                name: l.name.clone(),
                color: l.color.clone(),
                open_count: s.open_items().filter(|i| i.labels.contains(&l.id)).count() as i32,
            })
            .collect();
        out.sort_by_key(|l| l.name.to_lowercase());
        out
    }

    pub fn add_label(&self, name: String) -> Result<i64> {
        let name = name.trim().trim_start_matches('@');
        if name.is_empty() {
            return Err(fail("a label needs a name"));
        }
        Ok(self.lock().store.add_label(name)?)
    }

    pub fn update_label(&self, id: i64, name: String, color: String) -> Result<()> {
        let name = name.trim().trim_start_matches('@');
        if name.is_empty() {
            return Err(fail("a label needs a name"));
        }
        Ok(self.lock().store.update_label(id, name, &color)?)
    }

    pub fn delete_label(&self, id: i64) -> Result<()> {
        Ok(self.lock().store.delete_label(id)?)
    }

    // ----- views -----

    /// Badge counts for the filter views.
    pub fn view_counts(&self) -> Vec<ViewCount> {
        let g = self.lock();
        let s = &g.store;
        let sow = g.settings.start_week;
        metis_core::settings::ALL_VIEWS
            .iter()
            .map(|v| ViewCount {
                view: (*v).to_string(),
                title: metis_core::settings::view_title(v).to_string(),
                count: match *v {
                    "habits" => s.habits_short(today(), sow),
                    _ => s.view_count(v),
                } as i32,
            })
            .collect()
    }

    pub fn overdue_count(&self) -> i32 {
        self.lock().store.overdue_count() as i32
    }

    /// The tasks of a filter view (`today`, `scheduled`, `inbox`, …), grouped
    /// the way the desktop app groups them.
    pub fn view(&self, view: String) -> Vec<TaskGroup> {
        let g = self.lock();
        views::filter_view(&g.store, &view)
    }

    /// A project's tasks, grouped by section (unsectioned first).
    pub fn project_view(&self, project_id: i64, include_checked: bool) -> Vec<TaskGroup> {
        let g = self.lock();
        views::project_view(&g.store, project_id, include_checked)
    }

    pub fn label_view(&self, label_id: i64) -> Vec<TaskGroup> {
        let g = self.lock();
        views::label_view(&g.store, label_id)
    }

    /// Tasks, projects and labels whose name contains `query`.
    pub fn search(&self, query: String) -> Vec<TaskRecord> {
        let g = self.lock();
        views::search(&g.store, &query)
    }

    /// Open tasks due on each day from `from` for `days` days (Scheduled's strip).
    pub fn due_counts(&self, from: String, days: i32) -> Result<Vec<DayCount>> {
        let start = parse_date(&from)?;
        let g = self.lock();
        Ok((0..days.max(0) as u64)
            .map(|n| {
                let d = start + Days::new(n);
                DayCount {
                    date: fmt_date(d),
                    count: g.store.open_items().filter(|i| i.due == Some(d)).count() as i32,
                }
            })
            .collect())
    }

    // ----- tasks -----

    pub fn task(&self, id: i64) -> Option<TaskDetail> {
        let g = self.lock();
        let s = &g.store;
        let item = s.item(id)?;
        let mut subtasks: Vec<&Item> = s.children(id);
        subtasks.sort_by_key(|i| i.child_order);
        let mut reminders: Vec<ReminderRecord> = s
            .reminders_of(id)
            .into_iter()
            .map(|r| ReminderRecord {
                id: r.id,
                item_id: r.item_id,
                remind_at: fmt_datetime(r.remind_at),
                fired: r.fired,
            })
            .collect();
        reminders.sort_by(|a, b| a.remind_at.cmp(&b.remind_at));
        Some(TaskDetail {
            task: task_record(s, item),
            subtasks: subtasks.into_iter().map(|i| task_record(s, i)).collect(),
            reminders,
            attachments: s
                .attachments_of(id)
                .into_iter()
                .map(|a| AttachmentRecord {
                    id: a.id,
                    path: a.path.clone(),
                })
                .collect(),
            section_name: item
                .section_id
                .and_then(|sid| s.section(sid))
                .map(|sec| sec.name.clone()),
            parent_content: item
                .parent_id
                .and_then(|pid| s.item(pid))
                .map(|p| p.content.clone()),
        })
    }

    /// Add a task the way the desktop Quick Add does: the text is parsed
    /// (`tomorrow 9am p1 #Project @label`), explicit fields win.
    pub fn quick_add(&self, req: QuickAddRequest) -> Result<i64> {
        let mut g = self.lock();
        let Inner { store, settings } = &mut *g;
        let parsed =
            metis_core::quick_parse::parse(&req.text, today(), settings.smart_date_recognition);
        let content = parsed.content.trim().to_string();
        if content.is_empty() {
            return Err(fail("a task needs a name"));
        }
        let mut project = req.project_id.unwrap_or_else(|| store.inbox_id());
        let mut section = req.section_id;
        if req.parent_id.is_none()
            && let Some(name) = &parsed.project
            && let Some(p) = store
                .projects
                .iter()
                .find(|p| p.name.eq_ignore_ascii_case(name))
        {
            project = p.id;
            section = None;
        }
        if let Some(parent) = req.parent_id.and_then(|p| store.item(p)) {
            project = parent.project_id;
            section = parent.section_id;
        }
        let mut labels = req.label_ids.clone();
        for name in &parsed.labels {
            labels.push(store.add_label(name)?);
        }
        if let Some(l) = req.label_id {
            labels.push(l);
        }
        labels.sort_unstable();
        labels.dedup();
        let due = match opt_date(&req.due)? {
            Some(d) => Some(d),
            None => parsed.due.or(match req.view.as_deref() {
                Some("today") => Some(today()),
                Some("tomorrow") => Some(today() + Days::new(1)),
                _ => None,
            }),
        };
        let due_time = opt_time(&req.due_time)?.or(parsed.due_time);
        let priority = req
            .priority
            .map(|p| p.clamp(1, 4) as u8)
            .or(parsed.priority)
            .unwrap_or(settings.default_priority)
            .clamp(1, 4);
        let id = store.add_item(NewItem {
            project_id: project,
            section_id: section,
            parent_id: req.parent_id,
            content: &content,
            priority,
            due,
            due_time: due.and(due_time),
            labels: &labels,
            at_start: settings.new_tasks_position == NewTaskPosition::Start,
        })?;
        let deadline = opt_date(&req.deadline)?;
        if (!req.description.trim().is_empty() || req.pinned || deadline.is_some())
            && let Some(mut item) = store.item(id).cloned()
        {
            item.description = req.description.clone();
            item.pinned = req.pinned;
            item.deadline = deadline;
            store.update_item(&item)?;
        }
        if let Some(at) = req.reminder_at.as_deref().filter(|s| !s.is_empty()) {
            store.add_reminder(id, parse_datetime(at)?)?;
        }
        Ok(id)
    }

    pub fn set_checked(&self, id: i64, checked: bool) -> Result<()> {
        Ok(self.lock().store.set_checked(id, checked)?)
    }

    pub fn update_task(&self, edit: TaskEdit) -> Result<()> {
        let mut g = self.lock();
        let Some(mut item) = g.store.item(edit.id).cloned() else {
            return Err(fail(format!("task {} not found", edit.id)));
        };
        let content = edit.content.trim();
        if content.is_empty() {
            return Err(fail("a task needs a name"));
        }
        if g.store.project(edit.project_id).is_none() {
            return Err(fail("that project no longer exists"));
        }
        let section = edit.section_id.filter(|sid| {
            g.store
                .section(*sid)
                .is_some_and(|s| s.project_id == edit.project_id)
        });
        item.content = content.to_string();
        item.description = edit.description;
        item.priority = edit.priority.clamp(1, 4) as u8;
        item.due = opt_date(&edit.due)?;
        item.due_time = item.due.and(opt_time(&edit.due_time)?);
        item.deadline = opt_date(&edit.deadline)?;
        item.pinned = edit.pinned;
        item.labels = edit.label_ids;
        if item.parent_id.is_some() && item.project_id != edit.project_id {
            // A subtask moved to another project becomes a root task there.
            let mut g2 = g;
            g2.store
                .move_item(item.id, edit.project_id, section, None)?;
            item.parent_id = None;
            item.project_id = edit.project_id;
            item.section_id = section;
            g2.store.update_item(&item)?;
            return Ok(());
        }
        item.project_id = edit.project_id;
        item.section_id = section;
        Ok(g.store.update_item(&item)?)
    }

    /// Reschedule only (swipe actions, Scheduled's strip).
    pub fn set_due(&self, id: i64, due: Option<String>) -> Result<()> {
        let mut g = self.lock();
        let Some(mut item) = g.store.item(id).cloned() else {
            return Err(fail(format!("task {id} not found")));
        };
        item.due = opt_date(&due)?;
        if item.due.is_none() {
            item.due_time = None;
        }
        Ok(g.store.update_item(&item)?)
    }

    pub fn set_pinned(&self, id: i64, pinned: bool) -> Result<()> {
        let mut g = self.lock();
        let Some(mut item) = g.store.item(id).cloned() else {
            return Err(fail(format!("task {id} not found")));
        };
        item.pinned = pinned;
        Ok(g.store.update_item(&item)?)
    }

    pub fn delete_task(&self, id: i64) -> Result<()> {
        Ok(self.lock().store.delete_item(id)?)
    }

    /// Move a root task to `project_id`/`section_id`, before `before` (or last).
    pub fn move_task(
        &self,
        id: i64,
        project_id: i64,
        section_id: Option<i64>,
        before: Option<i64>,
    ) -> Result<()> {
        Ok(self
            .lock()
            .store
            .move_item(id, project_id, section_id, before)?)
    }

    // ----- reminders -----

    pub fn add_reminder(&self, item_id: i64, at: String) -> Result<i64> {
        let at = parse_datetime(&at)?;
        Ok(self.lock().store.add_reminder(item_id, at)?)
    }

    pub fn add_attachment(&self, item_id: i64, path: String) -> Result<i64> {
        if path.trim().is_empty() {
            return Err(fail("no file"));
        }
        Ok(self.lock().store.add_attachment(item_id, &path)?)
    }

    pub fn delete_attachment(&self, id: i64) -> Result<()> {
        Ok(self.lock().store.delete_attachment(id)?)
    }

    pub fn delete_reminder(&self, id: i64) -> Result<()> {
        Ok(self.lock().store.delete_reminder(id)?)
    }

    /// Reminders due at or before `now` that haven't been shown.
    pub fn due_reminders(&self, now: String) -> Result<Vec<PendingReminder>> {
        let now = parse_datetime(&now)?;
        let g = self.lock();
        let offset = auto_offset(&g.settings);
        let due = g.store.due_reminders(now, offset)?;
        Ok(due
            .into_iter()
            .filter_map(|r| pending(&g.store, &r, offset))
            .collect())
    }

    /// Mark a reminder as shown, so it isn't shown again.
    pub fn mark_reminder_fired(&self, reminder: PendingReminder) -> Result<()> {
        let r = match (reminder.reminder_id, reminder.due) {
            (Some(reminder_id), _) => DueReminder::Explicit {
                reminder_id,
                item_id: reminder.item_id,
            },
            (None, Some(due)) => DueReminder::Automatic {
                item_id: reminder.item_id,
                due: parse_datetime(&due)?,
            },
            (None, None) => return Err(fail("reminder without an id or a due time")),
        };
        Ok(self.lock().store.mark_fired(&r)?)
    }

    /// The next time a reminder fires after `now`, for the alarm.
    pub fn next_reminder_at(&self, now: String) -> Result<Option<String>> {
        let now = parse_datetime(&now)?;
        let g = self.lock();
        let s = &g.store;
        let explicit = s
            .reminders
            .iter()
            .filter(|r| !r.fired && r.remind_at > now)
            .filter(|r| s.item(r.item_id).is_some_and(|i| !i.checked))
            .map(|r| r.remind_at);
        let automatic = auto_offset(&g.settings).into_iter().flat_map(|offset| {
            s.open_items()
                .filter_map(|i| i.due_datetime())
                .map(move |due| due - chrono::Duration::minutes(offset))
                .filter(move |at| *at > now)
        });
        Ok(explicit.chain(automatic).min().map(fmt_datetime))
    }

    // ----- habits -----

    /// The habits week `offset` weeks from this one (0 = this week).
    pub fn habit_week(&self, offset: i32) -> HabitWeek {
        let g = self.lock();
        let s = &g.store;
        let sow = g.settings.start_week;
        let today = today();
        let this_week = week_start(today, sow);
        let start = if offset >= 0 {
            this_week + Days::new(7 * offset as u64)
        } else {
            this_week - Days::new(7 * offset.unsigned_abs() as u64)
        };
        let days = week_days(start);
        let mut habits: Vec<&metis_core::habit::Habit> = s.active_habits().collect();
        habits.sort_by_key(|h| h.child_order);
        let rows: Vec<HabitRow> = habits
            .into_iter()
            .map(|h| HabitRow {
                id: h.id,
                name: h.name.clone(),
                emoji: h.emoji.clone(),
                color: h.color.clone(),
                weekly_target: h.weekly_target as i32,
                project_id: h.project_id,
                project_name: h
                    .project_id
                    .and_then(|p| s.project(p))
                    .map(|p| p.name.clone()),
                checks: days.iter().map(|d| s.habit_checked(h.id, *d)).collect(),
                count: s.habit_week_count(h.id, start) as i32,
                met: s.habit_week_met(h.id, start),
                streak: s.habit_streak(h.id, today, sow) as i32,
                best_streak: s.habit_best_streak(h.id, sow) as i32,
            })
            .collect();
        let (on_track, total) = s.habits_on_track(start);
        HabitWeek {
            start: fmt_date(start),
            days: days.iter().map(|d| fmt_date(*d)).collect(),
            today: fmt_date(today),
            habits: rows,
            on_track: on_track as i32,
            total: total as i32,
        }
    }

    /// Tick or untick a day. Returns whether it's ticked afterwards.
    pub fn toggle_habit_day(&self, id: i64, day: String) -> Result<bool> {
        let day = parse_date(&day)?;
        Ok(self.lock().store.toggle_habit_day(id, day, today())?)
    }

    pub fn habit(&self, id: i64) -> Option<HabitDraftRecord> {
        let g = self.lock();
        g.store.habit(id).map(|h| HabitDraftRecord {
            name: h.name.clone(),
            emoji: h.emoji.clone(),
            color: h.color.clone(),
            weekly_target: h.weekly_target as i32,
            project_id: h.project_id,
        })
    }

    pub fn add_habit(&self, draft: HabitDraftRecord) -> Result<i64> {
        Ok(self.lock().store.add_habit(&habit_draft(draft))?)
    }

    pub fn update_habit(&self, id: i64, draft: HabitDraftRecord) -> Result<()> {
        Ok(self.lock().store.update_habit(id, &habit_draft(draft))?)
    }

    pub fn set_habit_archived(&self, id: i64, archived: bool) -> Result<()> {
        Ok(self.lock().store.set_habit_archived(id, archived)?)
    }

    pub fn delete_habit(&self, id: i64) -> Result<()> {
        Ok(self.lock().store.delete_habit(id)?)
    }

    // ----- productivity -----

    pub fn stats(&self, days: i32) -> StatsRecord {
        let g = self.lock();
        let s = &g.store;
        let today = today();
        let week = week_start(today, g.settings.start_week);
        StatsRecord {
            completed_today: s.completed_between(today, today) as i32,
            daily_goal: g.settings.daily_task_goal as i32,
            completed_week: s.completed_between(week, today) as i32,
            weekly_goal: g.settings.weekly_task_goal as i32,
            streak: s.streak(g.settings.daily_task_goal as usize, today) as i32,
            last_days: s
                .completed_per_day(days.max(1) as u64, today)
                .into_iter()
                .map(|(d, n)| DayCount {
                    date: fmt_date(d),
                    count: n as i32,
                })
                .collect(),
        }
    }

    // ----- backups -----

    /// The whole database as a Metis backup (same format as the desktop app).
    pub fn export_backup(&self) -> Result<String> {
        let g = self.lock();
        serde_json::to_string_pretty(&g.store.to_backup_json())
            .map_err(|e| fail(format!("can't write the backup: {e}")))
    }

    /// Replace everything with a Metis backup.
    pub fn import_backup(&self, json: String) -> Result<()> {
        let value: serde_json::Value =
            serde_json::from_str(&json).map_err(|_| fail("backup is not valid JSON"))?;
        Ok(self.lock().store.restore_from_json(&value)?)
    }

    /// Import a Planify database or backup (the desktop "Import"). Tasks that
    /// already exist are replaced when `replace`, else kept. Returns a summary.
    pub fn import_file(
        &self,
        file_name: String,
        contents: Vec<u8>,
        replace: bool,
    ) -> Result<String> {
        let path = self.cache_dir.join("import").join(sanitize(&file_name));
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| fail(e.to_string()))?;
        }
        std::fs::write(&path, contents).map_err(|e| fail(e.to_string()))?;
        let data = metis_core::import::read_external_file(&path);
        let _ = std::fs::remove_file(&path);
        let on_existing = if replace {
            metis_core::import::OnExisting::Replace
        } else {
            metis_core::import::OnExisting::Skip
        };
        let report = metis_core::import::apply(&mut self.lock().store, &data?, on_existing)?;
        Ok(report.to_string())
    }

    pub fn clear_all(&self) -> Result<()> {
        Ok(self.lock().store.clear_all()?)
    }

    // ----- settings -----

    pub fn settings(&self) -> SettingsRecord {
        let g = self.lock();
        settings_record(&g.settings)
    }

    pub fn update_settings(&self, rec: SettingsRecord) -> Result<()> {
        let mut g = self.lock();
        apply_settings(&mut g.settings, &rec)?;
        g.settings.save();
        Ok(())
    }

    // ----- notarization proofs -----

    /// Check a `.metis-proof.json` file: always the offline check, and the
    /// on-chain check through the public indexer unless `offline`.
    pub fn verify_proof(&self, contents: Vec<u8>, offline: bool) -> ProofCheck {
        let path = self.cache_dir.join("verify").join("proof.metis-proof.json");
        if let Some(dir) = path.parent()
            && let Err(e) = std::fs::create_dir_all(dir)
        {
            return ProofCheck {
                code: 3,
                message: e.to_string(),
            };
        }
        if let Err(e) = std::fs::write(&path, &contents) {
            return ProofCheck {
                code: 3,
                message: e.to_string(),
            };
        }
        let mut args = Vec::new();
        if offline {
            args.push("--offline".to_string());
        }
        args.push(path.display().to_string());
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = metis_core::cli::verify_proof_to(&args, &mut out, &mut err);
        let _ = std::fs::remove_file(&path);
        let mut message = String::from_utf8_lossy(&out).trim().to_string();
        let err = String::from_utf8_lossy(&err).trim().to_string();
        if !err.is_empty() {
            if !message.is_empty() {
                message.push('\n');
            }
            message.push_str(&err.replace(&path.display().to_string(), "proof"));
        }
        ProofCheck { code, message }
    }
}

// ----- conversions -----------------------------------------------------------

fn project_record(s: &Store, p: &metis_core::store::Project) -> ProjectRecord {
    ProjectRecord {
        id: p.id,
        name: p.name.clone(),
        description: p.description.clone(),
        color: p.color.clone(),
        emoji: p.emoji.clone(),
        parent_id: p.parent_id,
        is_inbox: p.is_inbox,
        is_favorite: p.is_favorite,
        is_archived: p.is_archived,
        view_style: match p.view_style {
            ViewStyle::List => "list",
            ViewStyle::Board => "board",
        }
        .to_string(),
        open_count: s.open_count(p.id) as i32,
    }
}

fn section_record(s: &metis_core::store::Section) -> SectionRecord {
    SectionRecord {
        id: s.id,
        project_id: s.project_id,
        name: s.name.clone(),
        collapsed: s.collapsed,
    }
}

pub(crate) fn task_record(s: &Store, i: &Item) -> TaskRecord {
    let project = s.project(i.project_id);
    let children = s.children(i.id);
    let mut label_ids = i.labels.clone();
    label_ids.sort_by_key(|l| s.label(*l).map(|l| l.name.to_lowercase()));
    TaskRecord {
        id: i.id,
        project_id: i.project_id,
        project_name: project.map(|p| p.name.clone()).unwrap_or_default(),
        project_color: project.map(|p| p.color.clone()).unwrap_or_default(),
        project_emoji: project.map(|p| p.emoji.clone()).unwrap_or_default(),
        section_id: i.section_id,
        parent_id: i.parent_id,
        content: i.content.clone(),
        description: i.description.clone(),
        priority: i.priority as i32,
        due: i.due.map(fmt_date),
        due_time: i.due_time.map(fmt_time),
        deadline: i.deadline.map(fmt_date),
        pinned: i.pinned,
        checked: i.checked,
        completed_at: i.completed_at.clone(),
        added_at: i.added_at.clone(),
        label_names: label_ids
            .iter()
            .filter_map(|l| s.label(*l))
            .map(|l| l.name.clone())
            .collect(),
        label_ids,
        subtask_count: children.len() as i32,
        subtask_done: children.iter().filter(|c| c.checked).count() as i32,
        has_reminder: s.reminders.iter().any(|r| r.item_id == i.id && !r.fired),
        overdue: !i.checked && i.due.is_some_and(|d| d < today()),
    }
}

fn auto_offset(settings: &Settings) -> Option<i64> {
    settings.automatic_reminders_enabled.then(|| {
        AUTO_REMINDER_CHOICES
            .get(settings.automatic_reminders)
            .map_or(0, |(_, m)| *m)
    })
}

fn pending(s: &Store, r: &DueReminder, offset: Option<i64>) -> Option<PendingReminder> {
    let item = s.item(r.item_id())?;
    let project_name = s
        .project(item.project_id)
        .map(|p| p.name.clone())
        .unwrap_or_default();
    Some(match r {
        DueReminder::Explicit { reminder_id, .. } => PendingReminder {
            reminder_id: Some(*reminder_id),
            item_id: item.id,
            at: s
                .reminders
                .iter()
                .find(|x| x.id == *reminder_id)
                .map(|x| fmt_datetime(x.remind_at))
                .unwrap_or_default(),
            due: None,
            title: item.content.clone(),
            project_name,
        },
        DueReminder::Automatic { due, .. } => PendingReminder {
            reminder_id: None,
            item_id: item.id,
            at: fmt_datetime(*due - chrono::Duration::minutes(offset.unwrap_or(0))),
            due: Some(fmt_datetime(*due)),
            title: item.content.clone(),
            project_name,
        },
    })
}

fn habit_draft(d: HabitDraftRecord) -> HabitDraft {
    HabitDraft {
        name: d.name,
        emoji: d.emoji,
        color: d.color,
        weekly_target: d.weekly_target.clamp(1, 7) as u8,
        project_id: d.project_id,
    }
}

fn settings_record(s: &Settings) -> SettingsRecord {
    SettingsRecord {
        style_set: format!("{:?}", s.style_set),
        system_appearance: s.system_appearance,
        appearance: format!("{:?}", s.appearance),
        start_week: format!("{:?}", s.start_week),
        clock_format: format!("{:?}", s.clock_format),
        smart_date_recognition: s.smart_date_recognition,
        default_priority: s.default_priority as i32,
        new_tasks_position: format!("{:?}", s.new_tasks_position),
        daily_task_goal: s.daily_task_goal as i32,
        weekly_task_goal: s.weekly_task_goal as i32,
        automatic_reminders_enabled: s.automatic_reminders_enabled,
        automatic_reminders: s.automatic_reminders as i32,
        home_view: s.home_view.clone(),
        show_tasks_count: s.show_tasks_count,
        accent: s.accent.clone(),
        views_visible: s.views_order_visible.clone(),
        complete_with_undo: s.complete_task == CompleteTask::WithUndo,
        backup_automatic: s.backup_automatic,
        backup_max_count: s.backup_max_count as i32,
    }
}

fn apply_settings(s: &mut Settings, r: &SettingsRecord) -> Result<()> {
    s.style_set = StyleSet::ALL
        .into_iter()
        .find(|v| format!("{v:?}") == r.style_set)
        .ok_or_else(|| fail(format!("unknown style set {}", r.style_set)))?;
    s.appearance = Appearance::ALL
        .into_iter()
        .find(|v| format!("{v:?}") == r.appearance)
        .ok_or_else(|| fail(format!("unknown appearance {}", r.appearance)))?;
    s.system_appearance = r.system_appearance;
    s.start_week = match r.start_week.as_str() {
        "Sunday" => StartOfWeek::Sunday,
        _ => StartOfWeek::Monday,
    };
    s.clock_format = [ClockFormat::H24, ClockFormat::H12]
        .into_iter()
        .find(|v| format!("{v:?}") == r.clock_format)
        .unwrap_or_default();
    s.smart_date_recognition = r.smart_date_recognition;
    s.default_priority = r.default_priority.clamp(1, 4) as u8;
    s.new_tasks_position = match r.new_tasks_position.as_str() {
        "Start" => NewTaskPosition::Start,
        _ => NewTaskPosition::End,
    };
    s.daily_task_goal = r.daily_task_goal.max(1) as u32;
    s.weekly_task_goal = r.weekly_task_goal.max(1) as u32;
    s.automatic_reminders_enabled = r.automatic_reminders_enabled;
    s.automatic_reminders =
        (r.automatic_reminders.max(0) as usize).min(AUTO_REMINDER_CHOICES.len() - 1);
    s.home_view = r.home_view.clone();
    s.show_tasks_count = r.show_tasks_count;
    s.accent = r.accent.clone();
    s.views_order_visible = r
        .views_visible
        .iter()
        .filter(|v| metis_core::settings::ALL_VIEWS.contains(&v.as_str()))
        .cloned()
        .collect();
    s.complete_task = if r.complete_with_undo {
        CompleteTask::WithUndo
    } else {
        CompleteTask::Instantly
    };
    s.backup_automatic = r.backup_automatic;
    s.backup_max_count = r.backup_max_count.clamp(1, 365) as u32;
    Ok(())
}

fn sanitize(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or("import");
    let clean: String = base
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    if clean.is_empty() {
        "import".into()
    } else {
        clean
    }
}

fn init_logging() {
    #[cfg(target_os = "android")]
    {
        android_logger::init_once(
            android_logger::Config::default()
                .with_max_level(log::LevelFilter::Info)
                .with_tag("metis"),
        );
        // Panics print to stderr, which Android drops: log them instead.
        static HOOK: std::sync::Once = std::sync::Once::new();
        HOOK.call_once(|| {
            let default = std::panic::take_hook();
            std::panic::set_hook(Box::new(move |info| {
                log::error!(
                    "panic: {info}\n{}",
                    std::backtrace::Backtrace::force_capture()
                );
                default(info);
            }));
        });
    }
}

/// Called once from Kotlin (`TlsInit.init(context)`, a plain JNI method next
/// to the UniFFI bindings): rustls-platform-verifier, which the Midnight
/// crates use to download the ZK parameters, checks certificates through
/// Android and needs the app context for it.
#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_network_midnight_metis_TlsInit_init<'caller>(
    mut env: jni::EnvUnowned<'caller>,
    _class: jni::objects::JClass<'caller>,
    context: jni::objects::JObject<'caller>,
) {
    let outcome = env.with_env(|env| -> jni::errors::Result<()> {
        rustls_platform_verifier::android::init_with_env(env, context)
    });
    if let jni::Outcome::Err(e) = outcome.into_outcome() {
        log::error!("TLS verifier set-up failed: {e}");
    }
}

#[cfg(test)]
mod tests;
