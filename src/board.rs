//! Board (kanban) view, laid out like Planify's `Views/Project/Board.vala`:
//! one column per section (plus "No Section" when it has tasks), a header with
//! an accent bar, count and menu, and uniform cards — title (up to two lines),
//! a one-line description cut off with "…", then pills for the date and labels.
//! Cards can be dragged within and across columns.

use chrono::Days;
use gpui::{AnyElement, Context, FontWeight, Hsla, SharedString, Window, div, prelude::*, px};

use crate::content::format_time;
use crate::settings::Settings;
use crate::store::{Id, Item, today};
use crate::theme::{filter_color, item_color};
use crate::ui::{self, MenuItem, icon, theme};
use crate::workspace::{DragPreview, DraggedTasks, Modal, Workspace, click_point};

const COLUMN_WIDTH: f32 = 340.;
/// Every card has the same height; text that doesn't fit is cut off.
const CARD_HEIGHT: f32 = 106.;

/// A small rounded pill (date, label, "+N").
fn pill(text: impl Into<SharedString>, fg: Hsla, bg: Hsla) -> gpui::Div {
    div()
        .flex()
        .flex_shrink_0()
        .items_center()
        .gap(px(4.))
        .h(px(22.))
        .px(px(6.))
        .rounded(px(5.))
        .bg(bg)
        .text_xs()
        .text_color(fg)
        .child(text.into())
}

