//! Root view: owns the store, the navigation state and every overlay.
//!
//! Layout (drawn with Zed's chrome):
//!
//! ```text
//! ┌ sidebar header ─┬ content header ───────────── sort ⋮  ─ □ ✕ ┐
//! │ filter cards     │ title / description                       │ details panel
//! │ On This Computer │ tasks / board columns …              (+)  │ (optional)
//! ├──────────────────┴───────────────────────────────────────────┤
//! │ status bar (Zed-style info bar)                               │
//! └───────────────────────────────────────────────────────────────┘
//! ```

use std::collections::HashSet;
use std::path::PathBuf;
use std::time::Duration;

use chrono::{NaiveDate, NaiveTime};
use gpui::{
    AnyElement, App, Context, Decorations, Entity, FocusHandle, Focusable, FontWeight, KeyBinding,
    Modifiers, MouseButton, Pixels, Point, ResizeEdge, SharedString, Size, Subscription, Window,
    actions, anchored, deferred, div, point, prelude::*, px,
};
use gpui_component::date_picker::{DatePickerEvent, DatePickerState};
use gpui_component::input::{InputEvent, InputState};

use crate::settings::{AUTO_REMINDER_CHOICES, CompleteTask, Settings};
use crate::store::{DueReminder, Id, Item, Store, ViewStyle};
use crate::theme::Theme;
use crate::ui::{self, Menu, MenuItem, icon, theme};

actions!(
    metis,
    [
        NewTask,
        NewProject,
        NewSection,
        QuickFind,
        Quit,
        About,
        OpenPreferences,
        OpenProductivity,
        ToggleSidebar,
        ToggleBoard,
        ShowShortcuts,
        OpenHome,
        OpenInbox,
        OpenToday,
        OpenScheduled,
        OpenLabels,
        OpenPinboard,
        NextProject,
        PreviousProject,
        Dismiss,
        OpenProject1,
        OpenProject2,
        OpenProject3,
        OpenProject4,
        OpenProject5,
        OpenProject6,
        OpenProject7,
        OpenProject8,
        OpenProject9,
        HabitsPreviousWeek,
        HabitsNextWeek,
        HabitsThisWeek,
        HabitsUp,
        HabitsDown,
        HabitsLeft,
        HabitsRight,
        HabitsToggle,
    ]
);

/// Keyboard shortcuts, plus Zed's
/// `ctrl-k` for quick find. Single-letter keys only fire outside text inputs.
pub fn bindings() -> Vec<KeyBinding> {
    let ws = Some("Workspace && !Input");
    let any = Some("Workspace");
    let m = if cfg!(target_os = "macos") {
        "cmd"
    } else {
        "ctrl"
    };
    let k = |key: &str| format!("{m}-{key}");
    vec![
        KeyBinding::new("a", NewTask, ws),
        KeyBinding::new("p", NewProject, ws),
        KeyBinding::new("s", NewSection, ws),
        KeyBinding::new("m", ToggleSidebar, ws),
        KeyBinding::new("b", ToggleBoard, ws),
        // Habits view only (the handlers pass them on elsewhere).
        KeyBinding::new("[", HabitsPreviousWeek, ws),
        KeyBinding::new("]", HabitsNextWeek, ws),
        KeyBinding::new("t", HabitsThisWeek, ws),
        KeyBinding::new("up", HabitsUp, ws),
        KeyBinding::new("down", HabitsDown, ws),
        KeyBinding::new("left", HabitsLeft, ws),
        KeyBinding::new("right", HabitsRight, ws),
        KeyBinding::new("space", HabitsToggle, ws),
        KeyBinding::new(&k("f"), QuickFind, any),
        KeyBinding::new(&k("k"), QuickFind, any),
        KeyBinding::new(&k("q"), Quit, any),
        KeyBinding::new(&k(","), OpenPreferences, any),
        KeyBinding::new("f1", ShowShortcuts, any),
        KeyBinding::new(&k("h"), OpenHome, any),
        KeyBinding::new(&k("i"), OpenInbox, any),
        KeyBinding::new(&k("t"), OpenToday, any),
        KeyBinding::new(&k("u"), OpenScheduled, any),
        KeyBinding::new(&k("l"), OpenLabels, any),
        KeyBinding::new(&k("p"), OpenPinboard, any),
        KeyBinding::new(&k("pagedown"), NextProject, any),
        KeyBinding::new(&k("pageup"), PreviousProject, any),
        // Inputs propagate Escape they don't use, so this also fires from them.
        KeyBinding::new("escape", Dismiss, any),
        KeyBinding::new(&k("1"), OpenProject1, any),
        KeyBinding::new(&k("2"), OpenProject2, any),
        KeyBinding::new(&k("3"), OpenProject3, any),
        KeyBinding::new(&k("4"), OpenProject4, any),
        KeyBinding::new(&k("5"), OpenProject5, any),
        KeyBinding::new(&k("6"), OpenProject6, any),
        KeyBinding::new(&k("7"), OpenProject7, any),
        KeyBinding::new(&k("8"), OpenProject8, any),
        KeyBinding::new(&k("9"), OpenProject9, any),
    ]
}

#[derive(Clone, Debug, PartialEq)]
pub enum View {
    Filter(String),
    Project(Id),
    Label(Id),
    /// Teams' activity feed (`team_ui.rs`).
    Activity,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrefPage {
    Main,
    Accounts,
    HomeView,
    General,
    TaskSettings,
    Sidebar,
    Appearance,
    CalendarEvents,
    QuickAdd,
    Backups,
    /// Accounts → Midnight (Notarize).
    Midnight,
    /// Accounts → Teams.
    Teams,
}

impl PrefPage {
    pub fn title(self) -> &'static str {
        match self {
            PrefPage::Main => "Preferences",
            PrefPage::Accounts => "Accounts",
            PrefPage::HomeView => "Home View",
            PrefPage::General => "General",
            PrefPage::TaskSettings => "Task Settings",
            PrefPage::Sidebar => "Sidebar",
            PrefPage::Appearance => "Appearance",
            PrefPage::CalendarEvents => "Calendar Events",
            PrefPage::QuickAdd => "Quick Add",
            PrefPage::Backups => "Backups",
            PrefPage::Midnight => "Midnight",
            PrefPage::Teams => "Teams",
        }
    }

    /// Where the back button goes.
    pub fn parent(self) -> PrefPage {
        match self {
            PrefPage::Midnight | PrefPage::Teams => PrefPage::Accounts,
            _ => PrefPage::Main,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Modal {
    Preferences(PrefPage),
    QuickAdd {
        project: Id,
        section: Option<Id>,
        parent: Option<Id>,
    },
    QuickFind,
    NewProject {
        color: &'static str,
    },
    NewSection {
        project: Id,
    },
    Shortcuts,
    About,
    Productivity,
    /// Replace all data with a backup (destructive, so confirmed first).
    ConfirmRestore(PathBuf),
    /// Add another app's database/backup to the current data.
    ConfirmImport(PathBuf),
    /// Confirm notarizing a task or project.
    Notarize(crate::notary::Target),
    /// Show the Notarize wallet's recovery phrase (after a warning).
    RecoveryPhrase,
    /// Replace the Notarize wallet from a recovery phrase.
    RestorePhrase,
    /// The details panel's description, in a large editor ("expand").
    Description(Id),
    /// The team recovery phrase, once, right after the identity is made.
    TeamPhrase,
    /// Type the team recovery phrase (replace key, or restore).
    TeamPhraseEntry,
    /// Turn a project into a team project.
    TeamCreate(Id),
    /// Join a team from an invite file.
    TeamJoin(PathBuf),
    TeamSettings(Id),
    /// Propose a change to a team's policy (every lead must approve).
    TeamPropose(Id),
    /// Offer to become a lead of a team (needs the recovery phrase).
    TeamLeadOffer(Id),
    /// Add (None) or edit a habit (`habits_ui.rs`).
    Habit(Option<Id>),
    /// Confirm deleting a habit and its ticks.
    DeleteHabit(Id),
    /// Confirm sealing a week of habits on Midnight.
    SealWeek(chrono::NaiveDate),
    /// Stake on a habit (`habit_stake_ui.rs`).
    Stake(Id),
    /// Stakes: the contract, your stakes, weeks you referee.
    Stakes,
}

/// Reminder chosen in the add dialog, applied once the task exists.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReminderPreset {
    AtDue,
    Before30,
    In30,
    In1h,
    Tomorrow9,
}

impl ReminderPreset {
    pub const ALL: [ReminderPreset; 5] = [
        Self::AtDue,
        Self::Before30,
        Self::In30,
        Self::In1h,
        Self::Tomorrow9,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::AtDue => "At due time",
            Self::Before30 => "30 minutes before",
            Self::In30 => "In 30 minutes",
            Self::In1h => "In 1 hour",
            Self::Tomorrow9 => "Tomorrow 9:00",
        }
    }

    /// When the reminder fires, given the task's due date and time.
    pub fn resolve(self, due: Option<chrono::NaiveDateTime>) -> Option<chrono::NaiveDateTime> {
        let now = crate::store::now();
        let round = |dt: chrono::NaiveDateTime| {
            use chrono::Timelike as _;
            dt.with_second(0)
                .and_then(|d| d.with_nanosecond(0))
                .unwrap_or(dt)
        };
        match self {
            Self::AtDue => due,
            Self::Before30 => due.map(|d| d - chrono::Duration::minutes(30)),
            Self::In30 => Some(round(now + chrono::Duration::minutes(30))),
            Self::In1h => Some(round(now + chrono::Duration::hours(1))),
            Self::Tomorrow9 => (crate::store::today() + chrono::Days::new(1)).and_hms_opt(9, 0, 0),
        }
    }
}

/// Properties picked in the add dialog's toolbar before the task exists.
/// They win over what Quick Add parses from the typed text.
#[derive(Clone, Debug, Default)]
pub struct QuickDraft {
    /// `Some` once the user picked a date in the toolbar (`Some(None)` = "No date").
    pub due: Option<Option<NaiveDate>>,
    pub due_time: Option<NaiveTime>,
    pub priority: Option<u8>,
    pub labels: Vec<Id>,
    pub pinned: bool,
    pub deadline: Option<NaiveDate>,
    pub reminder: Option<ReminderPreset>,
}

/// Active lower tab in the sliding task detail inspector (`src/detail.rs`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DetailTab {
    #[default]
    Subtasks,
    Thread,
    Attachments,
    Proof,
}

