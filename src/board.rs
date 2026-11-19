//! Board (kanban) view for projects: one column per section, plus a leading
//! column for tasks without a section — Planify's `Views/Project/Board.vala`.
//! Cards can be dragged within and across columns.

use gpui::{AnyElement, Context, FontWeight, SharedString, Window, div, prelude::*, px};

use crate::store::{Id, Item};
use crate::theme::item_color;
use crate::ui::{icon, theme};
use crate::workspace::{DragPreview, DraggedTasks, Modal, Workspace};

const COLUMN_WIDTH: f32 = 290.;

impl Workspace {
    pub fn render_board(
        &mut self,
        project: Id,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut columns: Vec<(Option<Id>, String)> = vec![(None, "No Section".into())];
        columns.extend(
            self.store
                .sections_of(project)
                .into_iter()
                .map(|s| (Some(s.id), s.name.clone())),
        );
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
                    .gap(px(12.))
                    .h_full()
                    .pb(px(80.))
                    .children(rendered)
                    .child(
                        // "Add Section" ghost column.
                        div()
                            .id("board-add-section")
                            .flex_shrink_0()
                            .w(px(COLUMN_WIDTH))
                            .h(px(40.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap(px(6.))
                            .rounded(px(10.))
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
        div()
            .id(SharedString::from(format!("column-{section:?}")))
            .flex_shrink_0()
            .w(px(COLUMN_WIDTH))
            .max_h_full()
            .flex()
            .flex_col()
            .gap(px(6.))
            .p(px(8.))
            .rounded(px(10.))
            .bg(t.panel)
            .border_1()
            .border_color(t.border_variant)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(4.))
                    .h(px(28.))
                    .child(
                        div()
                            .flex_1()
                            .text_sm()
                            .font_weight(FontWeight::BOLD)
                            .truncate()
                            .child(name.to_string()),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(t.text_muted)
                            .child(count.to_string()),
                    ),
            )
            .child(
                div()
                    .id(SharedString::from(format!("column-scroll-{section:?}")))
                    .flex()
                    .flex_col()
                    .gap(px(6.))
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
                    .hover(|s| s.bg(t.element_hover).text_color(t.accent))
                    .child(icon("plus", px(14.), t.accent))
                    .child("Add task")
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
            .drag_over::<DraggedTasks>(move |s, _, _, _| {
                s.border_color(accent).bg(accent.opacity(0.08))
            })
            .on_drop(cx.listener(move |this, dragged: &DraggedTasks, _, cx| {
                this.drop_move(dragged, project, section, None, cx)
            }))
            .into_any_element()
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
        let labels: Vec<_> = item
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
        let due_chip = self.due_chip(item, cx);
        let checkbox = self.checkbox(item, cx);
        div()
            .id(SharedString::from(format!("card-{id}")))
            .flex()
            .items_start()
            .gap(px(8.))
            .p(px(10.))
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
            .border_t_2()
            .cursor_pointer()
            .hover(|s| s.border_color(t.border))
            .child(div().pt(px(1.)).child(checkbox))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(4.))
                    .child(
                        div()
                            .text_sm()
                            .when(item.checked, |d| d.text_color(t.text_muted).line_through())
                            .child(item.content.clone()),
                    )
                    .when(!item.description.is_empty(), |d| {
                        d.child(
                            div()
                                .text_xs()
                                .text_color(t.text_muted)
                                .line_clamp(2)
                                .child(item.description.clone()),
                        )
                    })
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(8.))
                            .children(due_chip)
                            .when(sub_total > 0, |d| {
                                d.child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(3.))
                                        .text_xs()
                                        .text_color(t.text_muted)
                                        .child(icon("circle-check", px(11.), t.text_muted))
                                        .child(format!("{sub_done}/{sub_total}")),
                                )
                            })
                            .children(labels.into_iter().map(|(n, c)| {
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(3.))
                                    .text_xs()
                                    .text_color(c)
                                    .child(icon("tag", px(10.), c))
                                    .child(n)
                            }))
                            .when(item.pinned, |d| {
                                d.child(icon(
                                    "pin",
                                    px(11.),
                                    crate::theme::filter_color("pinboard"),
                                ))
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
