//! Main content area: header bar, the active view, task rows, the inline task
//! editor (Planify's expanding card) and the optional details sidebar.

use chrono::{Datelike, Days, NaiveDate, Weekday};
use gpui::{AnyElement, Context, FontWeight, Hsla, SharedString, Window, div, prelude::*, px};

use crate::settings::{ClockFormat, NewTaskPosition, Settings, StartOfWeek, view_icon, view_title};
use crate::store::{Id, Item, today};
use crate::theme::{filter_color, item_color};
use crate::ui::{self, MenuItem, icon, theme};
use crate::workspace::{Modal, View, Workspace, click_point};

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

fn next_weekday(from: NaiveDate, day: Weekday) -> NaiveDate {
    let delta =
        (7 + day.num_days_from_monday() as i64 - from.weekday().num_days_from_monday() as i64) % 7;
    from + Days::new(if delta == 0 { 7 } else { delta as u64 })
}

impl Workspace {
    fn view_title_and_icon(&self) -> (String, &'static str, Hsla, String) {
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
        }
    }

    pub fn render_content(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let t = theme(cx).clone();
        let (title, icon_name, color, emoji) = self.view_title_and_icon();

        let header = div()
            .flex()
            .items_center()
            .h(px(46.))
            .px(px(8.))
            .gap(px(2.))
            .flex_shrink_0()
            .child(
                ui::icon_button("toggle-sidebar", "panel-left", cx)
                    .tooltip(|w, cx| crate::sidebar::tooltip("Toggle Sidebar  M", w, cx))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.sidebar_open = !this.sidebar_open;
                        cx.notify();
                    })),
            )
            .child(Workspace::drag_region("content-drag"))
            .child(
                ui::icon_button("sort", "arrow-down-wide-narrow", cx).on_click(cx.listener(
                    |this, _, window, cx| {
                        let pos = click_point(window);
                        let show = this.show_completed;
                        this.open_menu(
                            pos,
                            vec![
                                MenuItem::Header("View".into()),
                                MenuItem::entry("Show Completed Tasks", |this, _, cx| {
                                    this.show_completed = !this.show_completed;
                                    cx.notify();
                                })
                                .checked(show),
                            ],
                            cx,
                        );
                    },
                )),
            )
            .child(
                ui::icon_button("more", "ellipsis-vertical", cx).on_click(cx.listener(
                    |this, _, window, cx| {
                        let pos = click_point(window);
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
                        }
                        this.open_menu(pos, items, cx);
                    },
                )),
            )
            .when(!self.detail_panel_visible(cx), |d| {
                d.children(self.window_controls(window, cx))
            });

        let body: Vec<AnyElement> = match self.view.clone() {
            View::Project(id) => self.render_project_body(id, cx),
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
        };

        let empty = body.is_empty();
        let description = match &self.view {
            View::Project(id) => self
                .store
                .project(*id)
                .map(|p| p.description.clone())
                .unwrap_or_default(),
            _ => String::new(),
        };

        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .h_full()
            .relative()
            .child(header)
            .child(
                div()
                    .id("content-scroll")
                    .flex_1()
                    .overflow_y_scroll()
                    .child(
                        div()
                            .mx_auto()
                            .w_full()
                            .max_w(px(840.))
                            .px(px(36.))
                            .pb(px(96.))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(10.))
                                    .pt(px(4.))
                                    .pb(px(6.))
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
                                        div().text_xl().font_weight(FontWeight::BOLD).child(title),
                                    ),
                            )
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
                            .children(body),
                    ),
            )
            .child(
                // Planify's floating "+" button.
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
        match view {
            "inbox" => {
                let inbox = self.store.inbox_id();
                self.render_project_body(inbox, cx)
            }
            "today" => {
                let overdue: Vec<Item> = self
                    .store
                    .items
                    .iter()
                    .filter(open)
                    .filter(|i| i.due.is_some_and(|d| d < today))
                    .cloned()
                    .collect();
                let due_today: Vec<Item> = self
                    .store
                    .items
                    .iter()
                    .filter(open)
                    .filter(|i| i.due == Some(today))
                    .cloned()
                    .collect();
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
                upcoming.sort_by_key(|i| i.due);
                let mut out = vec![self.render_week_strip(cx)];
                let mut current: Option<NaiveDate> = None;
                let mut bucket: Vec<Item> = Vec::new();
                for item in upcoming {
                    if item.due != current && !bucket.is_empty() {
                        let d = current.unwrap();
                        out.push(self.render_group_header(&scheduled_heading(d), bucket.len(), cx));
                        out.extend(self.render_flat(std::mem::take(&mut bucket), cx));
                    }
                    current = item.due;
                    bucket.push(item);
                }
                if let Some(d) = current
                    && !bucket.is_empty()
                {
                    out.push(self.render_group_header(&scheduled_heading(d), bucket.len(), cx));
                    out.extend(self.render_flat(bucket, cx));
                }
                if out.len() == 1 {
                    return Vec::new();
                }
                out
            }
            "labels" => self.render_labels_list(cx),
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
                let items = self
                    .store
                    .items
                    .iter()
                    .filter(open)
                    .filter(|i| i.due == Some(d))
                    .cloned()
                    .collect();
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

    /// Week strip at the top of Scheduled (honours "Start of the Week").
    fn render_week_strip(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = theme(cx).clone();
        let start_week = cx.global::<Settings>().start_week;
        let today = today();
        let offset = match start_week {
            StartOfWeek::Monday => today.weekday().num_days_from_monday(),
            StartOfWeek::Sunday => today.weekday().num_days_from_sunday(),
        };
        let start = today - Days::new(offset as u64);
        div()
            .flex()
            .gap(px(6.))
            .py(px(10.))
            .children((0..7).map(|n| {
                let d = start + Days::new(n);
                let is_today = d == today;
                let count = self.store.open_items().filter(|i| i.due == Some(d)).count();
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(2.))
                    .py(px(6.))
                    .rounded(px(8.))
                    .when(is_today, |d| d.bg(t.element_selected))
                    .child(
                        div()
                            .text_xs()
                            .text_color(t.text_muted)
                            .child(d.format("%a").to_string()),
                    )
                    .child(
                        div()
                            .text_sm()
                            .font_weight(if is_today {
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
                            .when(count > 0, |d| d.bg(t.accent)),
                    )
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

    fn render_section_header(
        &self,
        id: Id,
        name: &str,
        count: usize,
        collapsed: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = theme(cx).clone();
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
            .into_any_element()
    }

    fn render_add_tasks(
        &self,
        project: Id,
        section: Option<Id>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = theme(cx).clone();
        div()
            .id(SharedString::from(format!("add-{project}-{section:?}")))
            .flex()
            .items_center()
            .gap(px(10.))
            .h(px(32.))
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
        let expanded = self.expanded.contains(&item.id);
        if expanded {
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

    fn checkbox(&self, item: &Item, cx: &mut Context<Self>) -> AnyElement {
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

    fn due_chip(&self, due: NaiveDate, cx: &mut Context<Self>) -> AnyElement {
        let t = theme(cx);
        let today = today();
        let color = if due < today {
            t.danger
        } else if due == today {
            filter_color("today")
        } else {
            t.text_muted
        };
        div()
            .flex()
            .items_center()
            .gap(px(4.))
            .text_xs()
            .text_color(color)
            .child(icon("calendar", px(12.), color))
            .child(friendly_date(due))
            .into_any_element()
    }

    fn render_item_row(&mut self, item: &Item, depth: usize, cx: &mut Context<Self>) -> AnyElement {
        let t = theme(cx).clone();
        let settings = cx.global::<Settings>().clone();
        let id = item.id;
        let subtasks = self.store.children(id);
        let sub_total = subtasks.len();
        let sub_done = subtasks.iter().filter(|c| c.checked).count();
        let selected = self.detail_item == Some(id);
        let show_project =
            !matches!(self.view, View::Project(_)) && !(self.view == View::Filter("inbox".into()));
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

        div()
            .id(SharedString::from(format!("item-{id}")))
            .group("item")
            .flex()
            .items_start()
            .gap(px(10.))
            .pl(px(4. + depth as f32 * 28.))
            .pr(px(6.))
            .py(px(7.))
            .rounded(px(6.))
            .cursor_pointer()
            .when(selected, |d| d.bg(t.element_selected))
            .hover(|s| s.bg(t.element_hover))
            .child(div().pt(px(1.)).child(self.checkbox(item, cx)))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(3.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                div()
                                    .truncate()
                                    .text_sm()
                                    .when(item.checked, |d| d.text_color(t.text_muted))
                                    .when(strike, |d| d.line_through())
                                    .child(item.content.clone()),
                            )
                            .when(!item.description.is_empty(), |d| {
                                d.child(icon("file-text", px(12.), t.text_muted))
                            })
                            .when(item.pinned, |d| {
                                d.child(icon("pin", px(12.), filter_color("pinboard")))
                            }),
                    )
                    .when(
                        item.due.is_some()
                            || !labels.is_empty()
                            || sub_total > 0
                            || project_name.is_some(),
                        |d| {
                            d.child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(10.))
                                    .when_some(item.due, |d, due| d.child(self.due_chip(due, cx)))
                                    .when(sub_total > 0, |d| {
                                        d.child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(4.))
                                                .text_xs()
                                                .text_color(t.text_muted)
                                                .child(icon("circle-check", px(12.), t.text_muted))
                                                .child(format!("{sub_done}/{sub_total}")),
                                        )
                                    })
                                    .children(labels.into_iter().map(|(name, color)| {
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(3.))
                                            .text_xs()
                                            .text_color(color)
                                            .child(icon("tag", px(11.), color))
                                            .child(name)
                                    }))
                                    .when_some(project_name, |d, name| {
                                        d.child(
                                            div()
                                                .flex_1()
                                                .flex()
                                                .justify_end()
                                                .text_xs()
                                                .text_color(t.text_muted)
                                                .child(name),
                                        )
                                    }),
                            )
                        },
                    ),
            )
            .on_click(cx.listener(move |this, _, window, cx| this.toggle_expanded(id, window, cx)))
            .into_any_element()
    }

    /// Planify's expanded task: title, description, then a toolbar.
    fn render_item_card(
        &mut self,
        item: &Item,
        depth: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = theme(cx).clone();
        let id = item.id;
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
            .gap(px(8.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(self.checkbox(item, cx))
                    .child(
                        div()
                            .flex_1()
                            .text_sm()
                            .font_weight(FontWeight::BOLD)
                            .child(self.title_input.clone()),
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
                div()
                    .pl(px(28.))
                    .text_sm()
                    .text_color(t.text_muted)
                    .child(self.description_input.clone()),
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

    /// Date · labels · priority · move · delete.
    pub fn render_item_toolbar(&mut self, item: &Item, cx: &mut Context<Self>) -> AnyElement {
        let t = theme(cx).clone();
        let id = item.id;
        let date_label = item.due.map(friendly_date).unwrap_or_else(|| "Date".into());
        let prio_color = t.priority_color(item.priority);
        div()
            .flex()
            .items_center()
            .gap(px(4.))
            .pl(px(24.))
            .child(
                div()
                    .id(SharedString::from(format!("date-{id}")))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .h(px(28.))
                    .px(px(8.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .text_xs()
                    .font_weight(FontWeight::BOLD)
                    .hover(|s| s.bg(t.element_hover))
                    .child(icon("calendar-days", px(14.), t.text_muted))
                    .child(date_label)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let pos = click_point(window);
                        this.open_menu(pos, date_menu(id), cx)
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
                    this.open_menu(
                        pos,
                        vec![
                            MenuItem::entry("Complete", move |this, _, cx| {
                                this.toggle_checked(id, cx)
                            })
                            .icon("circle-check", None),
                            MenuItem::Separator,
                            MenuItem::entry("Delete Task", move |this, _, cx| {
                                this.delete_item(id, cx)
                            })
                            .icon("trash-2", None)
                            .danger(),
                        ],
                        cx,
                    )
                })),
            )
            .into_any_element()
    }

    fn label_menu(&self, id: Id) -> Vec<MenuItem> {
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

    fn move_menu(&self, id: Id) -> Vec<MenuItem> {
        let mut items = vec![MenuItem::Header("Move to".into())];
        for p in self.store.projects.iter().filter(|p| !p.is_archived) {
            let pid = p.id;
            items.push(
                MenuItem::entry(p.name.clone(), move |this, _, cx| {
                    this.edit_item(id, cx, |i| {
                        i.project_id = pid;
                        i.section_id = None;
                    })
                })
                .icon(
                    if p.is_inbox { "inbox" } else { "folder" },
                    Some(item_color(&p.color)),
                ),
            );
        }
        items
    }

    /// Right-hand details panel ("Open Tasks in Sidebar View").
    pub fn detail_panel_visible(&self, cx: &gpui::App) -> bool {
        let s = cx.global::<Settings>();
        self.detail_item.is_some() && (s.open_task_sidebar || s.always_show_details_sidebar)
    }

    pub fn render_detail_panel(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = theme(cx).clone();
        let settings = cx.global::<Settings>().clone();
        let Some(item) = self.detail_item.and_then(|id| self.store.item(id).cloned()) else {
            return div().into_any_element();
        };
        if self.editing != Some(item.id) {
            self.editing = Some(item.id);
            self.title_input
                .update(cx, |i, cx| i.set_text(item.content.clone(), cx));
            self.description_input
                .update(cx, |i, cx| i.set_text(item.description.clone(), cx));
        }
        let project = self
            .store
            .project(item.project_id)
            .map(|p| p.name.clone())
            .unwrap_or_default();
        let added = chrono::NaiveDateTime::parse_from_str(&item.added_at, "%Y-%m-%dT%H:%M:%S")
            .map(|dt| match settings.clock_format {
                ClockFormat::H24 => dt.format("%b %-d, %H:%M").to_string(),
                ClockFormat::H12 => dt.format("%b %-d, %-I:%M %p").to_string(),
            })
            .unwrap_or_default();
        let row = |label: &str, value: AnyElement| {
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .h(px(32.))
                .child(
                    div()
                        .w(px(80.))
                        .text_xs()
                        .text_color(t.text_muted)
                        .child(label.to_string()),
                )
                .child(div().flex_1().text_sm().child(value))
        };
        div()
            .id("detail-panel")
            .flex()
            .flex_col()
            .flex_shrink_0()
            .w(px(380.))
            .h_full()
            .bg(t.panel)
            .border_l_1()
            .border_color(t.border)
            .child(
                div()
                    .flex()
                    .items_center()
                    .h(px(46.))
                    .px(px(12.))
                    .child(
                        div()
                            .flex_1()
                            .text_sm()
                            .font_weight(FontWeight::BOLD)
                            .child("Task Details"),
                    )
                    .when(!settings.always_show_details_sidebar, |d| {
                        d.child(
                            ui::icon_button("detail-close", "x", cx).on_click(cx.listener(
                                |this, _, window, cx| {
                                    this.commit_edit(window, cx);
                                    this.detail_item = None;
                                    this.editing = None;
                                    cx.notify();
                                },
                            )),
                        )
                    })
                    // Planify keeps the window controls at the far right.
                    .children(self.window_controls(window, cx)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .px(px(16.))
                    .py(px(8.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .child(self.checkbox(&item, cx))
                            .child(
                                div()
                                    .flex_1()
                                    .font_weight(FontWeight::BOLD)
                                    .child(self.title_input.clone()),
                            ),
                    )
                    .child(
                        div()
                            .p(px(8.))
                            .rounded(px(6.))
                            .border_1()
                            .border_color(t.border_variant)
                            .bg(t.background)
                            .text_sm()
                            .child(self.description_input.clone()),
                    )
                    .child(row("Project", div().child(project).into_any_element()))
                    .child(row(
                        "Date",
                        div()
                            .child(item.due.map(friendly_date).unwrap_or_else(|| "—".into()))
                            .into_any_element(),
                    ))
                    .child(row(
                        "Priority",
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(icon("flag", px(14.), t.priority_color(item.priority)))
                            .child(if item.priority == 4 {
                                "None".to_string()
                            } else {
                                format!("Priority {}", item.priority)
                            })
                            .into_any_element(),
                    ))
                    .child(row(
                        "Labels",
                        div()
                            .child(
                                item.labels
                                    .iter()
                                    .filter_map(|l| self.store.label(*l).map(|l| l.name.clone()))
                                    .collect::<Vec<_>>()
                                    .join(", "),
                            )
                            .into_any_element(),
                    ))
                    .child(row(
                        "Added",
                        div()
                            .text_color(t.text_muted)
                            .child(added)
                            .into_any_element(),
                    ))
                    .child(self.render_item_toolbar(&item, cx)),
            )
            .into_any_element()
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

fn date_menu(id: Id) -> Vec<MenuItem> {
    let today = today();
    vec![
        MenuItem::entry("Today", move |this, _, cx| {
            this.set_due(id, Some(today), cx)
        })
        .icon("star", Some(filter_color("today"))),
        MenuItem::entry("Tomorrow", move |this, _, cx| {
            this.set_due(id, Some(today + Days::new(1)), cx)
        })
        .icon("sun", Some(filter_color("tomorrow"))),
        MenuItem::entry("This Weekend", move |this, _, cx| {
            this.set_due(
                id,
                Some(next_weekday(today - Days::new(1), Weekday::Sat)),
                cx,
            )
        })
        .icon("calendar", None),
        MenuItem::entry("Next Week", move |this, _, cx| {
            this.set_due(id, Some(next_weekday(today, Weekday::Mon)), cx)
        })
        .icon("calendar-days", Some(filter_color("scheduled"))),
        MenuItem::Separator,
        MenuItem::entry("No Date", move |this, _, cx| this.set_due(id, None, cx)).icon("x", None),
    ]
}

fn priority_menu(id: Id, t: &crate::theme::Theme) -> Vec<MenuItem> {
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

impl Workspace {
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
        let text = self.quick_input.read(cx).text().to_string();
        let parsed = crate::quick_parse::parse(&text, today(), settings.smart_date_recognition);
        if parsed.content.trim().is_empty() {
            return;
        }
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
        let mut labels = Vec::new();
        for name in &parsed.labels {
            match self.store.add_label(name) {
                Ok(id) => labels.push(id),
                Err(err) => self.show_error(err, cx),
            }
        }
        // Tasks added from Today default to today, like Planify.
        let due = parsed.due.or(match &self.view {
            View::Filter(v) if v == "today" => Some(today()),
            View::Filter(v) if v == "tomorrow" => Some(today() + Days::new(1)),
            _ => None,
        });
        let priority = parsed.priority.unwrap_or(settings.default_priority);
        let at_start = settings.new_tasks_position == NewTaskPosition::Start;
        let mut labels_for_view = labels.clone();
        if let View::Label(l) = self.view
            && !labels_for_view.contains(&l)
        {
            labels_for_view.push(l);
        }
        match self.store.add_item(crate::store::NewItem {
            project_id: target_project,
            section_id: target_section,
            parent_id: parent,
            content: parsed.content.trim(),
            priority,
            due,
            labels: &labels_for_view,
            at_start,
        }) {
            Ok(_) => {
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
                        if keep.is_empty() {
                            i.clear(cx)
                        } else {
                            i.set_text(format!(" {keep}"), cx)
                        }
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