/// Reversible mutation shown inline in the Zed-style status bar with `Undo`.
#[derive(Clone, Debug)]
pub enum UndoAction {
    Uncheck(Vec<Id>),
    RestoreDue(Vec<(Id, Option<NaiveDate>, Option<NaiveTime>)>),
    RestoreMove(Vec<(Id, Id, Option<Id>)>),
}

pub struct Toast {
    pub message: SharedString,
    pub undo: Option<UndoAction>,
    /// Errors and reminders float above the canvas; routine confirmations with
    /// optional Undo stay calm and inline inside the 26px status bar.
    pub floating: bool,
    /// Identifies this toast so an older dismiss timer can't close a newer one.
    pub id: u64,
}

/// Payload while dragging tasks.
#[derive(Clone)]
pub struct DraggedTasks {
    pub ids: Vec<Id>,
    pub title: SharedString,
}

/// Floating elevated card preview that follows the cursor while dragging.
pub struct DragPreview(pub DraggedTasks);

impl Render for DragPreview {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme(cx);
        let extra = self.0.ids.len().saturating_sub(1);
        div()
            .relative()
            .pt(px(2.))
            .pl(px(3.))
            // Subtle stacked shadow layer when dragging multiple cards.
            .when(extra > 0, |d| {
                d.child(
                    div()
                        .absolute()
                        .top(px(6.))
                        .left(px(7.))
                        .right(px(-3.))
                        .bottom(px(-3.))
                        .rounded(px(9.))
                        .bg(t.panel)
                        .border_1()
                        .border_color(t.border),
                )
            })
            .child(
                div()
                    .relative()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .max_w(px(300.))
                    .pl(px(8.))
                    .pr(px(12.))
                    .py(px(8.))
                    .rounded(px(9.))
                    .bg(t.elevated)
                    .border_1()
                    .border_color(t.accent.opacity(0.85))
                    .shadow_2xl()
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(t.text)
                    .font_family(UI_FONT)
                    .child(div().w(px(3.)).h(px(18.)).rounded_full().bg(t.accent))
                    .child(icon("grip-vertical", px(14.), t.text_muted))
                    .child(div().truncate().child(self.0.title.clone()))
                    .when(extra > 0, |d| {
                        d.child(
                            div()
                                .flex_shrink_0()
                                .px(px(6.))
                                .py(px(1.))
                                .rounded_full()
                                .bg(t.accent)
                                .text_xs()
                                .font_weight(FontWeight::BOLD)
                                .text_color(t.on_accent)
                                .child(format!("+{extra}")),
                        )
                    }),
            )
    }
}

pub struct Workspace {
    pub store: Store,
    pub view: View,
    pub sidebar_open: bool,
    /// Narrow window: the sidebar floats over the content when shown.
    pub sidebar_overlay: bool,
    /// Board view horizontal scroll (for the scrollbar under the columns).
    pub board_scroll: gpui::ScrollHandle,
    /// Dragging the board scrollbar thumb: (mouse x, scroll offset x) at start.
    pub board_thumb_drag: Option<(Pixels, Pixels)>,
    /// Tasks expanded inline (in-list editor).
    pub expanded: HashSet<Id>,
    /// Task shown in the details sidebar (`None` renders Project & Trust Overview).
    pub detail_item: Option<Id>,
    /// Active lower tab inside the task detail inspector.
    pub detail_tab: DetailTab,
    /// Two-state right inspector explicitly toggled open (shows Project Overview when no task selected).
    pub inspector_open: bool,
    /// First day of the 4-day focus grid in Scheduled view (`None` = today).
    pub scheduled_focus_start: Option<NaiveDate>,
    /// Whether the side-by-side Backlog rail in Scheduled view is expanded.
    pub scheduled_backlog_open: bool,
    pub show_completed: bool,
    pub menu: Option<Menu>,
    pub modal: Option<Modal>,
    pub toast: Option<Toast>,
    pub resizing_sidebar: bool,
    pub backups: Vec<String>,
    /// The other app's backup files found on this computer (refreshed with `backups`).
    pub external_backups: Vec<crate::import::ExternalBackupFile>,
    /// Cached preview for the import confirmation (path, plan or error).
    pub import_preview: Option<(PathBuf, Result<crate::import::ImportPlan, String>)>,
    /// Multi-selection (ctrl/cmd-click, shift-click), in click order.
    pub selection: Vec<Id>,
    selection_anchor: Option<Id>,
    /// Task ids in on-screen order, rebuilt every frame (for shift-click ranges).
    pub visible_order: Vec<Id>,
    pub productivity_range: u64,
    /// Element bounds recorded during paint, keyed by name (menu anchoring).
    pub anchors: Anchors,
    /// Description box in the details panel shown tall.
    /// Notarize on Midnight (`notarize_ui.rs`).
    pub notarize: crate::notarize_ui::NotarizeUi,
    /// About's Check for Updates (`update.rs`).
    pub update: crate::update::UpdateUi,
    /// Teams (`team_ui.rs`).
    pub teams: crate::team_ui::TeamUi,
    /// Habits (`habits_ui.rs`).
    pub habits: crate::habits_ui::HabitsUi,
    toast_counter: u64,

    pub title_input: Entity<InputState>,
    pub description_input: Entity<InputState>,
    pub quick_input: Entity<InputState>,
    /// Description field of the add dialog.
    pub quick_description: Entity<InputState>,
    /// Toolbar choices in the add dialog.
    pub quick_draft: QuickDraft,
    pub find_input: Entity<InputState>,
    pub name_input: Entity<InputState>,
    pub due_picker: Entity<DatePickerState>,
    /// Which task the editors currently edit.
    pub editing: Option<Id>,

