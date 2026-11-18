//! Root view: owns the store, the navigation state and every overlay.
//!
//! Layout (Planify's, drawn with Zed's chrome):
//!
//! ```text
//! ┌ sidebar header ─┬ content header ───────────── sort ⋮  ─ □ ✕ ┐
//! │ filter cards     │ title / description                       │ detail panel
//! │ On This Computer │ tasks, sections …                    (+)  │ (optional)
//! ├──────────────────┴───────────────────────────────────────────┤
//! │ status bar (Zed-style info bar)                               │
//! └───────────────────────────────────────────────────────────────┘
//! ```

use std::collections::HashSet;

use chrono::NaiveDate;
use gpui::{
    AnyElement, App, Context, Decorations, Entity, FocusHandle, Focusable, FontWeight, KeyBinding,
    MouseButton, Pixels, Point, ResizeEdge, SharedString, Size, Subscription, Window, actions,
    anchored, deferred, div, point, prelude::*, px,
};

use crate::settings::{CompleteTask, Settings};
use crate::store::{Id, Item, Store};
use crate::text_input::{InputEvent, TextInput};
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
        OpenPreferences,
        ToggleSidebar,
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
    ]
);

/// Planify's keyboard shortcuts (see its `shortcuts.ui`), plus Zed's
/// `ctrl-k` for quick find. Single-letter keys only fire outside text inputs.
pub fn bindings() -> Vec<KeyBinding> {
    let ws = Some("Workspace && !TextInput");
    let any = Some("Workspace");
    vec![
        KeyBinding::new("a", NewTask, ws),
        KeyBinding::new("p", NewProject, ws),
        KeyBinding::new("s", NewSection, ws),
        KeyBinding::new("m", ToggleSidebar, ws),
        KeyBinding::new("ctrl-f", QuickFind, any),
        KeyBinding::new("ctrl-k", QuickFind, any),
        KeyBinding::new("ctrl-q", Quit, any),
        KeyBinding::new("ctrl-,", OpenPreferences, any),
        KeyBinding::new("f1", ShowShortcuts, any),
        KeyBinding::new("ctrl-h", OpenHome, any),
        KeyBinding::new("ctrl-i", OpenInbox, any),
        KeyBinding::new("ctrl-t", OpenToday, any),
        KeyBinding::new("ctrl-u", OpenScheduled, any),
        KeyBinding::new("ctrl-l", OpenLabels, any),
        KeyBinding::new("ctrl-p", OpenPinboard, any),
        KeyBinding::new("ctrl-pagedown", NextProject, any),
        KeyBinding::new("ctrl-pageup", PreviousProject, any),
        KeyBinding::new("escape", Dismiss, ws),
        KeyBinding::new("ctrl-1", OpenProject1, any),
        KeyBinding::new("ctrl-2", OpenProject2, any),
        KeyBinding::new("ctrl-3", OpenProject3, any),
        KeyBinding::new("ctrl-4", OpenProject4, any),
        KeyBinding::new("ctrl-5", OpenProject5, any),
        KeyBinding::new("ctrl-6", OpenProject6, any),
        KeyBinding::new("ctrl-7", OpenProject7, any),
        KeyBinding::new("ctrl-8", OpenProject8, any),
        KeyBinding::new("ctrl-9", OpenProject9, any),
    ]
}

#[derive(Clone, Debug, PartialEq)]
pub enum View {
    Filter(String),
    Project(Id),
    Label(Id),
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
}

pub struct Toast {
    pub message: SharedString,
    pub undo_uncheck: Option<Id>,
}

pub struct Workspace {
    pub store: Store,
    pub view: View,
    pub sidebar_open: bool,
    /// Tasks expanded inline (Planify's in-list editor).
    pub expanded: HashSet<Id>,
    /// Task shown in the details sidebar.
    pub detail_item: Option<Id>,
    pub show_completed: bool,
    pub menu: Option<Menu>,
    pub modal: Option<Modal>,
    pub toast: Option<Toast>,
    pub resizing_sidebar: bool,
    pub backups: Vec<String>,

