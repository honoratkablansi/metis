//! "Summary & Productivity":
//! daily and weekly goals, streak, a completion chart and a per-project
//! breakdown. Uses gpui-component's `BarChart` and `Progress`.

use chrono::{Datelike, Days};
use gpui::{AnyElement, Context, FontWeight, SharedString, Window, div, prelude::*, px};
use gpui_component::chart::BarChart;
use gpui_component::progress::Progress;

use crate::settings::{Settings, StartOfWeek};
use crate::store::today;
use crate::theme::item_color;
use crate::ui::{self, icon, stepper, theme};
use crate::workspace::Workspace;

impl Workspace {
    pub fn render_productivity(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = theme(cx).clone();
        let s = cx.global::<Settings>().clone();
        let today = today();
        let week_start = today
            - Days::new(match s.start_week {
                StartOfWeek::Monday => today.weekday().num_days_from_monday(),
                StartOfWeek::Sunday => today.weekday().num_days_from_sunday(),
            } as u64);
        let done_today = self.store.completed_between(today, today);
        let done_week = self.store.completed_between(week_start, today);
        let daily_goal = s.daily_task_goal.max(1) as usize;
        let weekly_goal = s.weekly_task_goal.max(1) as usize;
        let streak = self.store.streak(daily_goal, today);
        let range = self.productivity_range;
        let per_day = self.store.completed_per_day(range, today);
        let total_range: usize = per_day.iter().map(|(_, n)| n).sum();
        let best = per_day.iter().map(|(_, n)| *n).max().unwrap_or(0);
        let open = self.store.open_items().count();
        let overdue = self.store.overdue_count();
        // Habits this week (docs/HABITS.md §5.5); their ticks never count above.
        let (habits_met, habits_total) = self.store.habits_on_track(week_start);
        let longest = self
            .store
            .active_habits()
            .map(|h| (self.store.habit_streak(h.id, today, s.start_week), h.id))
            .max_by_key(|(n, _)| *n)
            .filter(|(n, _)| *n > 0);

        let tile = |icon_name: &'static str,
                    title: &'static str,
                    value: String,
                    sub: String,
                    progress: Option<f32>| {
            div()
                .flex_1()
                .flex()
                .flex_col()
                .gap(px(6.))
                .p(px(12.))
                .rounded(px(10.))
                .bg(t.elevated)
                .border_1()
                .border_color(t.border_variant)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .text_xs()
                        .text_color(t.text_muted)
                        .child(icon(icon_name, px(13.), t.accent))
                        .child(title),
                )
                .child(div().text_xl().font_weight(FontWeight::BOLD).child(value))
                .when_some(progress, |d, p| d.child(Progress::new().value(p)))
                .child(div().text_xs().text_color(t.text_muted).child(sub))
        };

