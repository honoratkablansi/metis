//! Main content area: header bar, the active view, task rows, the inline task
//! editor (an expanding card) and the optional details sidebar.

use chrono::{Datelike, Days, Duration, NaiveDate, NaiveTime, Timelike as _, Weekday};
use gpui::{AnyElement, Context, FontWeight, Hsla, SharedString, Window, div, prelude::*, px};
use gpui_component::Sizable as _;
use gpui_component::date_picker::{DatePicker, DateRangePreset};
use gpui_component::input::Input;

use crate::settings::{ClockFormat, NewTaskPosition, Settings, StartOfWeek, view_icon, view_title};
use crate::store::{Id, Item, ViewStyle, today};
use crate::theme::{filter_color, item_color};
use crate::ui::{self, MenuItem, icon, theme};
use crate::workspace::{DragPreview, DraggedTasks, Modal, View, Workspace, click_point};

/// "Today", "Tomorrow", "Yesterday", weekday within a week, else "Nov 20".
pub fn friendly_date(d: NaiveDate) -> String {
    let today = today();
    let diff = (d - today).num_days();
    match diff {
        0 => "Today".into(),
        1 => "Tomorrow".into(),
        -1 => "Yesterday".into(),
        2..=6 => d.format("%A").to_string(),
        _ if d.year() == today.year() => d.format("%b %-d").to_string(),
        _ => d.format("%b %-d, %Y").to_string(),
    }
}

pub fn format_time(t: NaiveTime, clock: ClockFormat) -> String {
    match clock {
        ClockFormat::H24 => t.format("%H:%M").to_string(),
        ClockFormat::H12 => t.format("%-I:%M %p").to_string(),
    }
}

fn next_weekday(from: NaiveDate, day: Weekday) -> NaiveDate {
    let delta =
        (7 + day.num_days_from_monday() as i64 - from.weekday().num_days_from_monday() as i64) % 7;
    from + Days::new(if delta == 0 { 7 } else { delta as u64 })
}

impl Workspace {
    pub(crate) fn view_title_and_icon(&self) -> (String, &'static str, Hsla, String) {
        match &self.view {
            View::Filter(v) => (
                view_title(v).to_string(),
                view_icon(v),
                filter_color(v),
                String::new(),
            ),
            View::Project(id) => {
                let p = self.store.project(*id);
                let name = p.map(|p| p.name.clone()).unwrap_or_default();
                let emoji = p.map(|p| p.emoji.clone()).unwrap_or_default();
                let color = p.map(|p| item_color(&p.color)).unwrap_or(gpui::white());
                (
                    name,
                    if p.is_some_and(|p| p.is_inbox) {
                        "inbox"
                    } else {
                        "folder"
                    },
                    color,
                    emoji,
                )
            }
            View::Label(id) => {
                let l = self.store.label(*id);
                (
                    l.map(|l| format!("@{}", l.name)).unwrap_or_default(),
                    "tag",
                    l.map(|l| item_color(&l.color)).unwrap_or(gpui::white()),
                    String::new(),
                )
            }
            View::Activity => ("Activity".into(), "activity", gpui::hsla(0.75, 0.45, 0.6, 1.), String::new()),
        }
    }

    pub fn is_board(&self) -> bool {
        self.board_project()
            .and_then(|id| self.store.project(id))
            .is_some_and(|p| p.view_style == ViewStyle::Board)
    }