    focus_handle: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl Focusable for Workspace {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Workspace {
    pub fn new(store: Store, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = |placeholder: &str, window: &mut Window, cx: &mut Context<Self>| {
            let placeholder = placeholder.to_string();
            cx.new(|cx| InputState::new(window, cx).placeholder(placeholder))
        };
        let title_input = input("Task name", window, cx);
        let description_input = cx.new(|cx| {
            InputState::new(window, cx)
                .multi_line(true)
                .auto_grow(1, 8)
                .placeholder("Add a description…")
        });
        let quick_input = input("To-do name", window, cx);
        let quick_description = cx.new(|cx| {
            InputState::new(window, cx)
                .multi_line(true)
                .auto_grow(3, 8)
                .placeholder("Add a description…")
        });
        let find_input = input("Search tasks, projects and labels…", window, cx);
        let name_input = input("Name", window, cx);
        let due_picker = cx.new(|cx| DatePickerState::new(window, cx).date_format("%a %b %-d"));

        let mut subscriptions = vec![
            cx.subscribe_in(
                &title_input,
                window,
                |this, _, ev: &InputEvent, window, cx| match ev {
                    InputEvent::PressEnter { .. } => this.commit_edit(window, cx),
                    InputEvent::Blur => this.commit_edit(window, cx),
                    _ => {}
                },
            ),
            cx.subscribe_in(
                &description_input,
                window,
                |this, _, ev: &InputEvent, window, cx| {
                    if matches!(
                        ev,
                        InputEvent::Blur | InputEvent::PressEnter { secondary: true }
                    ) {
                        this.commit_edit(window, cx)
                    }
                },
            ),
            cx.subscribe_in(
                &quick_input,
                window,
                |this, _, ev: &InputEvent, window, cx| match ev {
                    InputEvent::PressEnter { .. } => this.submit_quick_add(window, cx),
                    InputEvent::Change => cx.notify(),
                    _ => {}
                },
            ),
            cx.subscribe_in(
                &find_input,
                window,
                |this, _, ev: &InputEvent, window, cx| match ev {
                    InputEvent::PressEnter { .. } => this.open_first_search_result(window, cx),
                    InputEvent::Change => cx.notify(),
                    _ => {}
                },
            ),
            cx.subscribe_in(
                &name_input,
                window,
                |this, _, ev: &InputEvent, window, cx| match ev {
                    InputEvent::PressEnter { .. } => this.submit_name(window, cx),
                    InputEvent::Change => cx.notify(),
                    _ => {}
                },
            ),
            cx.subscribe_in(
                &due_picker,
                window,
                |this, _, ev: &DatePickerEvent, _, cx| {
                    let DatePickerEvent::Change(date) = ev;
                    let due = match date {
                        gpui_component::calendar::Date::Single(d) => *d,
                        gpui_component::calendar::Date::Range(d, _) => *d,
                    };
                    if let Some(id) = this.editing
                        && this.store.item(id).is_some_and(|i| i.due != due)
                    {
                        this.edit_item(id, cx, |i| {
                            i.due = due;
                            if due.is_none() {
                                i.due_time = None;
                            }
                        });
                    }
                },
            ),
        ];
        subscriptions.push(cx.observe_window_appearance(window, |_, window, cx| {
            Theme::sync(window, cx);
        }));

        // Stop the Notarize sidecar when the app quits.
        subscriptions.push(cx.on_app_quit(|this, _| {
            this.notarize_quit();
            async {}
        }));
        let notarize = crate::notarize_ui::NotarizeUi::new(window, cx);
        let teams = crate::team_ui::TeamUi::new(window, cx);
        let habits = crate::habits_ui::HabitsUi::new(window, cx);

        let settings = cx.global::<Settings>().clone();
        let mut this = Self {
            store,
            view: View::Filter("inbox".into()),
            sidebar_open: true,
            sidebar_overlay: false,
            board_scroll: gpui::ScrollHandle::new(),
            board_thumb_drag: None,
            expanded: HashSet::new(),
            detail_item: None,
            detail_tab: DetailTab::Subtasks,
            inspector_open: false,
            scheduled_focus_start: None,
            scheduled_backlog_open: true,
            show_completed: false,
            menu: None,
            modal: None,
            toast: None,
            resizing_sidebar: false,
            backups: vec![],
            external_backups: vec![],
            import_preview: None,
            selection: vec![],
            selection_anchor: None,
            visible_order: vec![],
            productivity_range: 7,
            anchors: Default::default(),
            notarize,
            update: Default::default(),
            teams,
            habits,
            toast_counter: 0,
            title_input,
            description_input,
            quick_input,
            quick_description,
            quick_draft: QuickDraft::default(),
            find_input,
            name_input,
            due_picker,
            editing: None,
            focus_handle: cx.focus_handle(),
            _subscriptions: subscriptions,
        };
        this.view = this.home_view(&settings);
        if let Ok(state) = std::env::var("METIS_START_STATE") {
            match state.as_str() {
                "overview" => this.inspector_open = true,
                "productivity" => this.modal = Some(Modal::Productivity),
                "feedback" => {
                    this.set_toast(
                        "Scheduled 2 tasks for Tomorrow",
                        Some(UndoAction::Uncheck(vec![])),
                        false,
                    );
                }
                rest if rest.starts_with("detail:") => {
                    let parts: Vec<&str> = rest.split(':').collect();
                    if let Some(id) = parts.get(1).and_then(|s| s.parse::<Id>().ok()) {
                        this.detail_item = Some(id);
                        this.begin_edit(id, window, cx);
                    }
                    if let Some(tab) = parts.get(2) {
                        this.detail_tab = match *tab {
                            "thread" => DetailTab::Thread,
                            "attachments" => DetailTab::Attachments,
                            "proof" => DetailTab::Proof,
                            _ => DetailTab::Subtasks,
                        };
                    }
                }
                _ => {}
            }
        }
        this.run_automatic_backup(cx);
        this.refresh_backup_list(cx);
        this.start_reminder_loop(cx);
        this.teams_start(cx);
        // Starts nothing while Notarize is off.
        this.notarize_sync(cx);
        this
    }

    fn home_view(&self, settings: &Settings) -> View {
        if let Some(id) = settings
            .home_view
            .strip_prefix("project:")
            .and_then(|s| s.parse().ok())
            && self.store.project(id).is_some()
        {
            return View::Project(id);
        }
        View::Filter(settings.home_view.clone())
    }

    // ----- settings ---------------------------------------------------------

    /// Mutate settings, persist them and re-derive the theme.
    pub fn update_settings(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut Settings),
    ) {
        let mut settings = cx.global::<Settings>().clone();
        f(&mut settings);
        settings.save();
        cx.set_global(settings);
        Theme::sync(window, cx);
        cx.notify();
    }

    // ----- navigation -------------------------------------------------------

    /// Below this width the sidebar stops sharing the row with the content.
    pub const COMPACT_WIDTH: f32 = 720.;

    pub fn is_compact(window: &Window) -> bool {
        window.viewport_size().width < px(Self::COMPACT_WIDTH)
    }

    /// Whether the sidebar is currently on screen (docked or floating).
    pub fn sidebar_visible(&self, window: &Window) -> bool {
        if Self::is_compact(window) {
            self.sidebar_overlay
        } else {
            self.sidebar_open
        }
    }

    pub fn toggle_sidebar(&mut self, window: &Window, cx: &mut Context<Self>) {
        if Self::is_compact(window) {
            self.sidebar_overlay = !self.sidebar_overlay;
        } else {
            self.sidebar_open = !self.sidebar_open;
        }
        cx.notify();
    }

    pub fn navigate(&mut self, view: View, window: &mut Window, cx: &mut Context<Self>) {
        self.sidebar_overlay = false;
        self.board_scroll.set_offset(point(px(0.), px(0.)));
        self.commit_edit(window, cx);
        self.view = view;
        self.expanded.clear();
        self.editing = None;
        self.menu = None;
        self.selection.clear();
        if !cx.global::<Settings>().always_show_details_sidebar {
            self.detail_item = None;
        }
        cx.notify();
    }

    fn open_nth_project(&mut self, n: usize, window: &mut Window, cx: &mut Context<Self>) {
        let ids: Vec<Id> = self.ordered_projects(cx).iter().map(|p| p.id).collect();
        if let Some(id) = ids.get(n) {
            self.navigate(View::Project(*id), window, cx);
        }
    }

    fn cycle_project(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        let ids: Vec<Id> = self.ordered_projects(cx).iter().map(|p| p.id).collect();
        if ids.is_empty() {
            return;
        }
        let current = match self.view {
            View::Project(id) => ids.iter().position(|p| *p == id),
            _ => None,
        };
        let next = match current {
            Some(ix) => (ix as isize + delta).rem_euclid(ids.len() as isize) as usize,
            None => 0,
        };
        self.navigate(View::Project(ids[next]), window, cx);
    }

    /// Sidebar projects sorted per General → Projects.
    pub fn ordered_projects(&self, cx: &App) -> Vec<crate::store::Project> {
        use crate::settings::{ProjectsSortBy, SortDirection};
        let s = cx.global::<Settings>();
        let mut projects: Vec<_> = self.store.sidebar_projects().into_iter().cloned().collect();
        if s.projects_sort_by == ProjectsSortBy::Alphabetically {
            projects.sort_by_key(|p| p.name.to_lowercase());
            if s.projects_ordered == SortDirection::Descending {
                projects.reverse();
            }
        }
        projects
    }

    /// Project whose List/Board toggle applies to the current view.
    pub fn board_project(&self) -> Option<Id> {
        match &self.view {
            View::Project(id) => Some(*id),
            View::Filter(v) if v == "inbox" => Some(self.store.inbox_id()),
            _ => None,
        }
    }

    pub fn toggle_board(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.board_project() else {
            return;
        };
        let Some(p) = self.store.project(id) else {
            return;
        };
        let next = if p.view_style == ViewStyle::Board {
            ViewStyle::List
        } else {
            ViewStyle::Board
        };
        if let Err(err) = self.store.set_view_style(id, next) {
            self.show_error(err, cx);
        }
        self.expanded.clear();
        cx.notify();
    }

    // ----- selection --------------------------------------------------------

    /// Row click: ctrl/cmd toggles selection, shift extends it, plain click
    /// clears the selection and opens the task.
    pub fn click_item(
        &mut self,
        id: Id,
        modifiers: Modifiers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if modifiers.secondary() {
            if let Some(ix) = self.selection.iter().position(|s| *s == id) {
                self.selection.remove(ix);
            } else {
                self.selection.push(id);
            }
            self.selection_anchor = Some(id);
            cx.notify();
        } else if modifiers.shift {
            let anchor = self
                .selection_anchor
                .or(self.selection.last().copied())
                .unwrap_or(id);
            let a = self.visible_order.iter().position(|x| *x == anchor);
            let b = self.visible_order.iter().position(|x| *x == id);
            if let (Some(a), Some(b)) = (a, b) {
                let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
                for x in &self.visible_order[lo..=hi] {
                    if !self.selection.contains(x) {
                        self.selection.push(*x);
                    }
                }
            } else if !self.selection.contains(&id) {
                self.selection.push(id);
            }
            cx.notify();
        } else {
            self.selection.clear();
            self.selection_anchor = Some(id);
            self.toggle_expanded(id, window, cx);
        }
    }

    pub fn clear_selection(&mut self, cx: &mut Context<Self>) {
        self.selection.clear();
        cx.notify();
    }

    /// Apply `f` to every selected task (in one pass, then refresh).
    pub fn bulk_edit(&mut self, cx: &mut Context<Self>, f: impl Fn(&mut Item)) {
        for id in self.selection.clone() {
            if let Some(mut item) = self.store.item(id).cloned() {
                f(&mut item);
                if let Err(err) = self.store.update_item(&item) {
                    self.show_error(err, cx);
                    break;
                }
            }
        }
        cx.notify();
    }

    pub fn bulk_complete(&mut self, cx: &mut Context<Self>) {
        let ids = std::mem::take(&mut self.selection);
        for id in &ids {
            if let Err(err) = self.store.set_checked(*id, true) {
                self.show_error(err, cx);
                return;
            }
        }
        let with_undo = cx.global::<Settings>().complete_task == CompleteTask::WithUndo;
        self.set_inline_feedback(
            format!(
                "Completed {} task{}",
                ids.len(),
                if ids.len() == 1 { "" } else { "s" }
            ),
            with_undo.then_some(UndoAction::Uncheck(ids)),
            cx,
        );
        cx.notify();
    }

    pub fn bulk_delete(&mut self, cx: &mut Context<Self>) {
        let ids = std::mem::take(&mut self.selection);
        let n = ids.len();
        for id in ids {
            self.delete_item(id, cx);
        }
        self.show_message(format!("Deleted {n} tasks"), cx);
    }

    // ----- drag & drop ------------------------------------------------------

    /// Tasks carried by a drag that starts on `id`: the whole selection if the
    /// task is part of it, otherwise just that task.
    pub fn drag_payload(&self, id: Id) -> DraggedTasks {
        let ids = if self.selection.contains(&id) {
            self.selection.clone()
        } else {
            vec![id]
        };
        let title = self
            .store
            .item(id)
            .map(|i| i.content.clone())
            .unwrap_or_default();
        DraggedTasks {
            ids,
            title: title.into(),
        }
    }

    /// Drop onto a task row / section / board column / project.
    pub fn drop_move(
        &mut self,
        dragged: &DraggedTasks,
        project: Id,
        section: Option<Id>,
        before: Option<Id>,
        cx: &mut Context<Self>,
    ) {
        let mut prev: Vec<(Id, Id, Option<Id>)> = Vec::new();
        for id in &dragged.ids {
            if Some(*id) == before {
                continue;
            }
            if let Some(item) = self.store.item(*id) {
                prev.push((*id, item.project_id, item.section_id));
            }
            if let Err(err) = self.store.move_item(*id, project, section, before) {
                self.show_error(err, cx);
                break;
            }
        }
        if !prev.is_empty() {
            let dest = section
                .and_then(|s| self.store.section(s))
                .map(|s| s.name.clone())
                .or_else(|| self.store.project(project).map(|p| p.name.clone()))
                .unwrap_or_else(|| "project".into());
            let n = prev.len();
            self.set_inline_feedback(
                format!("Moved {n} task{} to {dest}", if n == 1 { "" } else { "s" }),
                Some(UndoAction::RestoreMove(prev)),
                cx,
            );
        }
        self.selection.clear();
        cx.notify();
    }

    /// Drop onto a filter card or a day in Scheduled.
    pub fn drop_on_view(&mut self, dragged: &DraggedTasks, view: &str, cx: &mut Context<Self>) {
        let today = crate::store::today();
        let inbox = self.store.inbox_id();
        let prev_due: Vec<(Id, Option<NaiveDate>, Option<NaiveTime>)> = dragged
            .ids
            .iter()
            .filter_map(|id| self.store.item(*id).map(|i| (*id, i.due, i.due_time)))
            .collect();
        let prev_move: Vec<(Id, Id, Option<Id>)> = dragged
            .ids
            .iter()
            .filter_map(|id| self.store.item(*id).map(|i| (*id, i.project_id, i.section_id)))
            .collect();
        for id in &dragged.ids {
            match view {
                "inbox" => {
                    if let Err(err) = self.store.move_item(*id, inbox, None, None) {
                        self.show_error(err, cx);
                    }
                }
                "today" => self.edit_item(*id, cx, |i| i.due = Some(today)),
                "tomorrow" => {
                    self.edit_item(*id, cx, |i| i.due = Some(today + chrono::Days::new(1)))
                }
                "anytime" => self.edit_item(*id, cx, |i| {
                    i.due = None;
                    i.due_time = None;
                }),
                "pinboard" => self.edit_item(*id, cx, |i| i.pinned = true),
                "completed" => {
                    let _ = self.store.set_checked(*id, true);
                }
                _ => {}
            }
        }
        let n = dragged.ids.len();
        let plural = if n == 1 { "" } else { "s" };
        match view {
            "inbox" => self.set_inline_feedback(
                format!("Moved {n} task{plural} to Inbox"),
                Some(UndoAction::RestoreMove(prev_move)),
                cx,
            ),
            "today" => self.set_inline_feedback(
                format!("Scheduled {n} task{plural} for Today"),
                Some(UndoAction::RestoreDue(prev_due)),
                cx,
            ),
            "tomorrow" => self.set_inline_feedback(
                format!("Scheduled {n} task{plural} for Tomorrow"),
                Some(UndoAction::RestoreDue(prev_due)),
                cx,
            ),
            "anytime" => self.set_inline_feedback(
                format!("Moved {n} task{plural} to Anytime"),
                Some(UndoAction::RestoreDue(prev_due)),
                cx,
            ),
            "completed" => self.set_inline_feedback(
                format!("Completed {n} task{plural}"),
                Some(UndoAction::Uncheck(dragged.ids.clone())),
                cx,
            ),
            _ => {}
        }
        self.selection.clear();
        cx.notify();
    }

    pub fn drop_on_date(
        &mut self,
        dragged: &DraggedTasks,
        date: NaiveDate,
        cx: &mut Context<Self>,
    ) {
        let prev_due: Vec<(Id, Option<NaiveDate>, Option<NaiveTime>)> = dragged
            .ids
            .iter()
            .filter_map(|id| self.store.item(*id).map(|i| (*id, i.due, i.due_time)))
            .collect();
        for id in &dragged.ids {
            self.edit_item(*id, cx, |i| i.due = Some(date));
        }
        let n = dragged.ids.len();
        let label = crate::content::friendly_date(date);
        self.set_inline_feedback(
            format!("Scheduled {n} task{} for {label}", if n == 1 { "" } else { "s" }),
            Some(UndoAction::RestoreDue(prev_due)),
            cx,
        );
        self.selection.clear();
        cx.notify();
    }

    // ----- task editing -----------------------------------------------------

    pub fn toggle_expanded(&mut self, id: Id, window: &mut Window, cx: &mut Context<Self>) {
        let settings = cx.global::<Settings>().clone();
        // Team tasks open in the details panel, where their thread is.
        let team_task = self.team_task_of(id).is_some();
        if settings.open_task_sidebar || settings.always_show_details_sidebar || team_task {
            self.commit_edit(window, cx);
            self.detail_item =
                if self.detail_item == Some(id) && !settings.always_show_details_sidebar {
                    None
                } else {
                    Some(id)
                };
            if self.detail_item.is_some() {
                self.begin_edit(id, window, cx);
            } else {
                self.editing = None;
            }
            cx.notify();
            return;
        }
        if self.expanded.contains(&id) {
            self.commit_edit(window, cx);
            self.expanded.remove(&id);
            self.editing = None;
        } else {
            self.commit_edit(window, cx);
            if settings.attention_at_one {
                // "Single Task Focus Mode": only one card open at a time.
                self.expanded.clear();
            }
            self.expanded.insert(id);
            self.begin_edit(id, window, cx);
        }
        cx.notify();
    }

    pub fn begin_edit(&mut self, id: Id, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = self.store.item(id).cloned() else {
            return;
        };
        self.editing = Some(id);
        self.title_input
            .update(cx, |i, cx| i.set_value(item.content.clone(), window, cx));
        self.description_input.update(cx, |i, cx| {
            i.set_value(item.description.clone(), window, cx)
        });
        self.due_picker.update(cx, |p, cx| {
            p.set_date(gpui_component::calendar::Date::Single(item.due), window, cx)
        });
        self.title_input.update(cx, |i, cx| i.focus(window, cx));
    }

    /// Save title/description of the task being edited.
    pub fn commit_edit(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.editing else { return };
        let Some(mut item) = self.store.item(id).cloned() else {
            self.editing = None;
            return;
        };
        let title = self.title_input.read(cx).value().trim().to_string();
        let description = self.description_input.read(cx).value().to_string();
        if (!title.is_empty() && title != item.content) || description != item.description {
            if !title.is_empty() {
                item.content = title;
            }
            item.description = description;
            self.save_item(&item, cx);
        }
    }

    pub fn collapse_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.commit_edit(window, cx);
        self.expanded.clear();
        self.editing = None;
        window.focus(&self.focus_handle);
        cx.notify();
    }