    pub title_input: Entity<TextInput>,
    pub description_input: Entity<TextInput>,
    pub quick_input: Entity<TextInput>,
    pub find_input: Entity<TextInput>,
    pub name_input: Entity<TextInput>,
    /// Which task `title_input`/`description_input` currently edit.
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
        let title_input = cx.new(|cx| TextInput::new("Task name", cx));
        let description_input = cx.new(|cx| TextInput::new("Add a description…", cx));
        let quick_input = cx.new(|cx| TextInput::new("e.g. Pay rent tomorrow p1 #Home @bills", cx));
        let find_input = cx.new(|cx| TextInput::new("Search tasks, projects and labels…", cx));
        let name_input = cx.new(|cx| TextInput::new("Name", cx));

        let mut subscriptions = vec![
            cx.subscribe_in(
                &title_input,
                window,
                |this, _, ev: &InputEvent, window, cx| match ev {
                    InputEvent::Submit => this.commit_edit(window, cx),
                    InputEvent::Cancel => this.collapse_all(window, cx),
                    InputEvent::Changed => {}
                },
            ),
            cx.subscribe_in(
                &description_input,
                window,
                |this, _, ev: &InputEvent, window, cx| match ev {
                    InputEvent::Submit => this.commit_edit(window, cx),
                    InputEvent::Cancel => this.collapse_all(window, cx),
                    InputEvent::Changed => {}
                },
            ),
            cx.subscribe_in(
                &quick_input,
                window,
                |this, _, ev: &InputEvent, window, cx| match ev {
                    InputEvent::Submit => this.submit_quick_add(window, cx),
                    InputEvent::Cancel => this.close_modal(window, cx),
                    InputEvent::Changed => cx.notify(),
                },
            ),
            cx.subscribe_in(
                &find_input,
                window,
                |this, _, ev: &InputEvent, window, cx| match ev {
                    InputEvent::Submit => this.open_first_search_result(window, cx),
                    InputEvent::Cancel => this.close_modal(window, cx),
                    InputEvent::Changed => cx.notify(),
                },
            ),
            cx.subscribe_in(
                &name_input,
                window,
                |this, _, ev: &InputEvent, window, cx| match ev {
                    InputEvent::Submit => this.submit_name(window, cx),
                    InputEvent::Cancel => this.close_modal(window, cx),
                    InputEvent::Changed => cx.notify(),
                },
            ),
        ];
        subscriptions.push(cx.observe_window_appearance(window, |_, window, cx| {
            Theme::sync(window, cx);
        }));

        let settings = cx.global::<Settings>().clone();
        let mut this = Self {
            store,
            view: View::Filter("inbox".into()),
            sidebar_open: true,
            expanded: HashSet::new(),
            detail_item: None,
            show_completed: false,
            menu: None,
            modal: None,
            toast: None,
            resizing_sidebar: false,
            backups: vec![],
            title_input,
            description_input,
            quick_input,
            find_input,
            name_input,
            editing: None,
            focus_handle: cx.focus_handle(),
            _subscriptions: subscriptions,
        };
        this.view = this.home_view(&settings);
        this.run_automatic_backup(cx);
        this.refresh_backup_list(cx);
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