impl Workspace {
    pub fn render_board(
        &mut self,
        project: Id,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut columns: Vec<(Option<Id>, String)> = Vec::new();
        // Like Planify, "No Section" only appears when it has tasks.
        if !self
            .store
            .root_items(project, None, self.show_completed)
            .is_empty()
        {
            columns.push((None, "No Section".into()));
        }
        columns.extend(
            self.store
                .sections_of(project)
                .into_iter()
                .map(|s| (Some(s.id), s.name.clone())),
        );
        if columns.is_empty() {
            columns.push((None, "No Section".into()));
        }
        let rendered: Vec<AnyElement> = columns
            .into_iter()
            .map(|(section, name)| self.render_board_column(project, section, &name, cx))
            .collect();
        let t = theme(cx).clone();
        div()
            .id("board-scroll")
            .flex_1()
            .min_h_0()
            .overflow_x_scroll()
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap(px(14.))
                    .h_full()
                    .pb(px(80.))
                    .children(rendered)
                    .child(
                        // "Add Section" ghost column.
                        div()
                            .id("board-add-section")
                            .flex_shrink_0()
                            .w(px(220.))
                            .h(px(36.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap(px(6.))
                            .rounded(px(8.))
                            .border_1()
                            .border_dashed()
                            .border_color(t.border)
                            .text_sm()
                            .text_color(t.text_muted)
                            .cursor_pointer()
                            .hover(|s| s.bg(t.element_hover))
                            .child(icon("plus", px(14.), t.text_muted))
                            .child("Add Section")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.open_modal(Modal::NewSection { project }, window, cx)
                            })),
                    ),
            )
            .into_any_element()
    }

    fn render_board_column(
        &mut self,
        project: Id,
        section: Option<Id>,
        name: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = theme(cx).clone();
        let items: Vec<Item> = self
            .store
            .root_items(project, section, self.show_completed)
            .into_iter()
            .cloned()
            .collect();
        let count = items.iter().filter(|i| !i.checked).count();
        let cards: Vec<AnyElement> = items
            .iter()
            .map(|i| self.render_board_card(i, cx))
            .collect();
        let accent = t.accent;
        let bar = self
            .store
            .project(project)
            .map(|p| item_color(&p.color))
            .unwrap_or(t.accent);
        div()
            .id(SharedString::from(format!("column-{section:?}")))
            .flex_shrink_0()
            .w(px(COLUMN_WIDTH))
            .max_h_full()
            .flex()
            .flex_col()
            .gap(px(8.))
            .p(px(4.))
            .rounded(px(10.))
            .child(
                // Header: accent bar · name · count · ⋮
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .h(px(30.))
                    .child(div().w(px(3.)).h(px(16.)).rounded(px(2.)).bg(bar))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_sm()
                            .font_weight(FontWeight::BOLD)
                            .child(name.to_string()),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(t.text_muted)
                            .child(count.to_string()),
                    )
                    .child(div().flex_1())
                    .child(
                        ui::icon_button(
                            SharedString::from(format!("column-menu-{section:?}")),
                            "ellipsis-vertical",
                            cx,
                        )
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                let pos = click_point(window);
                                let mut menu = vec![
                                    MenuItem::entry("Add Task", move |this, window, cx| {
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
                                    .icon("plus", None),
                                    MenuItem::entry("Add Section", move |this, window, cx| {
                                        this.open_modal(Modal::NewSection { project }, window, cx)
                                    })
                                    .icon("list", None),
                                ];
                                menu.push(MenuItem::Separator);
                                menu.push(
                                    MenuItem::entry("List View", |this, _, cx| {
                                        this.toggle_board(cx)
                                    })
                                    .icon("list", None),
                                );
                                this.open_menu(pos, menu, cx);
                            },
                        )),
                    ),
            )
            .child(
                div()
                    .id(SharedString::from(format!("column-scroll-{section:?}")))
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .overflow_y_scroll()
                    .children(cards),
            )
            .child(
                div()
                    .id(SharedString::from(format!("column-add-{section:?}")))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .h(px(32.))
                    .px(px(6.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .text_sm()
                    .text_color(t.text_muted)
                    .hover(|s| s.bg(t.element_hover))
                    .child(icon("plus", px(14.), t.accent))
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
                    })),
            )
            // Dropping anywhere on the column appends to it.
            .drag_over::<DraggedTasks>(move |s, _, _, _| s.bg(accent.opacity(0.08)))
            .on_drop(cx.listener(move |this, dragged: &DraggedTasks, _, cx| {
                this.drop_move(dragged, project, section, None, cx)
            }))
            .into_any_element()
    }

    /// Square, priority-coloured checkbox used on board cards.
    fn board_checkbox(&self, item: &Item, cx: &mut Context<Self>) -> AnyElement {
        let t = theme(cx).clone();
        let ring = t.priority_color(item.priority);
        let (id, checked) = (item.id, item.checked);
        div()
            .id(SharedString::from(format!("board-check-{id}")))
            .flex_shrink_0()
            .size(px(17.))
            .rounded(px(4.))
            .border_2()
            .border_color(ring)
            .when(checked, |d| d.bg(ring))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .hover(|s| s.bg(ring.opacity(0.25)))
            .when(checked, |d| d.child(icon("check", px(11.), t.on_accent)))
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.toggle_checked(id, cx);
            }))
            .into_any_element()
    }

    /// Date pill: "Today, 20:00" (green), "Tomorrow, 14:00", "Nov 22, 18:00",
    /// red when overdue, with an alarm icon if a reminder is pending.
    fn board_date_pill(&self, item: &Item, cx: &mut Context<Self>) -> Option<AnyElement> {
        let due = item.due?;
        let t = theme(cx).clone();
        let clock = cx.global::<Settings>().clock_format;
        let today = today();
        let day = if due == today {
            "Today".to_string()
        } else if due == today + Days::new(1) {
            "Tomorrow".to_string()
        } else if due == today - Days::new(1) {
            "Yesterday".to_string()
        } else {
            due.format("%b %-d").to_string()
        };
        let text = match item.due_time {
            Some(time) => format!("{day}, {}", format_time(time, clock)),
            None => day,
        };
        let overdue = due < today
            || item
                .due_datetime()
                .is_some_and(|dt| dt < crate::store::now());
        let (fg, bg) = if overdue && !item.checked {
            (t.danger, t.danger.opacity(0.12))
        } else if due == today {
            let green = filter_color("today");
            (green, green.opacity(0.14))
        } else {
            (t.text, t.element_hover)
        };
        let reminder = self.store.reminders_of(item.id).iter().any(|r| !r.fired);
        Some(
            pill(text, fg, bg)
                .when(reminder, |d| d.child(icon("alarm-clock", px(11.), fg)))
                .into_any_element(),
        )
    }

    fn render_board_card(&mut self, item: &Item, cx: &mut Context<Self>) -> AnyElement {
        let t = theme(cx).clone();
        let id = item.id;
        self.visible_order.push(id);
        let selected = self.detail_item == Some(id) || self.selection.contains(&id);
        let subtasks = self.store.children(id);
        let (sub_done, sub_total) = (
            subtasks.iter().filter(|c| c.checked).count(),
            subtasks.len(),
        );
        let labels: Vec<(String, Hsla)> = item
            .labels
            .iter()
            .filter_map(|l| {
                self.store
                    .label(*l)
                    .map(|l| (l.name.clone(), item_color(&l.color)))
            })
            .collect();
        let payload = self.drag_payload(id);
        let (project, section) = (item.project_id, item.section_id);
        let accent = t.accent;
        let date = self.board_date_pill(item, cx);
        let checkbox = self.board_checkbox(item, cx);
        // First label as a pill, the rest as "+N" (tinted like the next label).
        let first_label = labels.first().cloned();
        let more = labels.get(1).map(|(_, color)| (labels.len() - 1, *color));

        div()
            .id(SharedString::from(format!("card-{id}")))
            .flex()
            .items_start()
            .gap(px(10.))
            .h(px(CARD_HEIGHT))
            .flex_shrink_0()
            .overflow_hidden()
            .px(px(12.))
            .py(px(10.))
            .rounded(px(8.))
            .bg(if selected {
                t.element_selected
            } else {
                t.elevated
            })
            .border_1()
            .border_color(if selected {
                t.accent.opacity(0.6)
            } else {
                t.border_variant
            })
            .shadow_sm()
            .cursor_pointer()
            .hover(|s| s.border_color(t.border))
            .child(div().pt(px(2.)).child(checkbox))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .justify_between()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .w_full()
                            .min_w_0()
                            .overflow_hidden()
                            .child(
                                div()
                                    .w_full()
                                    .text_sm()
                                    .line_height(px(19.))
                                    .line_clamp(2)
                                    .text_ellipsis()
                                    .when(item.checked, |d| {
                                        d.text_color(t.text_muted).line_through()
                                    })
                                    .child(item.content.clone()),
                            )
                            .when(!item.description.is_empty(), |d| {
                                d.child(
                                    div()
                                        .w_full()
                                        .text_xs()
                                        .line_height(px(16.))
                                        .text_color(t.text_muted)
                                        .line_clamp(1)
                                        .text_ellipsis()
                                        .child(item.description.replace('\n', " ")),
                                )
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_shrink_0()
                            .items_center()
                            .gap(px(6.))
                            .overflow_hidden()
                            .children(date)
                            .when_some(first_label, |d, (name, color)| {
                                d.child(pill(name, color, color.opacity(0.14)))
                            })
                            .when_some(more, |d, (n, color)| {
                                d.child(pill(format!("+{n}"), color, color.opacity(0.14)))
                            })
                            .when(sub_total > 0, |d| {
                                d.child(
                                    pill(
                                        format!("{sub_done}/{sub_total}"),
                                        t.text_muted,
                                        t.element_hover,
                                    )
                                    .child(icon(
                                        "circle-check",
                                        px(11.),
                                        t.text_muted,
                                    )),
                                )
                            })
                            .when(item.pinned, |d| {
                                d.child(icon("pin", px(12.), filter_color("pinboard")))
                            }),
                    ),
            )
            .on_click(cx.listener(move |this, ev: &gpui::ClickEvent, window, cx| {
                // On the board a plain click opens the details panel.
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
            .drag_over::<DraggedTasks>(move |s, _, _, _| s.border_color(accent))
            .on_drop(cx.listener(move |this, dragged: &DraggedTasks, _, cx| {
                cx.stop_propagation();
                this.drop_move(dragged, project, section, Some(id), cx)
            }))
            .into_any_element()
    }
}