    pub fn save_item(&mut self, item: &Item, cx: &mut Context<Self>) {
        if let Err(err) = self.store.update_item(item) {
            self.show_error(err, cx);
        }
        cx.notify();
    }

    pub fn edit_item(&mut self, id: Id, cx: &mut Context<Self>, f: impl FnOnce(&mut Item)) {
        if let Some(mut item) = self.store.item(id).cloned() {
            f(&mut item);
            self.save_item(&item, cx);
        }
    }

    pub fn set_time(&mut self, id: Id, time: Option<NaiveTime>, cx: &mut Context<Self>) {
        self.edit_item(id, cx, |i| {
            i.due_time = time;
            if time.is_some() && i.due.is_none() {
                i.due = Some(crate::store::today());
            }
        });
    }

    pub fn toggle_checked(&mut self, id: Id, cx: &mut Context<Self>) {
        let Some(item) = self.store.item(id) else {
            return;
        };
        let now_checked = !item.checked;
        let content = item.content.clone();
        if let Err(err) = self.store.set_checked(id, now_checked) {
            self.show_error(err, cx);
            return;
        }
        if now_checked {
            self.expanded.remove(&id);
            let with_undo = cx.global::<Settings>().complete_task == CompleteTask::WithUndo;
            self.set_inline_feedback(
                format!("Completed “{content}”"),
                with_undo.then_some(UndoAction::Uncheck(vec![id])),
                cx,
            );
        }
        cx.notify();
    }

    pub fn delete_item(&mut self, id: Id, cx: &mut Context<Self>) {
        self.expanded.remove(&id);
        self.selection.retain(|s| *s != id);
        if self.detail_item == Some(id) {
            self.detail_item = None;
        }
        if self.editing == Some(id) {
            self.editing = None;
        }
        if let Err(err) = self.store.delete_item(id) {
            self.show_error(err, cx);
        }
        cx.notify();
    }

    fn schedule_toast_dismiss(&mut self, cx: &mut Context<Self>) {
        self.schedule_toast_dismiss_after(Duration::from_secs(4), cx);
    }