        let range_button = |days: u64, label: &'static str, cx: &mut Context<Self>| {
            let active = range == days;
            div()
                .id(SharedString::from(format!("range-{days}")))
                .px(px(10.))
                .py(px(3.))
                .rounded(px(6.))
                .cursor_pointer()
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .when(active, |d| d.bg(t.element_selected).text_color(t.accent))
                .when(!active, |d| {
                    d.text_color(t.text_muted).hover(|s| s.bg(t.element_hover))
                })
                .child(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.productivity_range = days;
                    cx.notify();
                }))
        };

        // Chart data: label per day, highlight today.
        let accent = t.accent;
        let muted_bar = t.accent.opacity(0.45);
        let data: Vec<(String, f64, bool)> = per_day
            .iter()
            .map(|(d, n)| {
                let label = if range <= 7 {
                    d.format("%a").to_string()
                } else {
                    d.format("%-d").to_string()
                };
                (label, *n as f64, *d == today)
            })
            .collect();
        let chart = BarChart::new(data)
            .x(|(label, _, _)| label.clone())
            .y(|(_, n, _)| *n)
            .fill(move |(_, _, is_today)| if *is_today { accent } else { muted_bar })
            .tick_margin(if range > 14 { 3 } else { 1 });

        // Per-project completions this week.
        let mut by_project: Vec<(String, String, usize)> = self
            .store
            .projects
            .iter()
            .map(|p| {
                let n = self
                    .store
                    .items
                    .iter()
                    .filter(|i| {
                        i.project_id == p.id
                            && i.checked
                            && i.completed_date()
                                .is_some_and(|d| d >= week_start && d <= today)
                    })
                    .count();
                (p.name.clone(), p.color.clone(), n)
            })
            .filter(|(_, _, n)| *n > 0)
            .collect();
        by_project.sort_by_key(|a| std::cmp::Reverse(a.2));
        let max_project = by_project.first().map(|p| p.2).unwrap_or(1).max(1);

        let goals = div()
            .flex()
            .gap(px(12.))
            .child(div().flex_1().child(ui::group(
                Some("Goals"),
                vec![
                    ui::pref_row(
                        "goal-daily",
                        "Daily goal",
                        Some("Tasks to complete each day"),
                        stepper(
                            "goal-daily",
                            s.daily_task_goal.to_string(),
                            |this, window, cx| {
                                this.update_settings(window, cx, |s| {
                                    s.daily_task_goal = s.daily_task_goal.saturating_sub(1).max(1)
                                })
                            },
                            |this, window, cx| {
                                this.update_settings(window, cx, |s| {
                                    s.daily_task_goal = (s.daily_task_goal + 1).min(100)
                                })
                            },
                            cx,
                        ),
                        cx,
                    )
                    .into_any_element(),
                    ui::pref_row(
                        "goal-weekly",
                        "Weekly goal",
                        Some("Tasks to complete each week"),
                        stepper(
                            "goal-weekly",
                            s.weekly_task_goal.to_string(),
                            |this, window, cx| {
                                this.update_settings(window, cx, |s| {
                                    s.weekly_task_goal = s.weekly_task_goal.saturating_sub(5).max(1)
                                })
                            },
                            |this, window, cx| {
                                this.update_settings(window, cx, |s| {
                                    s.weekly_task_goal = (s.weekly_task_goal + 5).min(500)
                                })
                            },
                            cx,
                        ),
                        cx,
                    )
                    .into_any_element(),
                ],
                cx,
            )));

        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(
                div()
                    .flex()
                    .gap(px(10.))
                    .child(tile(
                        "target",
                        "Today",
                        format!("{done_today} / {daily_goal}"),
                        if done_today >= daily_goal {
                            "Daily goal reached 🎉".into()
                        } else {
                            format!("{} to go", daily_goal - done_today)
                        },
                        Some((done_today as f32 / daily_goal as f32 * 100.).min(100.)),
                    ))
                    .child(tile(
                        "calendar-days",
                        "This week",
                        format!("{done_week} / {weekly_goal}"),
                        format!("since {}", week_start.format("%a %b %-d")),
                        Some((done_week as f32 / weekly_goal as f32 * 100.).min(100.)),
                    ))
                    .child(tile(
                        "flame",
                        "Streak",
                        format!("{streak} day{}", if streak == 1 { "" } else { "s" }),
                        "days in a row meeting the daily goal".into(),
                        None,
                    ))
                    .child(tile(
                        "list-checks",
                        "Open",
                        open.to_string(),
                        if overdue > 0 {
                            format!("{overdue} overdue")
                        } else {
                            "nothing overdue".into()
                        },
                        None,
                    ))
                    .when(habits_total > 0, |d| {
                        d.child(tile(
                            "history",
                            "Habits",
                            format!("{habits_met} / {habits_total}"),
                            match &longest {
                                Some((n, _)) => format!("on track · top streak {n} wk"),
                                None => "on track this week".into(),
                            },
                            Some(habits_met as f32 / habits_total as f32 * 100.),
                        ))
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .p(px(12.))
                    .rounded(px(10.))
                    .bg(t.elevated)
                    .border_1()
                    .border_color(t.border_variant)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                div()
                                    .flex_1()
                                    .text_sm()
                                    .font_weight(FontWeight::BOLD)
                                    .child("Completed tasks"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(t.text_muted)
                                    .child(format!("{total_range} total · best {best}")),
                            )
                            .child(range_button(7, "7 days", cx))
                            .child(range_button(14, "14 days", cx))
                            .child(range_button(30, "30 days", cx)),
                    )
                    .child(div().h(px(180.)).child(chart)),
            )
            .child(
                div()
                    .flex()
                    .gap(px(12.))
                    .items_start()
                    .child(div().flex_1().child(ui::group(
                        Some("This week by project"),
                        if by_project.is_empty() {
                            vec![
                                ui::pref_row(
                                    "no-project-stats",
                                    "Nothing completed yet this week",
                                    None,
                                    div(),
                                    cx,
                                )
                                .opacity(0.6)
                                .into_any_element(),
                            ]
                        } else {
                            by_project
                                .iter()
                                .enumerate()
                                .map(|(ix, (name, color, n))| {
                                    let c = item_color(color);
                                    div()
                                        .id(("project-stat", ix))
                                        .flex()
                                        .items_center()
                                        .gap(px(10.))
                                        .h(px(36.))
                                        .px(px(12.))
                                        .child(div().size(px(8.)).rounded_full().bg(c))
                                        .child(
                                            div()
                                                .w(px(110.))
                                                .truncate()
                                                .text_sm()
                                                .child(name.clone()),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .h(px(6.))
                                                .rounded_full()
                                                .bg(t.element_hover)
                                                .child(div().h_full().rounded_full().bg(c).w(
                                                    gpui::relative(*n as f32 / max_project as f32),
                                                )),
                                        )
                                        .child(
                                            div()
                                                .w(px(24.))
                                                .text_xs()
                                                .text_color(t.text_muted)
                                                .child(n.to_string()),
                                        )
                                        .into_any_element()
                                })
                                .collect()
                        },
                        cx,
                    )))
                    .child(div().w(px(340.)).flex_shrink_0().child(goals)),
            )
            .into_any_element()
    }
}