    pub fn render_content(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let t = theme(cx).clone();
        let (title, icon_name, color, emoji) = self.view_title_and_icon();
        let board = self.is_board();
        let can_board = self.board_project().is_some();
        let compact = Workspace::is_compact(window);
        // Title bar hidden: the ☰ menu and window buttons live here instead
        // (the window buttons go to the details column when that is pinned).
        let settings = cx.global::<Settings>().clone();
        let chrome_here = !crate::title_bar::visible(&settings);
        let controls_here =
            chrome_here && !(self.detail_panel_visible(cx) && settings.always_show_details_sidebar);

        let header = div()
            .flex()
            .items_center()
            .h(px(46.))
            .px(px(8.))
            .gap(px(2.))
            .flex_shrink_0()
            .when(chrome_here, |d| d.child(self.app_menu_button(cx)))
            .child(
                ui::icon_button("toggle-sidebar", "panel-left", cx)
                    .tooltip(|w, cx| crate::sidebar::tooltip("Toggle Sidebar  M", w, cx))
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_sidebar(window, cx))),
            )
            .child(Workspace::drag_region("content-drag"))
            .when(can_board, |d| {
                d.child(
                    ui::icon_button(
                        "toggle-board",
                        if board { "list" } else { "square-kanban" },
                        cx,
                    )
                    .tooltip(move |w, cx| {
                        crate::sidebar::tooltip(
                            if board {
                                "List View  B"
                            } else {
                                "Board View  B"
                            },
                            w,
                            cx,
                        )
                    })
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_board(cx))),
                )
            })
            .when(!self.in_habits_view(), |d| d.child(
                ui::icon_button("sort", "arrow-down-wide-narrow", cx).on_click(cx.listener(
                    move |this, _, window, cx| {
                        let pos = click_point(window);
                        let show = this.show_completed;
                        let mut items = vec![
                            MenuItem::Header("View".into()),
                            MenuItem::entry("Show Completed Tasks", |this, _, cx| {
                                this.show_completed = !this.show_completed;
                                cx.notify();
                            })
                            .checked(show),
                        ];
                        if can_board {
                            items.push(MenuItem::Separator);
                            items.push(
                                MenuItem::entry("List", |this, _, cx| {
                                    if this.is_board() {
                                        this.toggle_board(cx)
                                    }
                                })
                                .icon("list", None)
                                .checked(!board),
                            );
                            items.push(
                                MenuItem::entry("Board", |this, _, cx| {
                                    if !this.is_board() {
                                        this.toggle_board(cx)
                                    }
                                })
                                .icon("square-kanban", None)
                                .checked(board),
                            );
                        }
                        this.open_menu(pos, items, cx);
                    },
                )),
            ))
            .child(
                ui::icon_button("toggle-inspector", "panel-right", cx)
                    .when(
                        self.inspector_open || settings.always_show_details_sidebar,
                        |d| d.bg(t.element_selected),
                    )
                    .tooltip(|w, cx| crate::sidebar::tooltip("Project & Trust Inspector", w, cx))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.inspector_open = !this.inspector_open;
                        cx.notify();
                    })),
            )
            .child(
                ui::icon_button("more", "ellipsis-vertical", cx).on_click(cx.listener(
                    |this, _, window, cx| {
                        let pos = click_point(window);
                        if this.in_habits_view() {
                            let archived = this.habits.show_archived;
                            let mut items = vec![
                                MenuItem::entry("Add Habit", |this, window, cx| {
                                    this.open_habit_dialog(None, None, window, cx)
                                })
                                .icon("plus", None)
                                .shortcut("A"),
                                MenuItem::entry("Show Archived Habits", |this, _, cx| {
                                    this.habits.show_archived = !this.habits.show_archived;
                                    cx.notify();
                                })
                                .checked(archived),
                            ];
                            items.extend(this.habits_view_midnight_menu(cx));
                            items.extend(this.habits_view_stake_menu(cx));
                            items.push(MenuItem::Separator);
                            items.push(
                                MenuItem::entry("Summary & Productivity", |this, window, cx| {
                                    this.open_modal(Modal::Productivity, window, cx)
                                })
                                .icon("chart-column", None),
                            );
                            return this.open_menu(pos, items, cx);
                        }
                        let mut items = vec![
                            MenuItem::entry("Add Task", |this, window, cx| {
                                let (project, section) = this.current_target();
                                this.open_modal(
                                    Modal::QuickAdd {
                                        project,
                                        section,
                                        parent: None,
                                    },
                                    window,
                                    cx,
                                )
                            })
                            .icon("plus", None)
                            .shortcut("A"),
                        ];
                        if let View::Project(project) = this.view {
                            items.push(
                                MenuItem::entry("Add Section", move |this, window, cx| {
                                    this.open_modal(Modal::NewSection { project }, window, cx)
                                })
                                .icon("list", None)
                                .shortcut("S"),
                            );
                            items.push(
                                MenuItem::entry("Add Habit", move |this, window, cx| {
                                    this.open_habit_dialog(None, Some(project), window, cx)
                                })
                                .icon("target", None),
                            );
                            if let Some(entry) = this
                                .notarize_menu_entry(crate::notary::Target::Project(project), cx)
                            {
                                items.push(entry);
                            }
                            items.push(MenuItem::Separator);
                            items.extend(this.team_project_menu(project));
                        }
                        items.push(MenuItem::Separator);
                        items.push(
                            MenuItem::entry("Summary & Productivity", |this, window, cx| {
                                this.open_modal(Modal::Productivity, window, cx)
                            })
                            .icon("chart-column", None),
                        );
                        this.open_menu(pos, items, cx);
                    },
                )),
            )
            .when(controls_here, |d| {
                d.children(self.window_controls(window, cx))
            });

        let description = match &self.view {
            View::Project(id) => self
                .store
                .project(*id)
                .map(|p| p.description.clone())
                .unwrap_or_default(),
            _ => String::new(),
        };
        // Flowline two-weight view header + cadence / seal micro-bar.
        let (subtitle_role, cadence_bar) = self.view_header_context(board, cx);
        let title_row = div()
            .flex()
            .flex_col()
            .gap(px(3.))
            .pt(px(2.))
            .pb(px(8.))
            .when_some(cadence_bar, |d, pill_text| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .text_xs()
                        .text_color(t.text_muted)
                        .child(div().size(px(5.)).rounded_full().bg(t.accent))
                        .child(pill_text),
                )
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(if emoji.is_empty() {
                        div()
                            .size(px(24.))
                            .rounded(px(6.))
                            .bg(color.opacity(0.16))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icon(icon_name, px(15.), color))
                            .into_any_element()
                    } else {
                        div().text_lg().child(emoji).into_any_element()
                    })
                    .child(
                        div()
                            .flex()
                            .items_baseline()
                            .gap(px(7.))
                            .child(div().text_xl().font_weight(FontWeight::BOLD).child(title))
                            .when_some(subtitle_role, |d, role| {
                                d.child(
                                    div()
                                        .text_base()
                                        .font_weight(FontWeight::NORMAL)
                                        .text_color(t.text_muted)
                                        .child(format!("/ {role}")),
                                )
                            }),
                    ),
            );

        let is_scheduled = matches!(&self.view, View::Filter(v) if v == "scheduled");
        let body: AnyElement = if board {
            let project = self
                .board_project()
                .unwrap_or_else(|| self.store.inbox_id());
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .px(px(if compact { 12. } else { 24. }))
                .child(title_row)
                .when(!description.is_empty(), |d| {
                    d.child(
                        div()
                            .pb(px(10.))
                            .text_sm()
                            .text_color(t.text_muted)
                            .child(description.clone()),
                    )
                })
                .child(self.render_board(project, window, cx))
                .into_any_element()
        } else if is_scheduled {
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .px(px(if compact { 12. } else { 24. }))
                .child(title_row)
                .child(self.render_scheduled_workspace(compact, cx))
                .into_any_element()
        } else {
            let rows: Vec<AnyElement> = match self.view.clone() {
                View::Project(id) => {
                    let mut rows = self.render_project_body(id, cx);
                    if let Some(strip) = self.render_project_habits(id, cx) {
                        rows.insert(0, strip);
                    }
                    rows
                }
                View::Label(id) => {
                    let items: Vec<Item> = self
                        .store
                        .items
                        .iter()
                        .filter(|i| i.labels.contains(&id) && (self.show_completed || !i.checked))
                        .cloned()
                        .collect();
                    self.render_flat(items, cx)
                }
                View::Filter(v) => self.render_filter_body(&v, cx),
                View::Activity => self.render_activity_body(cx),
            };
            let empty = rows.is_empty();
            div()
                .id("content-scroll")
                .flex_1()
                .overflow_y_scroll()
                .child(
                    div()
                        .mx_auto()
                        .w_full()
                        .max_w(px(840.))
                        .px(px(if compact { 12. } else { 36. }))
                        .pb(px(96.))
                        .child(title_row)
                        .when(!description.is_empty(), |d| {
                            d.child(
                                div()
                                    .pb(px(10.))
                                    .text_sm()
                                    .text_color(t.text_muted)
                                    .child(description),
                            )
                        })
                        .when(empty, |d| d.child(self.render_empty_state(cx)))
                        .children(rows),
                )
                .into_any_element()
        };

        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .h_full()
            .relative()
            .child(header)
            .child(body)
            .child(
                // Floating "+" button.
                div()
                    .id("fab")
                    .absolute()
                    .bottom(px(24.))
                    .right(px(28.))
                    .size(px(48.))
                    .rounded_full()
                    .bg(t.accent)
                    .shadow_lg()
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(|s| s.opacity(0.9))
                    .child(icon("plus", px(22.), t.on_accent))
                    .on_click(cx.listener(|this, _, window, cx| {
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
                        )
                    })),
            )
    }

    fn render_empty_state(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = theme(cx);
        div()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(10.))
            .pt(px(110.))
            .child(icon("circle-check-big", px(96.), t.text_muted.opacity(0.6)))
            .child(
                div()
                    .pt(px(12.))
                    .text_lg()
                    .font_weight(FontWeight::BOLD)
                    .child("Add Some Tasks"),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(t.text_muted)
                    .child("Press 'a' to create a new task"),
            )
            .into_any_element()
    }

    fn render_project_body(&mut self, project: Id, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let show_completed = self.show_completed;
        let mut out: Vec<AnyElement> = Vec::new();
        let roots: Vec<Item> = self
            .store
            .root_items(project, None, show_completed)
            .into_iter()
            .cloned()
            .collect();
        for item in roots {
            out.extend(self.render_item_tree(&item, 0, cx));
        }
        out.push(self.render_add_tasks(project, None, cx));
        let sections: Vec<_> = self
            .store
            .sections_of(project)
            .into_iter()
            .cloned()
            .collect();
        for section in sections {
            let items: Vec<Item> = self
                .store
                .root_items(project, Some(section.id), show_completed)
                .into_iter()
                .cloned()
                .collect();
            out.push(self.render_section_header(
                project,
                section.id,
                &section.name,
                items.len(),
                section.collapsed,
                cx,
            ));
            if !section.collapsed {
                for item in items {
                    out.extend(self.render_item_tree(&item, 0, cx));
                }
                out.push(self.render_add_tasks(project, Some(section.id), cx));
            }
        }
        // Only the "Add tasks" row → treat as empty to show the placeholder.
        if out.len() == 1 && self.store.root_items(project, None, true).is_empty() {
            return Vec::new();
        }
        out
    }

    fn render_filter_body(&mut self, view: &str, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let today = today();
        let open = |i: &&Item| !i.checked;
        let by_time = |items: &mut Vec<Item>| {
            items.sort_by_key(|i| (i.due, i.due_time.is_none(), i.due_time))
        };
        match view {
            "inbox" => {
                let inbox = self.store.inbox_id();
                self.render_project_body(inbox, cx)
            }
            "today" => {
                let mut overdue: Vec<Item> = self
                    .store
                    .items
                    .iter()
                    .filter(open)
                    .filter(|i| i.due.is_some_and(|d| d < today))
                    .cloned()
                    .collect();
                let mut due_today: Vec<Item> = self
                    .store
                    .items
                    .iter()
                    .filter(open)
                    .filter(|i| i.due == Some(today))
                    .cloned()
                    .collect();
                by_time(&mut overdue);
                by_time(&mut due_today);
                let mut out = Vec::new();
                if !overdue.is_empty() {
                    out.push(self.render_group_header("Overdue", overdue.len(), cx));
                    out.extend(self.render_flat(overdue, cx));
                }
                if !due_today.is_empty() {
                    if !out.is_empty() {
                        out.push(self.render_group_header("Today", due_today.len(), cx));
                    }
                    out.extend(self.render_flat(due_today, cx));
                }
                out
            }
            "scheduled" => {
                let mut upcoming: Vec<Item> = self
                    .store
                    .items
                    .iter()
                    .filter(open)
                    .filter(|i| i.due.is_some_and(|d| d > today))
                    .cloned()
                    .collect();
                by_time(&mut upcoming);
                let mut out = vec![self.render_week_strip(cx)];
                let mut current: Option<NaiveDate> = None;
                let mut bucket: Vec<Item> = Vec::new();
                for item in upcoming {
                    if item.due != current && !bucket.is_empty() {
                        let d = current.unwrap();
                        out.push(self.render_day_header(d, bucket.len(), cx));
                        out.extend(self.render_flat(std::mem::take(&mut bucket), cx));
                    }
                    current = item.due;
                    bucket.push(item);
                }
                if let Some(d) = current
                    && !bucket.is_empty()
                {
                    out.push(self.render_day_header(d, bucket.len(), cx));
                    out.extend(self.render_flat(bucket, cx));
                }
                out
            }
            "labels" => self.render_labels_list(cx),
            "habits" => self.render_habits_body(cx),
            "pinboard" => {
                let items = self
                    .store
                    .items
                    .iter()
                    .filter(open)
                    .filter(|i| i.pinned)
                    .cloned()
                    .collect();
                self.render_flat(items, cx)
            }
            "completed" => {
                let mut items: Vec<Item> = self
                    .store
                    .items
                    .iter()
                    .filter(|i| i.checked)
                    .cloned()
                    .collect();
                items.sort_by(|a, b| b.completed_at.cmp(&a.completed_at));
                self.render_flat(items, cx)
            }
            "tomorrow" => {
                let d = today + Days::new(1);
                let mut items: Vec<Item> = self
                    .store
                    .items
                    .iter()
                    .filter(open)
                    .filter(|i| i.due == Some(d))
                    .cloned()
                    .collect();
                by_time(&mut items);
                self.render_flat(items, cx)
            }
            "anytime" => {
                let items = self
                    .store
                    .items
                    .iter()
                    .filter(open)
                    .filter(|i| i.due.is_none())
                    .cloned()
                    .collect();
                self.render_flat(items, cx)
            }
            "unlabeled" => {
                let items = self
                    .store
                    .items
                    .iter()
                    .filter(open)
                    .filter(|i| i.labels.is_empty())
                    .cloned()
                    .collect();
                self.render_flat(items, cx)
            }
            "all-items" => {
                let items = self.store.items.iter().filter(open).cloned().collect();
                self.render_flat(items, cx)
            }
            _ => Vec::new(),
        }
    }

    /// Two-weight view header role suffix + cadence/seal micro-bar (`Flowline`).
    fn view_header_context(&self, board: bool, cx: &Context<Self>) -> (Option<&'static str>, Option<String>) {
        match &self.view {
            View::Filter(v) if v == "habits" => {
                let start = self.habits_shown_week(cx);
                let today = today();
                let label = crate::habits_ui::week_label(start, today);
                let end = start + Days::new(6);
                let cadence = if let Some((_, n)) = self.store.habit_seal(start) {
                    if n.status == crate::store::NotarizationStatus::Confirmed {
                        format!("Week of {label} · Sealed on Midnight")
                    } else {
                        format!("Week of {label} · Seal pending")
                    }
                } else if end >= today {
                    let left = (end - today).num_days();
                    format!(
                        "Week of {label} · {} day{} left to seal",
                        left,
                        if left == 1 { "" } else { "s" }
                    )
                } else {
                    format!("Week of {label} · Ready to seal")
                };
                (Some("weekly tracker"), Some(cadence))
            }
            View::Filter(v) if v == "scheduled" => {
                let focus = self.scheduled_focus_start.unwrap_or_else(today);
                let end = focus + Days::new(3);
                (
                    Some("focus planner"),
                    Some(format!(
                        "{} – {} · 4-day focus window",
                        focus.format("%b %-d"),
                        end.format("%b %-d")
                    )),
                )
            }
            View::Filter(v) if v == "today" => {
                let today = today();
                (Some("agenda"), Some(today.format("%A, %B %-d").to_string()))
            }
            View::Project(id) => {
                if let Some(ov) = self.team_project_overview(*id) {
                    let role = if board { "team board" } else { "team tasks" };
                    let meta = if ov.on_chain {
                        format!(
                            "Policy v{} · {} members · {} anchored",
                            ov.epoch, ov.members, ov.anchored_count
                        )
                    } else {
                        format!("Team workspace · {} members", ov.members)
                    };
                    (Some(role), Some(meta))
                } else {
                    let open = self.store.open_count(*id);
                    let sealed = self
                        .store
                        .notarizations_of_project(*id)
                        .iter()
                        .any(|n| n.status == crate::store::NotarizationStatus::Confirmed);
                    let meta = if sealed {
                        format!("{open} open · Sealed on Midnight")
                    } else {
                        format!("{open} open")
                    };
                    (Some(if board { "board" } else { "project" }), Some(meta))
                }
            }
            View::Activity => (Some("team feed"), Some("Encrypted event log".into())),
            _ => (None, None),
        }
    }

    /// Zahra-inspired side-by-side Scheduled workspace:
    /// two-week drop strip up top, collapsible Backlog rail on the left
    /// (`Overdue`, `Unscheduled / Anytime`, `This Week`), and a 4-day focus
    /// column grid on the right.
    fn render_scheduled_workspace(&mut self, compact: bool, cx: &mut Context<Self>) -> AnyElement {
        let t = theme(cx).clone();
        let today = today();
        let focus_start = self.scheduled_focus_start.unwrap_or(today);
        let focus_days: [NaiveDate; 4] = [
            focus_start,
            focus_start + Days::new(1),
            focus_start + Days::new(2),
            focus_start + Days::new(3),
        ];
        let focus_end = focus_days[3];

        let mut overdue: Vec<Item> = self
            .store
            .items
            .iter()
            .filter(|i| !i.checked && i.due.is_some_and(|d| d < today))
            .cloned()
            .collect();
        overdue.sort_by_key(|i| (i.due, i.due_time));

        let unscheduled: Vec<Item> = self
            .store
            .items
            .iter()
            .filter(|i| !i.checked && i.parent_id.is_none() && i.due.is_none())
            .cloned()
            .collect();

        let week_end = today + Days::new(7);
        let mut this_week: Vec<Item> = self
            .store
            .items
            .iter()
            .filter(|i| {
                !i.checked
                    && i.due
                        .is_some_and(|d| d >= today && d <= week_end && (d < focus_start || d > focus_end))
            })
            .cloned()
            .collect();
        this_week.sort_by_key(|i| (i.due, i.due_time));

        let toolbar = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .pb(px(6.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        div()
                            .id("sched-toggle-backlog")
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .px(px(8.))
                            .py(px(4.))
                            .rounded(px(6.))
                            .cursor_pointer()
                            .bg(if self.scheduled_backlog_open {
                                t.element_selected
                            } else {
                                t.element_hover
                            })
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(if self.scheduled_backlog_open {
                                t.accent
                            } else {
                                t.text_muted
                            })
                            .child(icon(
                                "list",
                                px(12.),
                                if self.scheduled_backlog_open {
                                    t.accent
                                } else {
                                    t.text_muted
                                },
                            ))
                            .child(if self.scheduled_backlog_open {
                                "Hide Backlog"
                            } else {
                                "Show Backlog"
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.scheduled_backlog_open = !this.scheduled_backlog_open;
                                cx.notify();
                            })),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .child(
                        ui::icon_button("sched-prev-4", "chevron-left", cx)
                            .size(px(26.))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let base = this.scheduled_focus_start.unwrap_or_else(crate::store::today);
                                this.scheduled_focus_start = Some(base - Days::new(4));
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .id("sched-jump-today")
                            .px(px(9.))
                            .py(px(3.))
                            .rounded(px(6.))
                            .cursor_pointer()
                            .bg(t.element_hover)
                            .hover(|s| s.bg(t.element_active))
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .child("Today")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.scheduled_focus_start = None;
                                cx.notify();
                            })),
                    )
                    .child(
                        ui::icon_button("sched-next-4", "chevron-right", cx)
                            .size(px(26.))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let base = this.scheduled_focus_start.unwrap_or_else(crate::store::today);
                                this.scheduled_focus_start = Some(base + Days::new(4));
                                cx.notify();
                            })),
                    ),
            );

        let backlog_rail = (self.scheduled_backlog_open && !compact).then(|| {
            let inbox = self.store.inbox_id();
            let overdue_cards: Vec<AnyElement> = overdue
                .iter()
                .map(|item| self.render_scheduled_card(item, true, cx))
                .collect();
            let unsched_cards: Vec<AnyElement> = unscheduled
                .iter()
                .take(12)
                .map(|item| self.render_scheduled_card(item, true, cx))
                .collect();
            let week_cards: Vec<AnyElement> = this_week
                .iter()
                .take(10)
                .map(|item| self.render_scheduled_card(item, true, cx))
                .collect();
            let group_head = |gid: &'static str, label: &'static str, count: usize, danger: bool, cx: &mut Context<Self>| {
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .pt(px(8.))
                    .pb(px(4.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(if danger && count > 0 { t.danger } else { t.text })
                                    .child(label),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(t.text_muted)
                                    .child(count.to_string()),
                            ),
                    )
                    .child(
                        ui::icon_button(gid, "plus", cx)
                            .size(px(22.))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.open_modal(
                                    Modal::QuickAdd {
                                        project: inbox,
                                        section: None,
                                        parent: None,
                                    },
                                    window,
                                    cx,
                                )
                            })),
                    )
            };
            div()
                .id("scheduled-backlog")
                .w(px(268.))
                .flex_shrink_0()
                .h_full()
                .flex()
                .flex_col()
                .rounded(px(10.))
                .bg(t.panel.opacity(0.65))
                .border_1()
                .border_color(t.border_variant)
                .overflow_hidden()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .px(px(10.))
                        .py(px(8.))
                        .border_b_1()
                        .border_color(t.border_variant)
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::BOLD)
                                .text_color(t.text)
                                .child("Backlog"),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(t.text_muted)
                                .child("Drag to schedule"),
                        ),
                )
                .child(
                    div()
                        .id("scheduled-backlog-scroll")
                        .flex_1()
                        .overflow_y_scroll()
                        .px(px(8.))
                        .pb(px(16.))
                        .flex()
                        .flex_col()
                        .gap(px(5.))
                        .when(!overdue_cards.is_empty(), |d| {
                            d.child(group_head("backlog-add-overdue", "Overdue", overdue.len(), true, cx))
                                .children(overdue_cards)
                        })
                        .child(group_head(
                            "backlog-add-anytime",
                            "Unscheduled / Anytime",
                            unscheduled.len(),
                            false,
                            cx,
                        ))
                        .when(unsched_cards.is_empty(), |d| {
                            d.child(
                                div()
                                    .py(px(6.))
                                    .text_xs()
                                    .text_color(t.text_muted)
                                    .child("No unscheduled tasks"),
                            )
                        })
                        .children(unsched_cards)
                        .when(!week_cards.is_empty(), |d| {
                            d.child(group_head(
                                "backlog-add-week",
                                "This Week",
                                this_week.len(),
                                false,
                                cx,
                            ))
                            .children(week_cards)
                        }),
                )
                .into_any_element()
        });

        let day_columns: Vec<AnyElement> = focus_days
            .into_iter()
            .map(|d| {
                let is_today = d == today;
                let mut day_items: Vec<Item> = self
                    .store
                    .items
                    .iter()
                    .filter(|i| !i.checked && i.due == Some(d))
                    .cloned()
                    .collect();
                day_items.sort_by_key(|i| (i.due_time.is_none(), i.due_time));
                let count = day_items.len();
                let cards: Vec<AnyElement> = day_items
                    .iter()
                    .map(|item| self.render_scheduled_card(item, false, cx))
                    .collect();
                let accent = t.accent;
                let inbox = self.store.inbox_id();
                div()
                    .id(SharedString::from(format!("focus-col-{d}")))
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .flex_col()
                    .rounded(px(10.))
                    .bg(t.panel.opacity(0.45))
                    .border_1()
                    .border_color(if is_today {
                        t.accent.opacity(0.65)
                    } else {
                        t.border_variant
                    })
                    .overflow_hidden()
                    .child(div().w_full().h(px(2.)).bg(if is_today {
                        t.accent
                    } else {
                        t.border_variant
                    }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .px(px(10.))
                            .py(px(8.))
                            .border_b_1()
                            .border_color(t.border_variant)
                            .child(
                                div()
                                    .flex()
                                    .items_baseline()
                                    .gap(px(6.))
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(if is_today { t.accent } else { t.text })
                                            .child(d.format("%a").to_string()),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(if is_today { t.accent } else { t.text_muted })
                                            .child(d.format("%b %-d").to_string()),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(4.))
                                    .when(count > 0, |c| {
                                        c.child(
                                            div()
                                                .px(px(5.))
                                                .rounded(px(8.))
                                                .bg(t.element_hover)
                                                .text_xs()
                                                .text_color(t.text_muted)
                                                .child(count.to_string()),
                                        )
                                    })
                                    .child(
                                        ui::icon_button(
                                            SharedString::from(format!("focus-add-{d}")),
                                            "plus",
                                            cx,
                                        )
                                        .size(px(22.))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.open_modal(
                                                Modal::QuickAdd {
                                                    project: inbox,
                                                    section: None,
                                                    parent: None,
                                                },
                                                window,
                                                cx,
                                            );
                                            this.quick_draft.due = Some(Some(d));
                                            cx.notify();
                                        })),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("focus-scroll-{d}")))
                            .flex_1()
                            .overflow_y_scroll()
                            .p(px(8.))
                            .flex()
                            .flex_col()
                            .gap(px(6.))
                            .when(cards.is_empty(), |e| {
                                e.child(
                                    div()
                                        .py(px(16.))
                                        .flex()
                                        .justify_center()
                                        .text_xs()
                                        .text_color(t.text_placeholder)
                                        .child("Drop tasks here"),
                                )
                            })
                            .children(cards),
                    )
                    .drag_over::<DraggedTasks>(move |s, _, _, _| {
                        s.bg(accent.opacity(0.08)).border_color(accent)
                    })
                    .on_drop(cx.listener(move |this, dragged: &DraggedTasks, _, cx| {
                        this.drop_on_date(dragged, d, cx)
                    }))
                    .into_any_element()
            })
            .collect();

        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .gap(px(6.))
            .pb(px(14.))
            .child(self.render_week_strip(cx))
            .child(toolbar)
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .gap(px(10.))
                    .children(backlog_rail)
                    .child(div().flex_1().min_w_0().h_full().flex().gap(px(8.)).children(day_columns)),
            )
            .into_any_element()
    }

    /// Compact neutral task card used in both the Scheduled Backlog rail and
    /// the 4-day focus columns (`Zahra` monochrome surface discipline).
    fn render_scheduled_card(&mut self, item: &Item, show_date: bool, cx: &mut Context<Self>) -> AnyElement {
        let t = theme(cx).clone();
        let id = item.id;
        self.visible_order.push(id);
        let selected = self.detail_item == Some(id) || self.selection.contains(&id);
        let clock = cx.global::<Settings>().clock_format;
        let payload = self.drag_payload(id);
        let project_name = self
            .store
            .project(item.project_id)
            .filter(|p| !p.is_inbox)
            .map(|p| p.name.clone());
        let time_label = item.due_time.map(|tm| format_time(tm, clock));
        let date_label = show_date
            .then(|| item.due.map(friendly_date))
            .flatten();
        let overdue = item.due.is_some_and(|d| d < today()) && !item.checked;
        let checkbox = self.checkbox(item, cx);

        div()
            .id(SharedString::from(format!("sched-card-{id}")))
            .flex()
            .items_start()
            .gap(px(8.))
            .px(px(9.))
            .py(px(8.))
            .rounded(px(8.))
            .bg(if selected {
                t.element_selected
            } else {
                t.elevated
            })
            .border_1()
            .border_color(if selected {
                t.accent.opacity(0.65)
            } else {
                t.border_variant
            })
            .cursor_pointer()
            .hover(|s| s.border_color(t.border))
            .child(div().pt(px(1.)).child(checkbox))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(3.))
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .line_height(px(16.))
                            .child(item.content.clone()),
                    )
                    .when(
                        time_label.is_some() || date_label.is_some() || project_name.is_some(),
                        |d| {
                            d.child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap(px(6.))
                                    .text_xs()
                                    .text_color(if overdue { t.danger } else { t.text_muted })
                                    .when_some(time_label, |m, tm| {
                                        m.child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(3.))
                                                .child(icon("clock", px(10.), t.accent))
                                                .child(tm),
                                        )
                                    })
                                    .when_some(date_label, |m, dt| m.child(dt))
                                    .when_some(project_name, |m, pn| {
                                        m.child(div().text_color(t.text_muted).truncate().child(pn))
                                    }),
                            )
                        },
                    ),
            )
            .on_click(cx.listener(move |this, ev: &gpui::ClickEvent, window, cx| {
                if ev.modifiers().secondary() || ev.modifiers().shift {
                    this.click_item(id, ev.modifiers(), window, cx);
                } else {
                    this.selection.clear();
                    this.open_details(id, window, cx);
                }
            }))
            .on_drag(payload, |dragged: &DraggedTasks, _, _, cx| {
                cx.new(|_| DragPreview(dragged.clone()))
            })
            .into_any_element()
    }

    /// Two-week strip at the top of Scheduled (honours "Start of the Week").
    /// Click any day to move the 4-day focus window; drop tasks on it to reschedule.
    fn render_week_strip(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = theme(cx).clone();
        let start_week = cx.global::<Settings>().start_week;
        let today = today();
        let focus_start = self.scheduled_focus_start.unwrap_or(today);
        let focus_end = focus_start + Days::new(3);
        let offset = match start_week {
            StartOfWeek::Monday => today.weekday().num_days_from_monday(),
            StartOfWeek::Sunday => today.weekday().num_days_from_sunday(),
        };
        let start = today - Days::new(offset as u64);
        div()
            .flex()
            .gap(px(5.))
            .py(px(4.))
            .children((0..14).map(|n| {
                let d = start + Days::new(n);
                let is_today = d == today;
                let in_focus = d >= focus_start && d <= focus_end;
                let past = d < today;
                let count = self.store.open_items().filter(|i| i.due == Some(d)).count();
                let accent = t.accent;
                div()
                    .id(SharedString::from(format!("week-{d}")))
                    .flex_1()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(2.))
                    .py(px(5.))
                    .rounded(px(8.))
                    .cursor_pointer()
                    .border_1()
                    .border_color(if is_today {
                        t.accent
                    } else if in_focus {
                        t.border
                    } else {
                        gpui::transparent_black()
                    })
                    .when(is_today, |e| e.bg(t.element_selected))
                    .when(!is_today && in_focus, |e| e.bg(t.elevated))
                    .when(!in_focus, |e| e.hover(|s| s.bg(t.element_hover)))
                    .when(past && !in_focus, |e| e.opacity(0.5))
                    .child(
                        div()
                            .text_xs()
                            .text_color(t.text_muted)
                            .child(d.format("%a").to_string()),
                    )
                    .child(
                        div()
                            .text_sm()
                            .font_weight(if is_today || in_focus {
                                FontWeight::BOLD
                            } else {
                                FontWeight::NORMAL
                            })
                            .text_color(if is_today { t.accent } else { t.text })
                            .child(d.format("%-d").to_string()),
                    )
                    .child(
                        div()
                            .size(px(4.))
                            .rounded_full()
                            .when(count > 0, |e| e.bg(t.accent)),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.scheduled_focus_start = Some(d);
                        cx.notify();
                    }))
                    .drag_over::<DraggedTasks>(move |s, _, _, _| s.bg(accent.opacity(0.25)))
                    .on_drop(cx.listener(move |this, dragged: &DraggedTasks, _, cx| {
                        this.drop_on_date(dragged, d, cx)
                    }))
            }))
            .into_any_element()
    }

    fn render_labels_list(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let t = theme(cx).clone();
        let labels = self.store.labels.clone();
        labels
            .into_iter()
            .map(|label| {
                let id = label.id;
                let count = self
                    .store
                    .open_items()
                    .filter(|i| i.labels.contains(&id))
                    .count();
                let accent = t.accent;
                div()
                    .id(SharedString::from(format!("label-{id}")))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .h(px(36.))
                    .px(px(8.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(|s| s.bg(t.element_hover))
                    .child(icon("tag", px(16.), item_color(&label.color)))
                    .child(div().flex_1().child(label.name.clone()))
                    .child(
                        div()
                            .text_xs()
                            .text_color(t.text_muted)
                            .child(count.to_string()),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.navigate(View::Label(id), window, cx)
                    }))
                    // Drop tasks on a label to tag them.
                    .drag_over::<DraggedTasks>(move |s, _, _, _| s.bg(accent.opacity(0.2)))
                    .on_drop(cx.listener(move |this, dragged: &DraggedTasks, _, cx| {
                        for tid in &dragged.ids {
                            this.edit_item(*tid, cx, |i| {
                                if !i.labels.contains(&id) {
                                    i.labels.push(id)
                                }
                            });
                        }
                    }))
                    .into_any_element()
            })
            .collect()
    }

    fn render_flat(&mut self, items: Vec<Item>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut out = Vec::new();
        for item in items {
            out.extend(self.render_item_tree(&item, 0, cx));
        }
        out
    }

    fn render_group_header(&self, title: &str, count: usize, cx: &mut Context<Self>) -> AnyElement {
        let t = theme(cx);
        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .mt(px(18.))
            .mb(px(4.))
            .pb(px(6.))
            .border_b_1()
            .border_color(t.border_variant)
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::BOLD)
                    .child(title.to_string()),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(t.text_muted)
                    .child(count.to_string()),
            )
            .into_any_element()
    }

    /// Scheduled day heading; dropping tasks on it moves them to that day.
    fn render_day_header(&self, d: NaiveDate, count: usize, cx: &mut Context<Self>) -> AnyElement {
        let t = theme(cx).clone();
        let accent = t.accent;
        div()
            .id(SharedString::from(format!("day-{d}")))
            .flex()
            .items_center()
            .gap(px(8.))
            .mt(px(18.))
            .mb(px(4.))
            .pb(px(6.))
            .border_b_1()
            .border_color(t.border_variant)
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::BOLD)
                    .child(scheduled_heading(d)),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(t.text_muted)
                    .child(count.to_string()),
            )
            .drag_over::<DraggedTasks>(move |s, _, _, _| {
                s.border_color(accent).bg(accent.opacity(0.1))
            })
            .on_drop(cx.listener(move |this, dragged: &DraggedTasks, _, cx| {
                this.drop_on_date(dragged, d, cx)
            }))
            .into_any_element()
    }

    fn render_section_header(
        &self,
        project: Id,
        id: Id,
        name: &str,
        count: usize,
        collapsed: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = theme(cx).clone();
        let accent = t.accent;
        div()
            .id(SharedString::from(format!("section-{id}")))
            .flex()
            .items_center()
            .gap(px(8.))
            .mt(px(18.))
            .mb(px(4.))
            .pb(px(6.))
            .border_b_1()
            .border_color(t.border_variant)
            .cursor_pointer()
            .child(icon(
                if collapsed {
                    "chevron-right"
                } else {
                    "chevron-down"
                },
                px(14.),
                t.text_muted,
            ))
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::BOLD)
                    .child(name.to_string()),
            )
            .child(
                div()
                    .flex_1()
                    .text_xs()
                    .text_color(t.text_muted)
                    .child(count.to_string()),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                let _ = this.store.toggle_section_collapsed(id);
                cx.notify();
            }))
            .drag_over::<DraggedTasks>(move |s, _, _, _| {
                s.border_color(accent).bg(accent.opacity(0.1))
            })
            .on_drop(cx.listener(move |this, dragged: &DraggedTasks, _, cx| {
                this.drop_move(dragged, project, Some(id), None, cx)
            }))
            .into_any_element()
    }

    fn render_add_tasks(
        &self,
        project: Id,
        section: Option<Id>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = theme(cx).clone();
        let accent = t.accent;
        div()
            .id(SharedString::from(format!("add-{project}-{section:?}")))
            .flex()
            .items_center()
            .gap(px(10.))
            .h(px(28.))
            .px(px(4.))
            .rounded(px(6.))
            .cursor_pointer()
            .text_sm()
            .text_color(t.text_muted)
            .hover(|s| s.text_color(t.accent))
            .child(icon("plus", px(16.), t.accent))
            .child("Add tasks")
            .on_click(cx.listener(move |this, _, window, cx| {
                this.open_modal(
                    Modal::QuickAdd {
                        project,
                        section,
                        parent: None,
                    },
                    window,
                    cx,
                )
            }))
            // Dropping here appends to the end of this list.
            .drag_over::<DraggedTasks>(move |s, _, _, _| s.bg(accent.opacity(0.12)))
            .on_drop(cx.listener(move |this, dragged: &DraggedTasks, _, cx| {
                this.drop_move(dragged, project, section, None, cx)
            }))
            .into_any_element()
    }

    /// A task row plus (if expanded) its editor card and subtasks.
    fn render_item_tree(
        &mut self,
        item: &Item,
        depth: usize,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let settings = cx.global::<Settings>().clone();
        let mut out = Vec::new();
        if self.expanded.contains(&item.id) {
            out.push(self.render_item_card(item, depth, cx));
        } else {
            out.push(self.render_item_row(item, depth, cx));
        }
        let children: Vec<Item> = self
            .store
            .children(item.id)
            .into_iter()
            .filter(|c| {
                !c.checked || settings.always_show_completed_subtasks || self.show_completed
            })
            .cloned()
            .collect();
        for child in children {
            out.extend(self.render_item_tree(&child, depth + 1, cx));
        }
        out
    }

    pub fn checkbox(&self, item: &Item, cx: &mut Context<Self>) -> AnyElement {
        let t = theme(cx).clone();
        let ring = t.priority_color(item.priority);
        let id = item.id;
        let checked = item.checked;
        div()
            .id(SharedString::from(format!("check-{id}")))
            .flex_shrink_0()
            .size(px(18.))
            .rounded_full()
            .border_2()
            .border_color(ring)
            .bg(if checked {
                ring
            } else {
                ring.opacity(if item.priority < 4 { 0.12 } else { 0.0 })
            })
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .hover(|s| s.bg(ring.opacity(0.3)))
            .when(checked, |d| d.child(icon("check", px(12.), t.on_accent)))
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.toggle_checked(id, cx);
            }))
            .into_any_element()
    }

    pub fn due_chip(&self, item: &Item, cx: &mut Context<Self>) -> Option<AnyElement> {
        let due = item.due?;
        let t = theme(cx);
        let clock = cx.global::<Settings>().clock_format;
        let today = today();
        let overdue = due < today
            || (due == today
                && item
                    .due_datetime()
                    .is_some_and(|dt| dt < crate::store::now()));
        let color = if overdue {
            t.danger
        } else if due == today {
            filter_color("today")
        } else {
            t.text_muted
        };
        let text = match item.due_time {
            Some(time) => format!("{} {}", friendly_date(due), format_time(time, clock)),
            None => friendly_date(due),
        };
        let has_reminder = self.store.reminders_of(item.id).iter().any(|r| !r.fired);
        Some(
            div()
                .flex()
                .items_center()
                .gap(px(4.))
                .text_xs()
                .text_color(color)
                .child(icon(
                    if item.due_time.is_some() {
                        "calendar-clock"
                    } else {
                        "calendar"
                    },
                    px(12.),
                    color,
                ))
                .child(text)
                .when(has_reminder, |d| {
                    d.child(icon("alarm-clock", px(11.), color))
                })
                .into_any_element(),
        )
    }

    fn render_item_row(&mut self, item: &Item, depth: usize, cx: &mut Context<Self>) -> AnyElement {
        let t = theme(cx).clone();
        let settings = cx.global::<Settings>().clone();
        let id = item.id;
        self.visible_order.push(id);
        let subtasks = self.store.children(id);
        let sub_total = subtasks.len();
        let sub_done = subtasks.iter().filter(|c| c.checked).count();
        let selected = self.detail_item == Some(id) || self.selection.contains(&id);
        let show_project =
            !matches!(self.view, View::Project(_)) && self.view != View::Filter("inbox".into());
        let project_name = show_project
            .then(|| self.store.project(item.project_id).map(|p| p.name.clone()))
            .flatten();
        let labels: Vec<(String, Hsla)> = item
            .labels
            .iter()
            .filter_map(|l| {
                self.store
                    .label(*l)
                    .map(|l| (l.name.clone(), item_color(&l.color)))
            })
            .collect();
        let strike = item.checked && settings.underline_completed_tasks;
        let payload = self.drag_payload(id);
        let (project, section, is_root) =
            (item.project_id, item.section_id, item.parent_id.is_none());
        let accent = t.accent;
        let due_chip = self.due_chip(item, cx);
        let notarized = self.notarized_mark(id).map(|m| m.look(t.text_muted));

        div()
            .id(SharedString::from(format!("item-{id}")))
            .group("item")
            .flex()
            .items_center()
            .gap(px(10.))
            .pl(px(4. + depth as f32 * 28.))
            .pr(px(6.))
            // Compact list rows, about 30px apart.
            .py(px(3.))
            .rounded(px(6.))
            .border_t_2()
            .border_color(gpui::transparent_black())
            .cursor_pointer()
            .when(selected, |d| d.bg(t.element_selected))
            .when(!selected, |d| d.hover(|s| s.bg(t.element_hover)))
            .child(self.checkbox(item, cx))
            // One line: title, then its chips right next to it.
            // In a narrow window the title truncates and the chips clip.
            .child(
                div()
                    .flex()
                    .items_center()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .gap(px(8.))
                    .child(
                        div()
                            .min_w_0()
                            .flex_shrink()
                            .truncate()
                            .text_sm()
                            .when(item.checked, |d| d.text_color(t.text_muted))
                            .when(strike, |d| d.line_through())
                            .child(item.content.clone()),
                    )
                    // Right after the title, so it's the last chip to clip.
                    .when_some(notarized, |d, (text, color)| {
                        d.child(
                            div()
                                .id(SharedString::from(format!("notarized-{id}")))
                                .flex()
                                .flex_shrink_0()
                                .items_center()
                                .gap(px(3.))
                                .px(px(5.))
                                .rounded(px(4.))
                                .bg(color.opacity(0.14))
                                .text_xs()
                                .text_color(color)
                                .child(icon("stamp", px(11.), color))
                                .child(text),
                        )
                    })
                    .children(self.team_chip(id, cx))
                    .when(!item.description.is_empty(), |d| {
                        d.child(icon("file-text", px(12.), t.text_muted))
                    })
                    .when(item.pinned, |d| {
                        d.child(icon("pin", px(12.), filter_color("pinboard")))
                    })
                    .children(due_chip.map(|c| div().flex_shrink_0().child(c)))
                    .children(labels.into_iter().map(|(name, color)| {
                        div()
                            .flex()
                            .flex_shrink_0()
                            .items_center()
                            .gap(px(3.))
                            .text_xs()
                            .text_color(color)
                            .child(icon("tag", px(11.), color))
                            .child(name)
                    }))
                    .when(sub_total > 0, |d| {
                        d.child(
                            div()
                                .flex()
                                .flex_shrink_0()
                                .items_center()
                                .gap(px(4.))
                                .text_xs()
                                .text_color(t.text_muted)
                                .child(icon("circle-check", px(12.), t.text_muted))
                                .child(format!("{sub_done}/{sub_total}")),
                        )
                    })
                    .when_some(project_name, |d, name| {
                        d.child(div().flex_1()).child(
                            div()
                                .flex_shrink_0()
                                .text_xs()
                                .text_color(t.text_muted)
                                .child(name),
                        )
                    }),
            )
            .on_click(cx.listener(move |this, ev: &gpui::ClickEvent, window, cx| {
                this.click_item(id, ev.modifiers(), window, cx)
            }))
            .on_drag(payload, |dragged: &DraggedTasks, _, _, cx| {
                cx.new(|_| DragPreview(dragged.clone()))
            })
            // Dropping on a root task inserts before it, in its list.
            .when(is_root, |d| {
                d.drag_over::<DraggedTasks>(move |s, _, _, _| s.border_color(accent))
                    .on_drop(cx.listener(move |this, dragged: &DraggedTasks, _, cx| {
                        this.drop_move(dragged, project, section, Some(id), cx)
                    }))
            })
            .into_any_element()
    }

    /// Expanded task: title, description, then a toolbar.
    fn render_item_card(
        &mut self,
        item: &Item,
        depth: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = theme(cx).clone();
        let id = item.id;
        self.visible_order.push(id);
        div()
            .id(SharedString::from(format!("card-{id}")))
            .ml(px(depth as f32 * 28.))
            .my(px(6.))
            .p(px(12.))
            .rounded(px(10.))
            .bg(t.elevated)
            .border_1()
            .border_color(t.border)
            .shadow_md()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(self.checkbox(item, cx))
                    .child(
                        div()
                            .flex_1()
                            .font_weight(FontWeight::BOLD)
                            .child(Input::new(&self.title_input).appearance(false).small()),
                    )
                    .child(
                        ui::icon_button(SharedString::from(format!("pin-{id}")), "pin", cx)
                            .when(item.pinned, |d| d.bg(t.element_selected))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.edit_item(id, cx, |i| i.pinned = !i.pinned)
                            })),
                    )
                    .child(
                        ui::icon_button(
                            SharedString::from(format!("collapse-{id}")),
                            "chevron-up",
                            cx,
                        )
                        .on_click(cx.listener(|this, _, window, cx| this.collapse_all(window, cx))),
                    ),
            )
            .child(
                div().pl(px(22.)).text_sm().text_color(t.text_muted).child(
                    Input::new(&self.description_input)
                        .appearance(false)
                        .small(),
                ),
            )
            .child(self.render_item_toolbar(item, cx))
            .child(
                div()
                    .id(SharedString::from(format!("add-sub-{id}")))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .pl(px(28.))
                    .text_xs()
                    .font_weight(FontWeight::BOLD)
                    .text_color(t.text_muted)
                    .cursor_pointer()
                    .hover(|s| s.text_color(t.accent))
                    .child(icon("plus", px(12.), t.accent))
                    .child("Add Subtasks")
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let Some(item) = this.store.item(id).cloned() else {
                            return;
                        };
                        this.open_modal(
                            Modal::QuickAdd {
                                project: item.project_id,
                                section: item.section_id,
                                parent: Some(id),
                            },
                            window,
                            cx,
                        )
                    })),
            )
            .into_any_element()
    }

    /// Date (calendar picker) · time · reminders · labels · priority · move · more.
    pub fn render_item_toolbar(&mut self, item: &Item, cx: &mut Context<Self>) -> AnyElement {
        let t = theme(cx).clone();
        let clock = cx.global::<Settings>().clock_format;
        let id = item.id;
        let prio_color = t.priority_color(item.priority);
        let today = today();
        let time_label = item
            .due_time
            .map(|tm| format_time(tm, clock))
            .unwrap_or_else(|| "Time".into());
        let reminders = self
            .store
            .reminders_of(id)
            .iter()
            .filter(|r| !r.fired)
            .count();
        let chip = |id: SharedString, icon_name: &'static str, label: String, active: bool| {
            div()
                .id(id)
                .flex()
                .items_center()
                .gap(px(6.))
                .h(px(28.))
                .px(px(8.))
                .rounded(px(6.))
                .cursor_pointer()
                .text_xs()
                .font_weight(FontWeight::BOLD)
                .text_color(if active { t.text } else { t.text_muted })
                .hover(|s| s.bg(t.element_hover))
                .child(icon(icon_name, px(14.), t.text_muted))
                .when(!label.is_empty(), |d| d.child(label))
        };
        div()
            .flex()
            .items_center()
            .gap(px(4.))
            .pl(px(18.))
            .child(
                div().w(px(170.)).child(
                    DatePicker::new(&self.due_picker)
                        .placeholder("Date")
                        .cleanable(true)
                        .appearance(false)
                        .small()
                        .presets(vec![
                            DateRangePreset::single("Today", today),
                            DateRangePreset::single("Tomorrow", today + Days::new(1)),
                            DateRangePreset::single(
                                "Weekend",
                                next_weekday(today - Days::new(1), Weekday::Sat),
                            ),
                            DateRangePreset::single("Next week", next_weekday(today, Weekday::Mon)),
                        ]),
                ),
            )
            .child(
                chip(
                    format!("time-{id}").into(),
                    "clock",
                    time_label,
                    item.due_time.is_some(),
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    let pos = click_point(window);
                    this.open_menu(pos, time_menu(id, clock), cx)
                })),
            )
            .child(
                chip(
                    format!("remind-{id}").into(),
                    "alarm-clock",
                    if reminders > 0 {
                        reminders.to_string()
                    } else {
                        String::new()
                    },
                    reminders > 0,
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    let pos = click_point(window);
                    let items = this.reminder_menu(id, clock);
                    this.open_menu(pos, items, cx)
                })),
            )
            .child(div().flex_1())
            .child(
                ui::icon_button(SharedString::from(format!("labels-{id}")), "tag", cx).on_click(
                    cx.listener(move |this, _, window, cx| {
                        let pos = click_point(window);
                        let items = this.label_menu(id);
                        this.open_menu(pos, items, cx)
                    }),
                ),
            )
            .child(
                div()
                    .id(SharedString::from(format!("prio-{id}")))
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(28.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(|s| s.bg(t.element_hover))
                    .child(icon("flag", px(16.), prio_color))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let pos = click_point(window);
                        let items = priority_menu(id, theme(cx));
                        this.open_menu(pos, items, cx)
                    })),
            )
            .child(
                ui::icon_button(SharedString::from(format!("move-{id}")), "folder", cx).on_click(
                    cx.listener(move |this, _, window, cx| {
                        let pos = click_point(window);
                        let items = this.move_menu(id);
                        this.open_menu(pos, items, cx)
                    }),
                ),
            )
            .child(
                ui::icon_button(
                    SharedString::from(format!("item-more-{id}")),
                    "ellipsis-vertical",
                    cx,
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    let pos = click_point(window);
                    let mut items = vec![
                        MenuItem::entry("Complete", move |this, _, cx| this.toggle_checked(id, cx))
                            .icon("circle-check", None),
                        MenuItem::Separator,
                    ];
                    if let Some(entry) =
                        this.notarize_menu_entry(crate::notary::Target::Task(id), cx)
                    {
                        items.push(entry);
                        items.push(MenuItem::Separator);
                    }
                    items.push(
                        MenuItem::entry("Delete Task", move |this, _, cx| this.delete_item(id, cx))
                            .icon("trash-2", None)
                            .danger(),
                    );
                    this.open_menu(pos, items, cx)
                })),
            )
            .into_any_element()
    }

    pub(crate) fn reminder_menu(&self, id: Id, clock: ClockFormat) -> Vec<MenuItem> {
        let now = crate::store::now();
        let mut items = vec![MenuItem::Header("Reminders".into())];
        for r in self.store.reminders_of(id) {
            let rid = r.id;
            let label = format!(
                "{} {}{}",
                friendly_date(r.remind_at.date()),
                format_time(r.remind_at.time(), clock),
                if r.fired { " (sent)" } else { "" }
            );
            items.push(
                MenuItem::entry(label, move |this, _, cx| {
                    if let Err(err) = this.store.delete_reminder(rid) {
                        this.show_error(err, cx);
                    }
                })
                .icon("x", None),
            );
        }
        if self.store.reminders_of(id).is_empty() {
            items.push(MenuItem::Header("No reminders — pick one below".into()));
        }
        items.push(MenuItem::Separator);
        let add = |label: &str, at: chrono::NaiveDateTime| {
            MenuItem::entry(label.to_string(), move |this, _, cx| {
                match this.store.add_reminder(id, at) {
                    Ok(_) => this.show_message("Reminder set", cx),
                    Err(err) => this.show_error(err, cx),
                }
            })
            .icon("alarm-clock", None)
        };
        if let Some(due) = self.store.item(id).and_then(|i| i.due_datetime())
            && due > now
        {
            items.push(add("At due time", due));
            items.push(add("30 minutes before", due - Duration::minutes(30)));
        }
        let round = |dt: chrono::NaiveDateTime| {
            dt.with_second(0)
                .and_then(|d| d.with_nanosecond(0))
                .unwrap_or(dt)
        };
        items.push(add("In 30 minutes", round(now + Duration::minutes(30))));
        items.push(add("In 1 hour", round(now + Duration::hours(1))));
        items.push(add(
            "Tomorrow 9:00",
            (today() + Days::new(1)).and_hms_opt(9, 0, 0).unwrap_or(now),
        ));
        items
    }

    pub(crate) fn label_menu(&self, id: Id) -> Vec<MenuItem> {
        let current = self
            .store
            .item(id)
            .map(|i| i.labels.clone())
            .unwrap_or_default();
        let mut items = vec![MenuItem::Header("Labels".into())];
        for label in &self.store.labels {
            let lid = label.id;
            items.push(
                MenuItem::entry(label.name.clone(), move |this, _, cx| {
                    this.edit_item(id, cx, |i| {
                        if let Some(ix) = i.labels.iter().position(|l| *l == lid) {
                            i.labels.remove(ix);
                        } else {
                            i.labels.push(lid);
                        }
                    })
                })
                .icon("tag", Some(item_color(&label.color)))
                .checked(current.contains(&lid)),
            );
        }
        if self.store.labels.is_empty() {
            items.push(MenuItem::Header(
                "Type @label in Quick Add to create one".into(),
            ));
        }
        items
    }

    pub(crate) fn move_menu(&self, id: Id) -> Vec<MenuItem> {
        let mut items = vec![MenuItem::Header("Move to".into())];
        for p in self.store.projects.iter().filter(|p| !p.is_archived) {
            let pid = p.id;
            items.push(
                MenuItem::entry(p.name.clone(), move |this, _, cx| {
                    if let Err(err) = this.store.move_item(id, pid, None, None) {
                        this.show_error(err, cx);
                    }
                    cx.notify();
                })
                .icon(
                    if p.is_inbox { "inbox" } else { "folder" },
                    Some(item_color(&p.color)),
                ),
            );
            for s in self.store.sections_of(p.id) {
                let sid = s.id;
                items.push(
                    MenuItem::entry(format!("    {}", s.name), move |this, _, cx| {
                        if let Err(err) = this.store.move_item(id, pid, Some(sid), None) {
                            this.show_error(err, cx);
                        }
                        cx.notify();
                    })
                    .icon("list", None),
                );
            }
        }
        items
    }

    pub fn bulk_label_menu(&self) -> Vec<MenuItem> {
        let mut items = vec![MenuItem::Header("Add or remove label".into())];
        for label in &self.store.labels {
            let lid = label.id;
            let all = self.selection.iter().all(|id| {
                self.store
                    .item(*id)
                    .is_some_and(|i| i.labels.contains(&lid))
            });
            items.push(
                MenuItem::entry(label.name.clone(), move |this, _, cx| {
                    this.bulk_edit(cx, |i| {
                        if all {
                            i.labels.retain(|l| *l != lid);
                        } else if !i.labels.contains(&lid) {
                            i.labels.push(lid);
                        }
                    })
                })
                .icon("tag", Some(item_color(&label.color)))
                .checked(all),
            );
        }
        items
    }

    pub fn bulk_move_menu(&self) -> Vec<MenuItem> {
        let mut items = vec![MenuItem::Header("Move to".into())];
        for p in self.store.projects.iter().filter(|p| !p.is_archived) {
            let pid = p.id;
            items.push(
                MenuItem::entry(p.name.clone(), move |this, _, cx| {
                    let dragged = DraggedTasks {
                        ids: this.selection.clone(),
                        title: SharedString::default(),
                    };
                    this.drop_move(&dragged, pid, None, None, cx);
                })
                .icon(
                    if p.is_inbox { "inbox" } else { "folder" },
                    Some(item_color(&p.color)),
                ),
            );
        }
        items
    }

    /// Right-hand details / project-overview inspector ("Open Tasks in Sidebar View").
    pub fn detail_panel_visible(&self, cx: &gpui::App) -> bool {
        let s = cx.global::<Settings>();
        self.inspector_open
            || s.always_show_details_sidebar
            || (self.detail_item.is_some()
                && (s.open_task_sidebar
                    || self.is_board()
                    // Team tasks show their thread in the panel; Activity opens tasks there.
                    || self.view == View::Activity
                    || self.detail_item.is_some_and(|i| self.team_task_of(i).is_some())))
    }

    /// Show `id` in the details panel (board cards always use the panel).
    pub fn open_details(&mut self, id: Id, window: &mut Window, cx: &mut Context<Self>) {
        self.commit_edit(window, cx);
        self.detail_item = Some(id);
        self.begin_edit(id, window, cx);
        cx.notify();
    }

    pub fn submit_quick_add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Modal::QuickAdd {
            project,
            section,
            parent,
        }) = self.modal.clone()
        else {
            return;
        };
        let settings = cx.global::<Settings>().clone();
        let text = self.quick_input.read(cx).value().to_string();
        let parsed = crate::quick_parse::parse(&text, today(), settings.smart_date_recognition);
        if parsed.content.trim().is_empty() {
            return;
        }
        let draft = self.quick_draft.clone();
        let description = self.quick_description.read(cx).value().to_string();
        let mut target_project = project;
        let mut target_section = section;
        if let Some(name) = &parsed.project
            && let Some(p) = self
                .store
                .projects
                .iter()
                .find(|p| p.name.eq_ignore_ascii_case(name))
        {
            target_project = p.id;
            target_section = None;
        } else if parent.is_none()
            && settings.quick_add_save_last_project
            && let Some(last) = settings.quick_add_last_project
            && self.store.project(last).is_some()
            && matches!(self.view, View::Filter(_))
        {
            target_project = last;
        }
        let mut labels = draft.labels.clone();
        for name in &parsed.labels {
            match self.store.add_label(name) {
                Ok(id) => labels.push(id),
                Err(err) => self.show_error(err, cx),
            }
        }
        // Tasks added from Today default to today.
        let due = draft.due.unwrap_or(parsed.due).or(match &self.view {
            View::Filter(v) if v == "today" => Some(today()),
            View::Filter(v) if v == "tomorrow" => Some(today() + Days::new(1)),
            _ => None,
        });
        let priority = draft
            .priority
            .or(parsed.priority)
            .unwrap_or(settings.default_priority);
        let due_time = draft.due_time.or(parsed.due_time);
        let at_start = settings.new_tasks_position == NewTaskPosition::Start;
        if let View::Label(l) = self.view
            && !labels.contains(&l)
        {
            labels.push(l);
        }
        match self.store.add_item(crate::store::NewItem {
            project_id: target_project,
            section_id: target_section,
            parent_id: parent,
            content: parsed.content.trim(),
            priority,
            due,
            due_time,
            labels: &labels,
            at_start,
        }) {
            Ok(new_id) => {
                // Toolbar extras that `add_item` doesn't take.
                if !description.trim().is_empty() || draft.pinned || draft.deadline.is_some() {
                    self.edit_item(new_id, cx, |i| {
                        i.description = description.clone();
                        i.pinned = draft.pinned;
                        i.deadline = draft.deadline;
                    });
                }
                if let Some(preset) = draft.reminder {
                    let due_at = self.store.item(new_id).and_then(|i| i.due_datetime());
                    match preset.resolve(due_at) {
                        Some(at) => {
                            if let Err(err) = self.store.add_reminder(new_id, at) {
                                self.show_error(err, cx);
                            }
                        }
                        None => self.show_message("Reminder skipped: the task has no due time", cx),
                    }
                }
                self.quick_description
                    .update(cx, |i, cx| i.set_value("", window, cx));
                if !settings.quick_add_keep_properties {
                    self.quick_draft = crate::workspace::QuickDraft::default();
                }
                if settings.quick_add_save_last_project {
                    self.update_settings(window, cx, |s| {
                        s.quick_add_last_project = Some(target_project)
                    });
                }
                if settings.quick_add_create_more {
                    // "Keep adding": clear the input but keep the dialog open.
                    let keep = if settings.quick_add_keep_properties {
                        let mut tokens = Vec::new();
                        if let Some(p) = parsed.priority {
                            tokens.push(format!("p{p}"));
                        }
                        tokens.extend(parsed.labels.iter().map(|l| format!("@{l}")));
                        tokens.join(" ")
                    } else {
                        String::new()
                    };
                    self.quick_input.update(cx, |i, cx| {
                        i.set_value(
                            if keep.is_empty() {
                                String::new()
                            } else {
                                format!(" {keep}")
                            },
                            window,
                            cx,
                        )
                    });
                } else {
                    self.close_modal(window, cx);
                }
            }
            Err(err) => self.show_error(err, cx),
        }
        cx.notify();
    }
}

