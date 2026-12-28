//! The sidebar: filter cards and the
//! "On This Computer" project list, drawn as a Zed side panel.

use gpui::{AnyElement, Context, FontWeight, SharedString, Window, div, prelude::*, px, relative};

use crate::settings::{Settings, view_icon, view_title};
use crate::store::{Id, today};
use crate::theme::{filter_color, item_color};
use crate::ui::{self, icon, theme};
use crate::workspace::{DraggedTasks, Modal, View, Workspace};

impl Workspace {
    pub fn render_sidebar(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let t = theme(cx).clone();
        let settings = cx.global::<Settings>().clone();

        let views: Vec<String> = settings.views_order_visible.clone();
        let filters: AnyElement = if settings.filters_list_view {
            div()
                .flex()
                .flex_col()
                .gap(px(1.))
                .px(px(8.))
                .children(views.iter().map(|v| self.render_filter_row(v, cx)))
                .into_any_element()
        } else {
            // Two-column card grid.
            let mut rows: Vec<AnyElement> = Vec::new();
            for pair in views.chunks(2) {
                let mut row = div().flex().gap(px(8.));
                for v in pair {
                    row = row.child(self.render_filter_card(v, cx));
                }
                if pair.len() == 1 {
                    row = row.child(div().flex_1());
                }
                rows.push(row.into_any_element());
            }
            div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .px(px(12.))
                .children(rows)
                .into_any_element()
        };

        let projects = self.ordered_projects(cx);
        let mut local_rows: Vec<AnyElement> = Vec::new();
        let mut team_rows: Vec<AnyElement> = Vec::new();
        for p in &projects {
            let is_team = self.store.team_of_project(p.id).ok().flatten().is_some();
            let target = if is_team {
                &mut team_rows
            } else {
                &mut local_rows
            };
            target.push(self.render_project_row(p.id, 0, cx));
            if !p.collapsed {
                for sub in self
                    .store
                    .subprojects(p.id)
                    .into_iter()
                    .map(|s| s.id)
                    .collect::<Vec<_>>()
                {
                    target.push(self.render_project_row(sub, 1, cx));
                }
            }
        }

        // Zahra-inspired section header with hover-revealed `+` and `⋮⋮` handles.
        let source_header = div()
            .id("sidebar-local-header")
            .group("local-header")
            .flex()
            .items_center()
            .gap(px(2.))
            .mx(px(12.))
            .mt(px(16.))
            .pb(px(4.))
            .border_b_1()
            .border_color(t.border_variant)
            .child(
                div()
                    .flex_1()
                    .text_sm()
                    .font_weight(FontWeight::BOLD)
                    .text_color(t.text)
                    .child("On This Computer"),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .opacity(0.0)
                    .group_hover("local-header", |s| s.opacity(1.0))
                    .child(
                        div()
                            .id("local-reorder-hint")
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(px(24.))
                            .rounded(px(5.))
                            .cursor_grab()
                            .hover(|s| s.bg(t.element_hover))
                            .tooltip(|w, cx| tooltip("Drag tasks onto projects to organise", w, cx))
                            .child(icon("grip-vertical", px(13.), t.text_muted)),
                    )
                    .child(
                        ui::icon_button("add-project", "plus", cx)
                            .size(px(24.))
                            .tooltip(|w, cx| tooltip("New Project  P", w, cx))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_modal(Modal::NewProject { color: "blue" }, window, cx)
                            })),
                    ),
            );

        let teams_section: Option<AnyElement> = (!team_rows.is_empty()).then(|| {
            let team_header = div()
                .id("sidebar-teams-header")
                .group("teams-header")
                .flex()
                .items_center()
                .gap(px(2.))
                .mx(px(12.))
                .mt(px(14.))
                .pb(px(4.))
                .border_b_1()
                .border_color(t.border_variant)
                .child(
                    div()
                        .flex_1()
                        .text_sm()
                        .font_weight(FontWeight::BOLD)
                        .text_color(t.text)
                        .child("Teams"),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(2.))
                        .opacity(0.0)
                        .group_hover("teams-header", |s| s.opacity(1.0))
                        .child(
                            div()
                                .id("teams-reorder-hint")
                                .flex()
                                .items_center()
                                .justify_center()
                                .size(px(24.))
                                .rounded(px(5.))
                                .cursor_grab()
                                .hover(|s| s.bg(t.element_hover))
                                .tooltip(|w, cx| tooltip("Encrypted team workspaces", w, cx))
                                .child(icon("grip-vertical", px(13.), t.text_muted)),
                        )
                        .child(
                            ui::icon_button("sidebar-teams-prefs", "plus", cx)
                                .size(px(24.))
                                .tooltip(|w, cx| tooltip("Teams Settings", w, cx))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.open_modal(
                                        Modal::Preferences(crate::workspace::PrefPage::Teams),
                                        window,
                                        cx,
                                    )
                                })),
                        ),
                );
            div()
                .flex()
                .flex_col()
                .child(team_header)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(1.))
                        .px(px(8.))
                        .pt(px(6.))
                        .children(team_rows),
                )
                .into_any_element()
        });

        // Flowline-inspired compact active member presence row for Teams.
        let team_members = self.team_sidebar_members();
        let presence_footer: Option<AnyElement> = (!team_members.is_empty()).then(|| {
            let shown = team_members.iter().take(6);
            let extra = team_members.len().saturating_sub(6);
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.))
                .px(px(12.))
                .py(px(8.))
                .border_t_1()
                .border_color(t.border_variant)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(div().size(px(6.)).rounded_full().bg(t.accent))
                        .child(
                            div()
                                .text_xs()
                                .text_color(t.text_muted)
                                .child("Active team"),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .children(shown.enumerate().map(|(ix, (initials, full_name, is_me))| {
                            let tip = if *is_me {
                                format!("{full_name} (You)")
                            } else {
                                full_name.clone()
                            };
                            div()
                                .id(("sidebar-member", ix))
                                .size(px(22.))
                                .rounded_full()
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_xs()
                                .font_weight(FontWeight::BOLD)
                                .bg(if *is_me { t.accent } else { t.elevated })
                                .text_color(if *is_me { t.on_accent } else { t.text })
                                .border_1()
                                .border_color(if *is_me { t.accent } else { t.border })
                                .tooltip(move |w, cx| tooltip(&tip, w, cx))
                                .child(initials.clone())
                        }))
                        .when(extra > 0, |d| {
                            d.child(
                                div()
                                    .text_xs()
                                    .text_color(t.text_muted)
                                    .child(format!("+{extra}")),
                            )
                        }),
                )
                .into_any_element()
        });

        let activity: Option<AnyElement> = self.has_teams().then(|| {
            let selected = self.view == View::Activity;
            let requests: usize = self.teams.join_requests.values().map(Vec::len).sum();
            div()
                .id("sidebar-activity")
                .flex()
                .items_center()
                .gap(px(8.))
                .mx(px(8.))
                .mt(px(10.))
                .h(px(30.))
                .px(px(8.))
                .rounded(px(6.))
                .cursor_pointer()
                .when(selected, |d| d.bg(t.element_selected))
                .hover(|s| s.bg(t.element_hover))
                .child(icon("activity", px(16.), t.text))
                .child(div().flex_1().text_sm().text_color(t.text).child("Activity"))
                .when(requests > 0, |d| {
                    d.child(div().text_xs().text_color(t.accent).child(format!("{requests}")))
                })
                .on_click(cx.listener(|this, _, window, cx| this.navigate(View::Activity, window, cx)))
                .into_any_element()
        });

        div()
            .id("sidebar")
            .flex()
            .flex_col()
            .flex_shrink_0()
            // Floating over a narrow window: leave a strip of content visible.
            .w(px(settings.pane_position).min(window.viewport_size().width - px(56.)))
            .h_full()
            .bg(t.panel)
            .border_r_1()
            .border_color(t.border)
            .child(
                div()
                    .id("sidebar-scroll")
                    .flex_1()
                    .overflow_y_scroll()
                    .pt(px(10.))
                    .pb(px(12.))
                    .child(filters)
                    .children(activity)
                    .child(source_header)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(1.))
                            .px(px(8.))
                            .pt(px(6.))
                            .children(local_rows),
                    )
                    .children(teams_section),
            )
            .children(presence_footer)
    }

    fn render_filter_card(&self, view: &str, cx: &mut Context<Self>) -> AnyElement {
        let t = theme(cx).clone();
        let settings = cx.global::<Settings>();
        let color = filter_color(view);
        let selected = self.view == View::Filter(view.to_string());
        let count = match view {
            "habits" => self.store.habits_short(today(), settings.start_week),
            _ => self.store.view_count(view),
        };
        let view_owned = view.to_string();
        div()
            .id(SharedString::from(format!("filter-{view}")))
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .justify_between()
            .h(px(60.))
            .px(px(10.))
            .py(px(8.))
            .rounded(px(10.))
            .cursor_pointer()
            .bg(color.opacity(if selected { 0.28 } else { 0.14 }))
            .border_1()
            .border_color(if selected {
                color.opacity(0.7)
            } else {
                color.opacity(0.0)
            })
            .hover(|s| s.bg(color.opacity(0.22)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(icon(view_icon(view), px(16.), color))
                    .when(settings.show_tasks_count && count > 0, |d| {
                        d.child(
                            div()
                                .text_xs()
                                .text_color(t.text_muted)
                                .child(count.to_string()),
                        )
                    }),
            )
            .child(
                div()
                    .text_sm()
                    .truncate()
                    .text_color(if t.is_dark {
                        color.blend(gpui::white().opacity(0.35))
                    } else {
                        color
                    })
                    .child(view_title(view)),
            )
            .on_click(cx.listener({
                let view_owned = view_owned.clone();
                move |this, _, window, cx| {
                    this.navigate(View::Filter(view_owned.clone()), window, cx)
                }
            }))
            .when(droppable_view(&view_owned), |d| {
                let accent = theme(cx).accent;
                d.drag_over::<DraggedTasks>(move |s, _, _, _| {
                    s.border_color(accent).bg(accent.opacity(0.25))
                })
                .on_drop(cx.listener(
                    move |this, dragged: &DraggedTasks, _, cx| {
                        this.drop_on_view(dragged, &view_owned, cx)
                    },
                ))
            })
            .into_any_element()
    }

    fn render_filter_row(&self, view: &str, cx: &mut Context<Self>) -> AnyElement {
        let t = theme(cx).clone();
        let settings = cx.global::<Settings>();
        let selected = self.view == View::Filter(view.to_string());
        let count = match view {
            "habits" => self.store.habits_short(today(), settings.start_week),
            _ => self.store.view_count(view),
        };
        let view_owned = view.to_string();
        nav_row(
            SharedString::from(format!("filter-row-{view}")),
            selected,
            &t,
        )
        .child(icon(view_icon(view), px(16.), filter_color(view)))
        .child(div().flex_1().truncate().child(view_title(view)))
        .when(settings.show_tasks_count && count > 0, |d| {
            d.child(
                div()
                    .text_xs()
                    .text_color(t.text_muted)
                    .child(count.to_string()),
            )
        })
        .on_click(cx.listener({
            let view_owned = view_owned.clone();
            move |this, _, window, cx| this.navigate(View::Filter(view_owned.clone()), window, cx)
        }))
        .when(droppable_view(&view_owned), |d| {
            let accent = theme(cx).accent;
            d.drag_over::<DraggedTasks>(move |s, _, _, _| s.bg(accent.opacity(0.25)))
                .on_drop(cx.listener(move |this, dragged: &DraggedTasks, _, cx| {
                    this.drop_on_view(dragged, &view_owned, cx)
                }))
        })
        .into_any_element()
    }

    fn render_project_row(&self, id: Id, depth: usize, cx: &mut Context<Self>) -> AnyElement {
        let t = theme(cx).clone();
        let settings = cx.global::<Settings>();
        let Some(project) = self.store.project(id).cloned() else {
            return div().into_any_element();
        };
        let selected = self.view == View::Project(id);
        let count = self.store.open_count(id);
        let has_children = !self.store.subprojects(id).is_empty();
        nav_row(SharedString::from(format!("project-{id}")), selected, &t)
            .pl(px(8. + depth as f32 * 18.))
            .child(if project.emoji.is_empty() {
                div()
                    .size(px(16.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .size(px(10.))
                            .rounded_full()
                            .bg(item_color(&project.color)),
                    )
                    .into_any_element()
            } else {
                div()
                    .w(px(16.))
                    .text_sm()
                    .child(project.emoji.clone())
                    .into_any_element()
            })
            .child(div().flex_1().truncate().child(project.name.clone()))
            .when(settings.show_tasks_count && count > 0, |d| {
                d.child(
                    div()
                        .text_xs()
                        .text_color(t.text_muted)
                        .child(count.to_string()),
                )
            })
            .when(has_children, |d| {
                d.child(
                    div()
                        .id(SharedString::from(format!("project-chevron-{id}")))
                        .child(icon(
                            if project.collapsed {
                                "chevron-right"
                            } else {
                                "chevron-down"
                            },
                            px(14.),
                            t.text_muted,
                        ))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let _ = this.store.toggle_project_collapsed(id);
                            cx.stop_propagation();
                            cx.notify();
                        })),
                )
            })
            .on_click(
                cx.listener(move |this, _, window, cx| {
                    this.navigate(View::Project(id), window, cx)
                }),
            )
            // Drop tasks on a project to move them there.
            .drag_over::<DraggedTasks>({
                let accent = t.accent;
                move |s, _, _, _| s.bg(accent.opacity(0.25))
            })
            .on_drop(cx.listener(move |this, dragged: &DraggedTasks, _, cx| {
                this.drop_move(dragged, id, None, None, cx)
            }))
            .into_any_element()
    }
}