    pub fn navigate(&mut self, view: View, window: &mut Window, cx: &mut Context<Self>) {
        self.commit_edit(window, cx);
        self.view = view;
        self.expanded.clear();
        self.editing = None;
        self.menu = None;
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

    // ----- task editing -----------------------------------------------------

    pub fn toggle_expanded(&mut self, id: Id, window: &mut Window, cx: &mut Context<Self>) {
        let settings = cx.global::<Settings>().clone();
        if settings.open_task_sidebar || settings.always_show_details_sidebar {
            self.commit_edit(window, cx);
            self.detail_item =
                if self.detail_item == Some(id) && !settings.always_show_details_sidebar {
                    None
                } else {
                    Some(id)
                };
            self.begin_edit(id, window, cx);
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

    fn begin_edit(&mut self, id: Id, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = self.store.item(id).cloned() else {
            return;
        };
        self.editing = Some(id);
        self.title_input
            .update(cx, |i, cx| i.set_text(item.content.clone(), cx));
        self.description_input
            .update(cx, |i, cx| i.set_text(item.description.clone(), cx));
        let handle = self.title_input.focus_handle(cx);
        window.focus(&handle);
    }

    /// Save title/description of the task being edited.
    pub fn commit_edit(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.editing else { return };
        let Some(mut item) = self.store.item(id).cloned() else {
            self.editing = None;
            return;
        };
        let title = self.title_input.read(cx).text().trim().to_string();
        let description = self.description_input.read(cx).text().to_string();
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

    pub fn set_due(&mut self, id: Id, due: Option<NaiveDate>, cx: &mut Context<Self>) {
        self.edit_item(id, cx, |i| i.due = due);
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
            self.toast = Some(Toast {
                message: format!("Completed “{content}”").into(),
                undo_uncheck: with_undo.then_some(id),
            });
            self.schedule_toast_dismiss(cx);
        }
        cx.notify();
    }

    pub fn delete_item(&mut self, id: Id, cx: &mut Context<Self>) {
        self.expanded.remove(&id);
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
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_secs(4))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.toast = None;
                cx.notify();
            });
        })
        .detach();
    }

    pub fn show_error(&mut self, err: anyhow::Error, cx: &mut Context<Self>) {
        log::error!("{err:#}");
        self.toast = Some(Toast {
            message: format!("Error: {err}").into(),
            undo_uncheck: None,
        });
        self.schedule_toast_dismiss(cx);
    }

    pub fn show_message(&mut self, message: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.toast = Some(Toast {
            message: message.into(),
            undo_uncheck: None,
        });
        self.schedule_toast_dismiss(cx);
        cx.notify();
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
            items,
            min_width: px(200.),
        });
        cx.notify();
    }

    // ----- modals -----------------------------------------------------------

    pub fn open_modal(&mut self, modal: Modal, window: &mut Window, cx: &mut Context<Self>) {
        self.commit_edit(window, cx);
        self.menu = None;
        let focus = match &modal {
            Modal::QuickAdd { .. } => {
                self.quick_input.update(cx, |i, cx| i.clear(cx));
                Some(self.quick_input.focus_handle(cx))
            }
            Modal::QuickFind => {
                self.find_input.update(cx, |i, cx| i.clear(cx));
                Some(self.find_input.focus_handle(cx))
            }
            Modal::NewProject { .. } | Modal::NewSection { .. } => {
                self.name_input.update(cx, |i, cx| i.clear(cx));
                Some(self.name_input.focus_handle(cx))
            }
            _ => None,
        };
        self.modal = Some(modal);
        match focus {
            Some(handle) => window.focus(&handle),
            None => window.focus(&self.focus_handle),
        }
        cx.notify();
    }

    pub fn close_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.modal = None;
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
            self.modal = Some(Modal::Preferences(PrefPage::Main));
            cx.notify();
        } else if self.modal.is_some() {
            self.close_modal(window, cx);
        } else if !self.expanded.is_empty() {
            self.collapse_all(window, cx);
        } else if self.detail_item.is_some() && !cx.global::<Settings>().always_show_details_sidebar
        {
            self.detail_item = None;
            cx.notify();
        }
    }

    // ----- backups ----------------------------------------------------------

    pub fn backup_dir(cx: &App) -> std::path::PathBuf {
        cx.global::<Settings>()
            .backup_folder
            .clone()
            .map(std::path::PathBuf::from)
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
        files.sort();
        while files.len() > max {
            let _ = std::fs::remove_file(files.remove(0));
        }
    }

    fn list_backups(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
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
        let mut names: Vec<String> = Self::list_backups(&Self::backup_dir(cx))
            .iter()
            .filter_map(|p| p.file_name().and_then(|n| n.to_str()).map(String::from))
            .collect();
        names.sort();
        names.reverse();
        self.backups = names;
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
                    handler,
                } => {
                    let handler = handler.clone();
                    let color = if *danger { t.danger } else { t.text };
                    entries.push(
                        div()
                            .id(("menu-item", ix))
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .h(px(30.))
                            .px(px(10.))
                            .rounded(px(6.))
                            .cursor_pointer()
                            .text_sm()
                            .text_color(color)
                            .hover(|s| s.bg(t.element_hover))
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
                            .child(div().flex_1().child(label.clone()))
                            .when_some(*shortcut, |d, keys| {
                                d.child(div().text_xs().text_color(t.text_muted).child(keys))
                            })
                            .on_click(cx.listener(move |this, _, window, cx| {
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
                            .children(entries),
                    ),
            )
            .with_priority(2)
            .into_any_element(),
        )
    }

    fn render_toast(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let toast = self.toast.as_ref()?;
        let t = theme(cx).clone();
        let undo = toast.undo_uncheck;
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
                        .px(px(14.))
                        .py(px(8.))
                        .rounded(px(8.))
                        .bg(t.elevated)
                        .border_1()
                        .border_color(t.border)
                        .shadow_lg()
                        .text_sm()
                        .text_color(t.text)
                        .child(toast.message.clone())
                        .when_some(undo, |d, id| {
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
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let _ = this.store.set_checked(id, false);
                                        this.toast = None;
                                        cx.notify();
                                    })),
                            )
                        }),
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
        let t = theme(cx).clone();
        let settings = cx.global::<Settings>().clone();
        let decorations = window.window_decorations();
        let client_side = matches!(decorations, Decorations::Client { .. });

        if settings.always_show_details_sidebar && self.detail_item.is_none() {
            // Keep the panel populated with the first open task of the view.
            self.detail_item = self.first_visible_item(cx);
        }

        let main = div()
            .flex()
            .flex_1()
            .min_h_0()
            .when(self.sidebar_open, |d| {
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
            .when(self.detail_panel_visible(cx), |d| {
                d.child(self.render_detail_panel(window, cx))
            });

        let menu = self.render_menu(cx);
        let toast = self.render_toast(cx);
        let modal = self.render_modal(window, cx);

        div()
            .id("workspace")
            .key_context("Workspace")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|this, _: &NewTask, window, cx| {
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
            .on_action(cx.listener(|this, _: &OpenPreferences, window, cx| {
                this.open_modal(Modal::Preferences(PrefPage::Main), window, cx)
            }))
            .on_action(cx.listener(|this, _: &ToggleSidebar, _, cx| {
                this.sidebar_open = !this.sidebar_open;
                cx.notify();
            }))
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
                if this.resizing_sidebar {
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
            .child(main)
            .when(settings.show_status_bar, |d| {
                d.child(self.render_status_bar(window, cx))
            })
            .children(toast)
            .children(modal)
            .children(menu)
            .when(self.resizing_sidebar, |d| d.cursor_col_resize())
    }
}

impl Workspace {
    fn first_visible_item(&self, _cx: &App) -> Option<Id> {
        match &self.view {
            View::Project(id) => self
                .store
                .root_items(*id, None, false)
                .first()
                .map(|i| i.id),
            _ => self.store.open_items().next().map(|i| i.id),
        }
    }

    /// Empty header area: drag to move, double-click to maximise.
    pub fn drag_region(id: &'static str) -> gpui::Stateful<gpui::Div> {
        div()
            .id(id)
            .flex_1()
            .h_full()
            .on_mouse_down(MouseButton::Left, |ev, window, cx| {
                if ev.click_count == 2 {
                    window.zoom_window();
                } else {
                    window.start_window_move();
                }
                cx.stop_propagation();
            })
            .on_mouse_down(MouseButton::Right, |ev, window, _| {
                window.show_window_menu(ev.position);
            })
    }

    pub fn window_controls(&self, window: &Window, cx: &mut Context<Self>) -> Option<gpui::Div> {
        if !matches!(window.window_decorations(), Decorations::Client { .. }) {
            return None;
        }
        Some(
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .pl(px(8.))
                .child(
                    ui::window_button("win-min", "minus", cx)
                        .on_click(|_, window, _| window.minimize_window()),
                )
                .child(
                    ui::window_button(
                        "win-max",
                        if window.is_maximized() {
                            "copy"
                        } else {
                            "square"
                        },
                        cx,
                    )
                    .on_click(|_, window, _| window.zoom_window()),
                )
                .child(
                    ui::window_button("win-close", "x", cx)
                        .on_click(|_, window, _| window.remove_window()),
                ),
        )
    }
}

pub fn click_point(window: &Window) -> Point<Pixels> {
    let p = window.mouse_position();
    point(p.x, p.y + px(6.))
}