fn scheduled_heading(d: NaiveDate) -> String {
    let rel = friendly_date(d);
    let full = d.format("%a %b %-d").to_string();
    if rel == full || rel.contains(',') {
        full
    } else {
        format!("{full} · {rel}")
    }
}

pub(crate) fn time_menu(id: Id, clock: ClockFormat) -> Vec<MenuItem> {
    let mut items = vec![MenuItem::Header("Time".into())];
    for (h, m) in [
        (8, 0),
        (9, 0),
        (10, 0),
        (12, 0),
        (14, 0),
        (16, 0),
        (18, 0),
        (20, 0),
        (21, 30),
    ] {
        let t = NaiveTime::from_hms_opt(h, m, 0).expect("valid time");
        items.push(
            MenuItem::entry(format_time(t, clock), move |this, _, cx| {
                this.set_time(id, Some(t), cx)
            })
            .icon("clock", None),
        );
    }
    items.push(MenuItem::Separator);
    items.push(
        MenuItem::entry("No Time", move |this, _, cx| this.set_time(id, None, cx)).icon("x", None),
    );
    items
}

pub(crate) fn priority_menu(id: Id, t: &crate::theme::Theme) -> Vec<MenuItem> {
    (1..=4u8)
        .map(|p| {
            let label = if p == 4 {
                "None".to_string()
            } else {
                format!("Priority {p}")
            };
            MenuItem::entry(label, move |this, _, cx| {
                this.edit_item(id, cx, |i| i.priority = p)
            })
            .icon("flag", Some(t.priority_color(p)))
        })
        .collect()
}