fn nav_row(id: SharedString, selected: bool, t: &crate::theme::Theme) -> gpui::Stateful<gpui::Div> {
    let hover = t.element_hover;
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(10.))
        .h(px(32.))
        .px(px(8.))
        .rounded(px(6.))
        .cursor_pointer()
        .text_sm()
        .text_color(t.text)
        .when(selected, |d| d.bg(t.element_selected))
        .when(!selected, move |d| d.hover(move |s| s.bg(hover)))
}

pub struct Tooltip(SharedString);

impl Render for Tooltip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme(cx);
        div()
            .px(px(8.))
            .py(px(4.))
            .rounded(px(6.))
            .bg(t.elevated)
            .border_1()
            .border_color(t.border)
            .shadow_md()
            .text_xs()
            .text_color(t.text)
            .line_height(relative(1.2))
            .child(self.0.clone())
    }
}

pub fn tooltip(text: &str, _window: &mut Window, cx: &mut gpui::App) -> gpui::AnyView {
    let text = SharedString::from(text.to_string());
    cx.new(|_| Tooltip(text)).into()
}

/// Filters that accept dropped tasks (and what dropping means there).
fn droppable_view(view: &str) -> bool {
    matches!(
        view,
        "inbox" | "today" | "tomorrow" | "anytime" | "pinboard" | "completed"
    )
}