    fn schedule_toast_dismiss_after(&mut self, after: Duration, cx: &mut Context<Self>) {
        let Some(id) = self.toast.as_ref().map(|t| t.id) else {
            return;
        };
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(after).await;
            let _ = this.update(cx, |this, cx| {
                if this.toast.as_ref().is_some_and(|t| t.id == id) {
                    this.toast = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn set_toast(&mut self, message: impl Into<SharedString>, undo: Option<UndoAction>, floating: bool) {
        self.toast_counter += 1;
        self.toast = Some(Toast {
            message: message.into(),
            undo,
            floating,
            id: self.toast_counter,
        });
    }

    /// Calm inline feedback in the 26px status bar (with optional Undo).
    pub fn set_inline_feedback(
        &mut self,
        message: impl Into<SharedString>,
        undo: Option<UndoAction>,
        cx: &mut Context<Self>,
    ) {
        let secs = if undo.is_some() { 7 } else { 4 };
        self.set_toast(message, undo, false);
        self.schedule_toast_dismiss_after(Duration::from_secs(secs), cx);
    }

    pub fn perform_undo(&mut self, cx: &mut Context<Self>) {
        let Some(action) = self.toast.take().and_then(|t| t.undo) else {
            return;
        };
        match action {
            UndoAction::Uncheck(ids) => {
                for id in ids {
                    let _ = self.store.set_checked(id, false);
                }
            }
            UndoAction::RestoreDue(entries) => {
                for (id, due, due_time) in entries {
                    self.edit_item(id, cx, |i| {
                        i.due = due;
                        i.due_time = due_time;
                    });
                }
            }
            UndoAction::RestoreMove(entries) => {
                for (id, project, section) in entries {
                    let _ = self.store.move_item(id, project, section, None);
                }
            }
        }
        cx.notify();
    }

    pub fn show_error(&mut self, err: anyhow::Error, cx: &mut Context<Self>) {
        log::error!("{err:#}");
        self.set_toast(format!("Error: {err:#}"), None, true);
        self.schedule_toast_dismiss_after(Duration::from_secs(8), cx);
    }

    pub fn show_message(&mut self, message: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.set_toast(message, None, false);
        self.schedule_toast_dismiss(cx);
        cx.notify();
    }

    // ----- reminders --------------------------------------------------------

    fn start_reminder_loop(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                if this
                    .update(cx, |this, cx| this.check_reminders(cx))
                    .is_err()
                {
                    break;
                }
                cx.background_executor()
                    .timer(Duration::from_secs(20))
                    .await;
            }
        })
        .detach();
    }

    /// Fire due reminders as desktop notifications and in-app toasts.
    pub fn check_reminders(&mut self, cx: &mut Context<Self>) {
        self.habits_auto_seal(cx);
        let settings = cx.global::<Settings>();
        let offset = settings.automatic_reminders_enabled.then(|| {
            AUTO_REMINDER_CHOICES[settings
                .automatic_reminders
                .min(AUTO_REMINDER_CHOICES.len() - 1)]
            .1
        });
        let due = match self.store.due_reminders(crate::store::now(), offset) {
            Ok(due) => due,
            Err(err) => return log::error!("reminder check failed: {err:#}"),
        };
        for reminder in due {
            let Some(item) = self.store.item(reminder.item_id()).cloned() else {
                continue;
            };
            let body = match (&reminder, item.due_datetime()) {
                (DueReminder::Automatic { .. }, Some(dt)) => {
                    format!("Due at {}", dt.format("%H:%M"))
                }
                (_, Some(dt)) => format!(
                    "Due {} {}",
                    crate::content::friendly_date(dt.date()),
                    dt.format("%H:%M")
                ),
                (_, None) => "Reminder".to_string(),
            };
            if let Err(err) = notify_rust::Notification::new()
                .appname("Metis")
                .summary(&item.content)
                .body(&body)
                .show()
            {
                log::warn!("desktop notification failed: {err}");
            }
            self.set_toast(format!("⏰ {} — {body}", item.content), None, true);
            self.schedule_toast_dismiss_after(Duration::from_secs(15), cx);
            cx.notify();
            if let Err(err) = self.store.mark_fired(&reminder) {
                log::error!("{err:#}");
            }
        }
    }

    // ----- menus ------------------------------------------------------------

    pub fn open_menu(
        &mut self,
        position: Point<Pixels>,
        items: Vec<MenuItem>,
        cx: &mut Context<Self>,
    ) {
        self.menu = Some(Menu {
            position,
            anchor: gpui::Corner::TopLeft,
            items,
            min_width: px(200.),
        });
        cx.notify();
    }

    /// Invisible element that records where its parent was laid out, so a
    /// menu can open right under it (see [`Workspace::open_menu_below`]).
    pub fn track_anchor(&self, key: impl Into<SharedString>) -> impl IntoElement {
        track_anchor_in(&self.anchors, key)
    }

    /// Open a menu under the element tracked as `key`: left-aligned, or
    /// right-aligned for elements in a right-hand column. Falls back to the
    /// mouse position if the element hasn't been laid out yet.
    pub fn open_menu_below(
        &mut self,
        key: &str,
        align_right: bool,
        items: Vec<MenuItem>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let bounds = self.anchors.borrow().get(key).copied();
        let (position, anchor) = match bounds {
            Some(b) if align_right => (
                point(b.right(), b.bottom() + px(4.)),
                gpui::Corner::TopRight,
            ),
            Some(b) => (point(b.left(), b.bottom() + px(4.)), gpui::Corner::TopLeft),
            None => (click_point(window), gpui::Corner::TopLeft),
        };
        self.menu = Some(Menu {
            position,
            anchor,
            items,
            min_width: bounds
                .map(|b| b.size.width.max(px(200.)))
                .unwrap_or(px(200.)),
        });
        cx.notify();
    }

    // ----- modals -----------------------------------------------------------

    pub fn open_modal(&mut self, modal: Modal, window: &mut Window, cx: &mut Context<Self>) {
        self.commit_edit(window, cx);
        self.menu = None;
        let focus = match &modal {
            Modal::QuickAdd { .. } => Some(self.quick_input.clone()),
            Modal::QuickFind => Some(self.find_input.clone()),
            Modal::NewProject { .. } | Modal::NewSection { .. } => Some(self.name_input.clone()),
            Modal::Description(_) => Some(self.description_input.clone()),
            _ => None,
        };
        if matches!(modal, Modal::QuickAdd { .. })
            && !matches!(self.modal, Some(Modal::QuickAdd { .. }))
        {
            self.quick_draft = QuickDraft::default();
            self.quick_description
                .update(cx, |i, cx| i.set_value("", window, cx));
        }
        if matches!(modal, Modal::ConfirmImport(_)) {
            self.import_preview = None;
        }
        if matches!(modal, Modal::Preferences(PrefPage::Backups)) {
            self.refresh_backup_list(cx);
        }
        if matches!(modal, Modal::Preferences(PrefPage::Midnight))
            && !matches!(self.modal, Some(Modal::Preferences(PrefPage::Midnight)))
        {
            self.notarize_load_inputs(window, cx);
            self.notarize_refresh_status(cx);
        }
        if !matches!(modal, Modal::RecoveryPhrase) {
            self.notarize.phrase = None;
        }
        let refocus = !matches!(
            (&self.modal, &modal),
            (Some(Modal::NewProject { .. }), Modal::NewProject { .. })
        );
        // The description editor keeps its text; the other inputs start empty.
        let keep_text = matches!(modal, Modal::Description(_));
        self.modal = Some(modal);
        match focus {
            Some(input) if refocus => input.update(cx, |i, cx| {
                if !keep_text {
                    i.set_value("", window, cx);
                }
                i.focus(window, cx);
            }),
            Some(_) => {}
            None => window.focus(&self.focus_handle),
        }
        cx.notify();
    }

    pub fn close_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.modal, Some(Modal::Description(_))) {
            self.commit_edit(window, cx);
        }
        self.modal = None;
        self.import_preview = None;
        self.notarize.phrase = None;
        window.focus(&self.focus_handle);
        cx.notify();
    }

    /// Project/section that a new task should go to from the current view.
    pub fn current_target(&self) -> (Id, Option<Id>) {
        match &self.view {
            View::Project(id) => (*id, None),
            _ => (self.store.inbox_id(), None),
        }
    }

    fn dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.menu.take().is_some() {
            cx.notify();
        } else if let Some(Modal::Preferences(page)) = self.modal
            && page != PrefPage::Main
        {
            self.modal = Some(Modal::Preferences(page.parent()));
            cx.notify();
        } else if matches!(
            self.modal,
            Some(Modal::RecoveryPhrase | Modal::RestorePhrase)
        ) {
            self.notarize.phrase = None;
            self.modal = Some(Modal::Preferences(PrefPage::Midnight));
            cx.notify();
        } else if self.modal.is_some() {
            self.close_modal(window, cx);
        } else if !self.selection.is_empty() {
            self.clear_selection(cx);
        } else if !self.expanded.is_empty() {
            self.collapse_all(window, cx);
        } else if self.detail_item.is_some() && !cx.global::<Settings>().always_show_details_sidebar
        {
            self.close_details(window, cx);
        }
    }

    // ----- backups, restore, import ----------------------------------------

    pub fn backup_dir(cx: &App) -> PathBuf {
        cx.global::<Settings>()
            .backup_folder
            .clone()
            .map(PathBuf::from)
            .unwrap_or_else(|| Store::data_dir().join("backups"))
    }

    pub fn create_backup(&mut self, cx: &mut Context<Self>) {
        let dir = Self::backup_dir(cx);
        match self.store.backup_to(&dir) {
            Ok(path) => {
                self.prune_backups(cx);
                self.refresh_backup_list(cx);
                self.show_message(format!("Backup saved to {}", path.display()), cx);
            }
            Err(err) => self.show_error(err, cx),
        }
    }

    /// Restore after confirmation. A safety backup of the current data is
    /// written first so a restore can itself be undone.
    /// Restore after confirmation: a Metis backup, or another app's backup /
    /// database (which then replaces all data). Refuses if the safety backup
    /// of the current data can't be written.
    pub fn restore_backup(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.close_modal(window, cx);
        let safety = match self.store.backup_to(&Self::backup_dir(cx)) {
            Ok(p) => p,
            Err(err) => {
                return self.show_error(
                    err.context("could not back up the current data; nothing was restored"),
                    cx,
                );
            }
        };
        let file_name = |p: &std::path::Path| {
            p.file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default()
        };
        let result = match crate::import::detect_file(&path) {
            crate::import::FileKind::External => crate::import::read_external_file(&path)
                .and_then(|data| crate::import::restore_from_external(&mut self.store, &data))
                .map(|report| format!(" ({report})")),
            _ => self.store.restore_from_file(&path).map(|()| String::new()),
        };
        self.expanded.clear();
        self.selection.clear();
        self.detail_item = None;
        self.editing = None;
        self.refresh_backup_list(cx);
        match result {
            Ok(details) => {
                self.view = self.home_view(cx.global::<Settings>());
                self.set_toast(
                    format!(
                        "Restored {}{details} — previous data saved as {}",
                        file_name(&path),
                        file_name(&safety)
                    ),
                    None,
                    true,
                );
                self.schedule_toast_dismiss_after(Duration::from_secs(10), cx);
                cx.notify();
            }
            Err(err) => self.show_error(err.context("restore failed; nothing was changed"), cx),
        }
    }

    pub fn import_external(
        &mut self,
        path: PathBuf,
        on_existing: crate::import::OnExisting,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.import_preview = None;
        self.close_modal(window, cx);
        // Back up first so an import can be undone by restoring.
        let safety = match self.store.backup_to(&Self::backup_dir(cx)) {
            Ok(path) => path,
            Err(err) => {
                return self.show_error(
                    err.context("could not back up before importing; nothing was changed"),
                    cx,
                );
            }
        };
        self.refresh_backup_list(cx);
        let result = crate::import::read_external_file(&path)
            .and_then(|data| crate::import::apply(&mut self.store, &data, on_existing));
        match result {
            Ok(report) => {
                let name = safety
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_default();
                self.set_toast(
                    format!("Imported: {report} — previous data saved as {name}"),
                    None,
                    true,
                );
                self.schedule_toast_dismiss_after(Duration::from_secs(10), cx);
                cx.notify();
            }
            Err(err) => self.show_error(err.context("Import failed; nothing was changed"), cx),
        }
    }

    /// Ask the OS for a file, then open `confirm(path)`.
    pub fn pick_file(
        &mut self,
        prompt: &'static str,
        confirm: fn(PathBuf) -> Modal,
        cx: &mut Context<Self>,
    ) {
        let receiver = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(prompt.into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = receiver.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                this.modal = Some(confirm(path));
                cx.notify();
            });
        })
        .detach();
    }

    fn run_automatic_backup(&mut self, cx: &mut Context<Self>) {
        let settings = cx.global::<Settings>().clone();
        let today = crate::store::today().format("%Y-%m-%d").to_string();
        if !settings.backup_automatic
            || settings.backup_last_date.as_deref() == Some(today.as_str())
        {
            return;
        }
        if self.store.backup_to(&Self::backup_dir(cx)).is_ok() {
            let mut settings = settings;
            settings.backup_last_date = Some(today);
            settings.save();
            cx.set_global(settings);
            self.prune_backups(cx);
        }
    }

    fn prune_backups(&mut self, cx: &mut Context<Self>) {
        let max = cx.global::<Settings>().backup_max_count as usize;
        if max == 0 {
            return;
        }
        let mut files = Self::list_backups(&Self::backup_dir(cx));
        files.sort_by_key(|p| Self::backup_age_key(p));
        while files.len() > max {
            let _ = std::fs::remove_file(files.remove(0));
        }
    }

    /// Oldest-first ordering for backups: modification time, then name.
    fn backup_age_key(path: &std::path::Path) -> (std::time::SystemTime, String) {
        let modified = std::fs::metadata(path)
            .and_then(|m| m.modified())
            .unwrap_or(std::time::UNIX_EPOCH);
        (
            modified,
            path.file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default(),
        )
    }

    fn list_backups(dir: &std::path::Path) -> Vec<PathBuf> {
        std::fs::read_dir(dir)
            .map(|rd| {
                rd.filter_map(|e| e.ok().map(|e| e.path()))
                    .filter(|p| {
                        p.file_name()
                            .and_then(|n| n.to_str())
                            .is_some_and(|n| n.starts_with("metis-backup-") && n.ends_with(".json"))
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn refresh_backup_list(&mut self, cx: &mut Context<Self>) {
        let mut files = Self::list_backups(&Self::backup_dir(cx));
        files.sort_by_key(|p| std::cmp::Reverse(Self::backup_age_key(p)));
        let names: Vec<String> = files
            .iter()
            .filter_map(|p| p.file_name().and_then(|n| n.to_str()).map(String::from))
            .collect();
        self.backups = names;
        self.external_backups = crate::import::find_external_backups();
    }

    /// A file dropped from the file manager: another app's → import, Metis → restore.
    fn open_dropped_file(
        &mut self,
        paths: &gpui::ExternalPaths,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(path) = paths.paths().first().cloned() else {
            return;
        };
        self.commit_edit(window, cx);
        let invite = std::fs::read(&path)
            .ok()
            .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
            .is_some_and(|v| v.get("format").and_then(|f| f.as_str()) == Some("metis.team-invite.v1"));
        if invite {
            self.modal = Some(Modal::TeamJoin(path));
            cx.notify();
            return;
        }
        match crate::import::detect_file(&path) {
            crate::import::FileKind::External => self.modal = Some(Modal::ConfirmImport(path)),
            crate::import::FileKind::MetisBackup => self.modal = Some(Modal::ConfirmRestore(path)),
            crate::import::FileKind::Unknown => {
                self.show_message(
                    format!(
                        "{} is not a supported backup",
                        path.file_name()
                            .map(|n| n.to_string_lossy().to_string())
                            .unwrap_or_default()
                    ),
                    cx,
                );
            }
        }
        cx.notify();
    }

    /// "Run on Startup": maintain an XDG autostart entry.
    pub fn apply_autostart(enabled: bool) -> anyhow::Result<()> {
        let Some(dir) = dirs::config_dir().map(|d| d.join("autostart")) else {
            return Ok(());
        };
        let path = dir.join("metis.desktop");
        if enabled {
            std::fs::create_dir_all(&dir)?;
            let exe = std::env::current_exe()?;
            std::fs::write(
                &path,
                format!(
                    "[Desktop Entry]\nType=Application\nName=Metis\nExec={}\nX-GNOME-Autostart-enabled=true\n",
                    exe.display()
                ),
            )?;
        } else if path.exists() {
            std::fs::remove_file(path)?;
        }
        Ok(())
    }

    // ----- rendering helpers ------------------------------------------------

    fn render_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let menu = self.menu.as_ref()?;
        let t = theme(cx).clone();
        let mut entries: Vec<AnyElement> = Vec::new();
        for (ix, item) in menu.items.iter().enumerate() {
            match item {
                MenuItem::Header(text) => entries.push(
                    div()
                        .px(px(10.))
                        .pt(px(6.))
                        .pb(px(2.))
                        .text_xs()
                        .font_weight(FontWeight::BOLD)
                        .text_color(t.text_muted)
                        .child(text.clone())
                        .into_any_element(),
                ),
                MenuItem::Separator => entries.push(
                    div()
                        .my(px(4.))
                        .h(px(1.))
                        .bg(t.border_variant)
                        .into_any_element(),
                ),
                MenuItem::Entry {
                    label,
                    icon: icon_name,
                    icon_color,
                    checked,
                    shortcut,
                    danger,
                    disabled,
                    handler,
                } => {
                    let handler = handler.clone();
                    let color = if *danger { t.danger } else { t.text };
                    let enabled = disabled.is_none();
                    let label = match disabled {
                        None => div().flex_1().child(label.clone()),
                        Some(reason) => {
                            div().flex_1().flex().flex_col().child(label.clone()).child(
                                div()
                                    .text_xs()
                                    .text_color(t.text_muted)
                                    .child(reason.clone()),
                            )
                        }
                    };
                    entries.push(
                        div()
                            .id(("menu-item", ix))
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .min_h(px(30.))
                            .py(px(4.))
                            .px(px(10.))
                            .rounded(px(6.))
                            .text_sm()
                            .text_color(color)
                            .when(enabled, |d| {
                                d.cursor_pointer().hover(|s| s.bg(t.element_hover))
                            })
                            .when(!enabled, |d| d.opacity(0.55))
                            .when_some(*checked, |d, on| {
                                d.child(
                                    div()
                                        .size(px(16.))
                                        .flex_shrink_0()
                                        .when(on, |d| d.child(icon("check", px(16.), t.accent))),
                                )
                            })
                            .when_some(*icon_name, |d, name| {
                                d.child(icon(name, px(16.), icon_color.unwrap_or(t.text_muted)))
                            })
                            .child(label)
                            .when_some(*shortcut, |d, keys| {
                                d.child(div().text_xs().text_color(t.text_muted).child(keys))
                            })
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if !enabled {
                                    return;
                                }
                                this.menu = None;
                                handler(this, window, cx);
                                cx.notify();
                            }))
                            .into_any_element(),
                    );
                }
            }
        }
        Some(
            deferred(
                anchored()
                    .anchor(menu.anchor)
                    .position(menu.position)
                    .snap_to_window_with_margin(px(8.))
                    .child(
                        div()
                            .id("menu")
                            .occlude()
                            .min_w(menu.min_width)
                            .max_h(px(420.))
                            .overflow_y_scroll()
                            .p(px(4.))
                            .rounded(px(8.))
                            .border_1()
                            .border_color(t.border)
                            .bg(t.elevated)
                            .shadow_lg()
                            .font_family(UI_FONT)
                            .children(entries),
                    ),
            )
            .with_priority(2)
            .into_any_element(),
        )
    }

    fn render_toast(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let toast = self.toast.as_ref()?;
        let show_status_bar = cx.global::<Settings>().show_status_bar;
        // Routine confirmations live calmly inside the status bar when visible.
        if !toast.floating && show_status_bar {
            return None;
        }
        let t = theme(cx).clone();
        let has_undo = toast.undo.is_some();
        Some(
            div()
                .absolute()
                .bottom(px(48.))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(
                    div()
                        .id("toast")
                        .occlude()
                        .flex()
                        .items_center()
                        .gap(px(12.))
                        .max_w(px(720.))
                        .px(px(14.))
                        .py(px(8.))
                        .rounded(px(8.))
                        .bg(t.elevated)
                        .border_1()
                        .border_color(t.border)
                        .shadow_lg()
                        .text_sm()
                        .text_color(t.text)
                        .child(div().flex_1().min_w_0().child(toast.message.clone()))
                        .when(has_undo, |d| {
                            d.child(
                                div()
                                    .id("toast-undo")
                                    .px(px(8.))
                                    .py(px(2.))
                                    .rounded(px(4.))
                                    .cursor_pointer()
                                    .text_color(t.accent)
                                    .font_weight(FontWeight::BOLD)
                                    .hover(|s| s.bg(t.element_hover))
                                    .child("Undo")
                                    .on_click(cx.listener(|this, _, _, cx| this.perform_undo(cx))),
                            )
                        }),
                )
                .into_any_element(),
        )
    }

    /// Floating bar shown while tasks are multi-selected (Zed-style).
    fn render_selection_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.selection.is_empty() {
            return None;
        }
        let t = theme(cx).clone();
        let n = self.selection.len();
        let button = |id: &'static str, icon_name: &'static str, label: &'static str| {
            div()
                .id(id)
                .flex()
                .items_center()
                .gap(px(6.))
                .h(px(28.))
                .px(px(8.))
                .rounded(px(6.))
                .cursor_pointer()
                .text_sm()
                .hover(|s| s.bg(t.element_hover))
                .child(icon(icon_name, px(14.), t.text_muted))
                .child(label)
        };
        Some(
            div()
                .absolute()
                .bottom(px(44.))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(
                    div()
                        .id("selection-bar")
                        .occlude()
                        .flex()
                        .items_center()
                        .gap(px(2.))
                        .p(px(4.))
                        .rounded(px(10.))
                        .bg(t.elevated)
                        .border_1()
                        .border_color(t.border)
                        .shadow_lg()
                        .text_color(t.text)
                        .child(
                            div()
                                .px(px(10.))
                                .text_sm()
                                .font_weight(FontWeight::BOLD)
                                .child(format!("{n} selected")),
                        )
                        .child(div().w(px(1.)).h(px(18.)).bg(t.border_variant))
                        .child(
                            button("bulk-complete", "circle-check", "Complete")
                                .on_click(cx.listener(|this, _, _, cx| this.bulk_complete(cx))),
                        )
                        .child(
                            button("bulk-date", "calendar-days", "Date").on_click(cx.listener(
                                |this, _, window, cx| {
                                    let pos = click_point(window);
                                    let items = crate::content::bulk_date_menu();
                                    this.open_menu(pos, items, cx)
                                },
                            )),
                        )
                        .child(
                            button("bulk-prio", "flag", "Priority").on_click(cx.listener(
                                |this, _, window, cx| {
                                    let pos = click_point(window);
                                    let items = crate::content::bulk_priority_menu(theme(cx));
                                    this.open_menu(pos, items, cx)
                                },
                            )),
                        )
                        .child(button("bulk-labels", "tag", "Labels").on_click(cx.listener(
                            |this, _, window, cx| {
                                let pos = click_point(window);
                                let items = this.bulk_label_menu();
                                this.open_menu(pos, items, cx)
                            },
                        )))
                        .child(button("bulk-move", "folder", "Move").on_click(cx.listener(
                            |this, _, window, cx| {
                                let pos = click_point(window);
                                let items = this.bulk_move_menu();
                                this.open_menu(pos, items, cx)
                            },
                        )))
                        .child(
                            button("bulk-delete", "trash-2", "Delete")
                                .text_color(t.danger)
                                .on_click(cx.listener(|this, _, _, cx| this.bulk_delete(cx))),
                        )
                        .child(div().w(px(1.)).h(px(18.)).bg(t.border_variant))
                        .child(
                            ui::icon_button("bulk-clear", "x", cx)
                                .on_click(cx.listener(|this, _, _, cx| this.clear_selection(cx))),
                        ),
                )
                .into_any_element(),
        )
    }
}