pub fn bulk_priority_menu(t: &crate::theme::Theme) -> Vec<MenuItem> {
    (1..=4u8)
        .map(|p| {
            let label = if p == 4 {
                "None".to_string()
            } else {
                format!("Priority {p}")
            };
            MenuItem::entry(label, move |this, _, cx| {
                this.bulk_edit(cx, |i| i.priority = p)
            })
            .icon("flag", Some(t.priority_color(p)))
        })
        .collect()
}

pub fn bulk_date_menu() -> Vec<MenuItem> {
    let today = today();
    let set = |label: &str, icon_name: &'static str, d: Option<NaiveDate>| {
        MenuItem::entry(label.to_string(), move |this, _, cx| {
            this.bulk_edit(cx, |i| {
                i.due = d;
                if d.is_none() {
                    i.due_time = None;
                }
            })
        })
        .icon(icon_name, None)
    };
    vec![
        set("Today", "star", Some(today)),
        set("Tomorrow", "sun", Some(today + Days::new(1))),
        set(
            "This Weekend",
            "calendar",
            Some(next_weekday(today - Days::new(1), Weekday::Sat)),
        ),
        set(
            "Next Week",
            "calendar-days",
            Some(next_weekday(today, Weekday::Mon)),
        ),
        MenuItem::Separator,
        set("No Date", "x", None),
    ]
}