pub const UI_FONT: &str = "IBM Plex Sans";

const RESIZE_INSET: Pixels = px(6.);

fn resize_edge(pos: Point<Pixels>, size: Size<Pixels>) -> Option<ResizeEdge> {
    let inset = RESIZE_INSET * 2.;
    let left = pos.x < inset;
    let right = pos.x > size.width - inset;
    let top = pos.y < inset;
    let bottom = pos.y > size.height - inset;
    Some(match (top, bottom, left, right) {
        (true, _, true, _) => ResizeEdge::TopLeft,
        (true, _, _, true) => ResizeEdge::TopRight,
        (_, true, true, _) => ResizeEdge::BottomLeft,
        (_, true, _, true) => ResizeEdge::BottomRight,
        (true, ..) => ResizeEdge::Top,
        (_, true, ..) => ResizeEdge::Bottom,
        (_, _, true, _) => ResizeEdge::Left,
        (_, _, _, true) => ResizeEdge::Right,
        _ => return None,
    })
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if std::mem::take(&mut self.notarize.reload_inputs) {
            self.notarize_load_inputs(window, cx);
        }
        let t = theme(cx).clone();
        let settings = cx.global::<Settings>().clone();
        let decorations = window.window_decorations();
        let client_side = matches!(decorations, Decorations::Client { .. });

        // Two-state inspector: when pinned/open with no task selected, render
        // the Project & Trust Overview instead of forcing a task selection.
        // Drop selections that no longer exist (deleted / moved out of view).
        self.selection.retain(|id| self.store.item(*id).is_some());
        self.visible_order.clear();

        let compact = Self::is_compact(window);
        let pinned_inspector =
            settings.always_show_details_sidebar || (self.inspector_open && !compact);
        let main = div()
            .flex()
            .flex_1()
            .min_h_0()
            .when(self.sidebar_open && !compact, |d| {
                d.child(self.render_sidebar(window, cx)).child(
                    // Drag handle to resize the sidebar (Zed dock resize).
                    div()
                        .id("sidebar-resize")
                        .w(px(5.))
                        .ml(px(-3.))
                        .h_full()
                        .flex_shrink_0()
                        .cursor_col_resize()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                this.resizing_sidebar = true;
                                cx.stop_propagation();
                            }),
                        ),
                )
            })
            .child(self.render_content(window, cx))
            // Pinned right inspector (Project & Trust Overview or Task Details).
            .when(self.detail_panel_visible(cx) && pinned_inspector, |d| {
                d.child(self.render_detail_panel(window, cx))
            });
        // Otherwise the panel slides over the dimmed content.
        let details_overlay = (self.detail_panel_visible(cx) && !pinned_inspector).then(|| {
                let panel = self.render_detail_panel(window, cx);
                div()
                    .absolute()
                    .top(if crate::title_bar::visible(&settings) {
                        crate::title_bar::TITLE_BAR_HEIGHT
                    } else {
                        px(0.)
                    })
                    .left_0()
                    .right_0()
                    .bottom(px(if settings.show_status_bar { 26. } else { 0. }))
                    .child(
                        div()
                            .id("details-backdrop")
                            .absolute()
                            .inset_0()
                            .bg(t.overlay.opacity(0.5))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, window, cx| {
                                    if this.menu.take().is_some() {
                                        cx.notify();
                                    } else {
                                        this.close_details(window, cx);
                                    }
                                }),
                            ),
                    )
                    .child(div().absolute().top_0().right_0().bottom_0().child(panel))
            });

        // Narrow window: the sidebar slides over the dimmed content.
        let sidebar_overlay = (compact && self.sidebar_overlay).then(|| {
            let sidebar = self.render_sidebar(window, cx).into_any_element();
            div()
                .absolute()
                .top(if crate::title_bar::visible(&settings) {
                    crate::title_bar::TITLE_BAR_HEIGHT
                } else {
                    px(0.)
                })
                .left_0()
                .right_0()
                .bottom(px(if settings.show_status_bar { 26. } else { 0. }))
                .child(
                    div()
                        .id("sidebar-backdrop")
                        .absolute()
                        .inset_0()
                        .bg(t.overlay.opacity(0.5))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                this.sidebar_overlay = false;
                                cx.notify();
                            }),
                        ),
                )
                .child(
                    div()
                        .id("sidebar-floating")
                        // Keep clicks on the sidebar from reaching the backdrop.
                        .occlude()
                        .absolute()
                        .top_0()
                        .left_0()
                        .bottom_0()
                        .shadow_lg()
                        .child(sidebar),
                )
        });

        let menu = self.render_menu(cx);
        let toast = self.render_toast(cx);
        let selection_bar = self.render_selection_bar(cx);
        let modal = self.render_modal(window, cx);

        div()
            .id("workspace")
            .key_context("Workspace")
            .on_action(cx.listener(|this, _: &HabitsPreviousWeek, _, cx| {
                if this.in_habits_view() { this.habits_change_week(-1, cx) } else { cx.propagate() }
            }))
            .on_action(cx.listener(|this, _: &HabitsNextWeek, _, cx| {
                if this.in_habits_view() { this.habits_change_week(1, cx) } else { cx.propagate() }
            }))
            .on_action(cx.listener(|this, _: &HabitsThisWeek, _, cx| {
                if this.in_habits_view() { this.habits_this_week(cx) } else { cx.propagate() }
            }))
            .on_action(cx.listener(|this, _: &HabitsUp, _, cx| {
                if this.in_habits_view() { this.habits_move_cursor(-1, 0, cx) } else { cx.propagate() }
            }))
            .on_action(cx.listener(|this, _: &HabitsDown, _, cx| {
                if this.in_habits_view() { this.habits_move_cursor(1, 0, cx) } else { cx.propagate() }
            }))
            .on_action(cx.listener(|this, _: &HabitsLeft, _, cx| {
                if this.in_habits_view() { this.habits_move_cursor(0, -1, cx) } else { cx.propagate() }
            }))
            .on_action(cx.listener(|this, _: &HabitsRight, _, cx| {
                if this.in_habits_view() { this.habits_move_cursor(0, 1, cx) } else { cx.propagate() }
            }))
            .on_action(cx.listener(|this, _: &HabitsToggle, _, cx| {
                if this.in_habits_view() { this.habits_toggle_cursor(cx) } else { cx.propagate() }
            }))
            .on_action(cx.listener(|this, _: &NewTask, window, cx| {
                if this.in_habits_view() {
                    return this.open_habit_dialog(None, None, window, cx);
                }
                let (project, section) = this.current_target();
                this.open_modal(
                    Modal::QuickAdd {
                        project,
                        section,
                        parent: None,
                    },
                    window,
                    cx,
                );
            }))
            .on_action(cx.listener(|this, _: &NewProject, window, cx| {
                this.open_modal(Modal::NewProject { color: "blue" }, window, cx)
            }))
            .on_action(cx.listener(|this, _: &NewSection, window, cx| {
                let (project, _) = this.current_target();
                this.open_modal(Modal::NewSection { project }, window, cx)
            }))
            .on_action(cx.listener(|this, _: &QuickFind, window, cx| {
                this.open_modal(Modal::QuickFind, window, cx)
            }))
            .on_action(cx.listener(|_, _: &Quit, _, cx| cx.quit()))
            .on_action(
                cx.listener(|this, _: &About, window, cx| {
                    this.open_modal(Modal::About, window, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &OpenPreferences, window, cx| {
                this.open_modal(Modal::Preferences(PrefPage::Main), window, cx)
            }))
            .on_action(cx.listener(|this, _: &OpenProductivity, window, cx| {
                this.open_modal(Modal::Productivity, window, cx)
            }))
            .on_action(
                cx.listener(|this, _: &ToggleSidebar, window, cx| this.toggle_sidebar(window, cx)),
            )
            .on_action(cx.listener(|this, _: &ToggleBoard, _, cx| this.toggle_board(cx)))
            .on_action(cx.listener(|this, _: &ShowShortcuts, window, cx| {
                this.open_modal(Modal::Shortcuts, window, cx)
            }))
            .on_action(cx.listener(|this, _: &OpenHome, window, cx| {
                let view = this.home_view(cx.global::<Settings>());
                this.navigate(view, window, cx)
            }))
            .on_action(cx.listener(|this, _: &OpenInbox, window, cx| {
                this.navigate(View::Filter("inbox".into()), window, cx)
            }))
            .on_action(cx.listener(|this, _: &OpenToday, window, cx| {
                this.navigate(View::Filter("today".into()), window, cx)
            }))
            .on_action(cx.listener(|this, _: &OpenScheduled, window, cx| {
                this.navigate(View::Filter("scheduled".into()), window, cx)
            }))
            .on_action(cx.listener(|this, _: &OpenLabels, window, cx| {
                this.navigate(View::Filter("labels".into()), window, cx)
            }))
            .on_action(cx.listener(|this, _: &OpenPinboard, window, cx| {
                this.navigate(View::Filter("pinboard".into()), window, cx)
            }))
            .on_action(
                cx.listener(|this, _: &NextProject, window, cx| this.cycle_project(1, window, cx)),
            )
            .on_action(cx.listener(|this, _: &PreviousProject, window, cx| {
                this.cycle_project(-1, window, cx)
            }))
            .on_action(cx.listener(|this, _: &Dismiss, window, cx| this.dismiss(window, cx)))
            // Drop a backup file (Metis or another app) anywhere on the window.
            .on_drop(
                cx.listener(|this, paths: &gpui::ExternalPaths, window, cx| {
                    this.open_dropped_file(paths, window, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &OpenProject1, w, cx| this.open_nth_project(0, w, cx)))
            .on_action(cx.listener(|this, _: &OpenProject2, w, cx| this.open_nth_project(1, w, cx)))
            .on_action(cx.listener(|this, _: &OpenProject3, w, cx| this.open_nth_project(2, w, cx)))
            .on_action(cx.listener(|this, _: &OpenProject4, w, cx| this.open_nth_project(3, w, cx)))
            .on_action(cx.listener(|this, _: &OpenProject5, w, cx| this.open_nth_project(4, w, cx)))
            .on_action(cx.listener(|this, _: &OpenProject6, w, cx| this.open_nth_project(5, w, cx)))
            .on_action(cx.listener(|this, _: &OpenProject7, w, cx| this.open_nth_project(6, w, cx)))
            .on_action(cx.listener(|this, _: &OpenProject8, w, cx| this.open_nth_project(7, w, cx)))
            .on_action(cx.listener(|this, _: &OpenProject9, w, cx| this.open_nth_project(8, w, cx)))
            .on_mouse_move(cx.listener(|this, ev: &gpui::MouseMoveEvent, window, cx| {
                if let Some((start_x, start_offset)) = this.board_thumb_drag {
                    this.drag_board_thumb(start_x, start_offset, ev.position.x, cx);
                } else if this.resizing_sidebar {
                    let width = f32::from(ev.position.x).clamp(200., 480.);
                    let mut settings = cx.global::<Settings>().clone();
                    settings.pane_position = width;
                    cx.set_global(settings);
                    cx.notify();
                } else if matches!(window.window_decorations(), Decorations::Client { .. }) {
                    window.refresh();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.board_thumb_drag = None;
                    if this.resizing_sidebar {
                        this.resizing_sidebar = false;
                        cx.global::<Settings>().save();
                    }
                }),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.menu.take().is_some() {
                        cx.notify();
                    }
                }),
            )
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .bg(t.background)
            .font_family(UI_FONT)
            .text_color(t.text)
            .text_sm()
            .when(client_side, |d| {
                d.border_1().border_color(t.border).on_mouse_down(
                    MouseButton::Left,
                    |ev, window, _| {
                        if let Some(edge) =
                            resize_edge(ev.position, window.window_bounds().get_bounds().size)
                        {
                            window.start_window_resize(edge);
                        }
                    },
                )
            })
            .when(crate::title_bar::visible(&settings), |d| {
                d.child(self.render_title_bar(window, cx))
            })
            .child(
                div()
                    .id("workspace-body")
                    .track_focus(&self.focus_handle)
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .child(main)
                    .when(settings.show_status_bar, |d| {
                        d.child(self.render_status_bar(window, cx))
                    }),
            )
            .children(sidebar_overlay)
            .children(details_overlay)
            .children(selection_bar)
            .children(toast)
            .children(modal)
            .children(menu)
            .when(self.resizing_sidebar, |d| d.cursor_col_resize())
    }
}

impl Workspace {
    /// Empty header area: drag to move, double-click to maximise or restore.
    pub fn drag_region(id: &'static str) -> gpui::Stateful<gpui::Div> {
        div()
            .id(id)
            .flex_1()
            .h_full()
            .on_mouse_down(MouseButton::Left, |ev, window, cx| {
                if ev.click_count == 2 {
                    crate::platform::toggle_maximize(window);
                } else {
                    crate::platform::start_window_move(window);
                }
                cx.stop_propagation();
            })
            .on_mouse_down(MouseButton::Right, |ev, window, _| {
                window.show_window_menu(ev.position);
            })
    }
}

/// Element bounds recorded during paint, keyed by name (menu anchoring).
pub type Anchors =
    std::rc::Rc<std::cell::RefCell<std::collections::HashMap<SharedString, gpui::Bounds<Pixels>>>>;

/// [`Workspace::track_anchor`] for code that has the anchors but not the
/// workspace (free render helpers).
pub fn track_anchor_in(anchors: &Anchors, key: impl Into<SharedString>) -> impl IntoElement {
    let key = key.into();
    let anchors = anchors.clone();
    gpui::canvas(
        move |bounds, _, _| {
            anchors.borrow_mut().insert(key, bounds);
        },
        |_, _, _, _| {},
    )
    .absolute()
    .inset_0()
}

pub fn click_point(window: &Window) -> Point<Pixels> {
    let p = window.mouse_position();
    point(p.x, p.y + px(6.))
}
