//! "Summary & Productivity":
//! Flowline-inspired dot-matrix telemetry — daily and weekly goals, streak,
//! dot-column completions chart (7 / 14 / 30 days), dot velocity sparkline,
//! and dot-matrix per-project breakdown.

use chrono::{Datelike, Days};
use gpui::{AnyElement, Context, FontWeight, Hsla, SharedString, Window, div, prelude::*, px};

use crate::settings::{Settings, StartOfWeek};
use crate::store::today;
use crate::theme::item_color;
use crate::ui::{self, icon, stepper, theme};
use crate::workspace::Workspace;

/// Crisp circular dot-matrix progress meter (Flowline grammar).
fn dot_meter(ratio: f32, dots: usize, fill: Hsla, empty: Hsla) -> gpui::Div {
    let filled = (ratio.clamp(0.0, 1.0) * dots as f32).round() as usize;
    div()
        .flex()
        .items_center()
        .gap(px(4.))
        .children((0..dots).map(move |ix| {
            div()
                .size(px(6.))
                .rounded_full()
                .bg(if ix < filled { fill } else { empty })
        }))
}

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
        let avg = if per_day.is_empty() {
            0.0
        } else {
            total_range as f32 / per_day.len() as f32
        };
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

        // Flowline KPI card: neutral surface framed by a crisp 3px left accent edge + dot meter.
        let tile = |icon_name: &'static str,
                    title: &'static str,
                    value: String,
                    sub: String,
                    edge: Hsla,
                    progress: Option<f32>| {
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .rounded(px(10.))
                .bg(t.elevated)
                .border_1()
                .border_color(t.border_variant)
                .overflow_hidden()
                .child(div().w(px(3.)).flex_shrink_0().bg(edge))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .p(px(12.))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .text_xs()
                                .text_color(t.text_muted)
                                .child(icon(icon_name, px(13.), edge))
                                .child(title),
                        )
                        .child(div().text_xl().font_weight(FontWeight::BOLD).child(value))
                        .when_some(progress, |d, p| {
                            d.child(dot_meter(p, 10, edge, t.border_variant))
                        })
                        .child(div().text_xs().text_color(t.text_muted).truncate().child(sub)),
                )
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

        // Dot-column chart: vertical stacks of crisp circular dots (7 / 14 / 30 days).
        let max_dots: usize = 8;
        let peak = best.max(1);
        let dot_size = if range > 14 { px(5.) } else { px(7.) };
        let dot_gap = if range > 14 { px(3.) } else { px(4.) };
        let dot_columns = div()
            .flex()
            .items_end()
            .justify_between()
            .gap(if range > 14 { px(2.) } else { px(6.) })
            .h(px(136.))
            .pt(px(8.))
            .children(per_day.iter().enumerate().map(|(ix, (d, n))| {
                let is_today = *d == today;
                let filled = if *n == 0 {
                    0
                } else {
                    ((*n as f32 / peak as f32) * max_dots as f32)
                        .ceil()
                        .clamp(1.0, max_dots as f32) as usize
                };
                let label = if range <= 7 {
                    d.format("%a").to_string()
                } else if range <= 14 || ix % 3 == 0 || is_today {
                    d.format("%-d").to_string()
                } else {
                    String::new()
                };
                let tip = format!(
                    "{} · {} task{}",
                    d.format("%a %b %-d"),
                    n,
                    if *n == 1 { "" } else { "s" }
                );
                div()
                    .id(("dot-col", ix))
                    .flex_1()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_end()
                    .gap(px(6.))
                    .py(px(4.))
                    .rounded(px(6.))
                    .hover(|s| s.bg(t.element_hover.opacity(0.6)))
                    .tooltip(move |w, cx| crate::sidebar::tooltip(&tip, w, cx))
                    .child(
                        div()
                            .flex()
                            .flex_col_reverse()
                            .items_center()
                            .gap(dot_gap)
                            .children((0..max_dots).map(|row| {
                                let lit = row < filled;
                                let color = if !lit {
                                    t.border_variant.opacity(0.55)
                                } else if is_today {
                                    t.accent
                                } else {
                                    let step = 0.45 + 0.55 * (row as f32 / max_dots as f32);
                                    t.text.opacity(step)
                                };
                                div().size(dot_size).rounded_full().bg(color)
                            })),
                    )
                    .child(
                        div()
                            .h(px(14.))
                            .text_xs()
                            .font_weight(if is_today {
                                FontWeight::BOLD
                            } else {
                                FontWeight::NORMAL
                            })
                            .text_color(if is_today { t.accent } else { t.text_muted })
                            .child(label),
                    )
            }));

        // Dot velocity sparkline: one active dot per day placed at relative velocity height.
        let spark_rows: usize = 5;
        let spark_dot = if range > 14 { px(5.) } else { px(6.) };
        let velocity_sparkline = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(if range > 14 { px(2.) } else { px(5.) })
            .py(px(6.))
            .children(per_day.iter().enumerate().map(|(ix, (d, n))| {
                let is_today = *d == today;
                let level = if *n == 0 {
                    0
                } else {
                    ((*n as f32 / peak as f32) * (spark_rows - 1) as f32).round() as usize
                };
                let tip = format!("{}: {} completed", d.format("%b %-d"), n);
                div()
                    .id(("spark-col", ix))
                    .flex_1()
                    .flex()
                    .flex_col_reverse()
                    .items_center()
                    .gap(px(4.))
                    .tooltip(move |w, cx| crate::sidebar::tooltip(&tip, w, cx))
                    .children((0..spark_rows).map(|r| {
                        let is_point = r == level;
                        let below = r < level;
                        let bg = if is_point {
                            if is_today {
                                t.accent
                            } else if *n > 0 {
                                t.text
                            } else {
                                t.text_muted.opacity(0.45)
                            }
                        } else if below {
                            t.text_muted.opacity(0.22)
                        } else {
                            t.border_variant.opacity(0.35)
                        };
                        div().size(spark_dot).rounded_full().bg(bg)
                    }))
            }));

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
            .gap(px(14.))
            // Flowline KPI row
            .child(
                div()
                    .flex()
                    .gap(px(10.))
                    .child(tile(
                        "target",
                        "Today",
                        format!("{done_today} / {daily_goal}"),
                        if done_today >= daily_goal {
                            "Daily goal reached".into()
                        } else {
                            format!("{} to go", daily_goal - done_today)
                        },
                        t.accent,
                        Some((done_today as f32 / daily_goal as f32).min(1.0)),
                    ))
                    .child(tile(
                        "calendar-days",
                        "This week",
                        format!("{done_week} / {weekly_goal}"),
                        format!("since {}", week_start.format("%a %b %-d")),
                        t.text,
                        Some((done_week as f32 / weekly_goal as f32).min(1.0)),
                    ))
                    .child(tile(
                        "flame",
                        "Streak",
                        format!("{streak} day{}", if streak == 1 { "" } else { "s" }),
                        "meeting daily goal".into(),
                        t.text_muted,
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
                        if overdue > 0 { t.danger } else { t.text_muted },
                        None,
                    ))
                    .when(habits_total > 0, |d| {
                        d.child(tile(
                            "history",
                            "Habits",
                            format!("{habits_met} / {habits_total}"),
                            match &longest {
                                Some((n, _)) => format!("top streak {n} wk"),
                                None => "on track this week".into(),
                            },
                            t.accent,
                            Some(habits_met as f32 / habits_total as f32),
                        ))
                    }),
            )
            // Dot-column completions + Dot sparkline velocity
            .child(
                div()
                    .flex()
                    .gap(px(12.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .rounded(px(10.))
                            .bg(t.elevated)
                            .border_1()
                            .border_color(t.border_variant)
                            .overflow_hidden()
                            .child(div().w(px(3.)).flex_shrink_0().bg(t.accent))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap(px(8.))
                                    .p(px(12.))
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
                                                    .child(format!(
                                                        "{total_range} total · best {best}"
                                                    )),
                                            )
                                            .child(range_button(7, "7d", cx))
                                            .child(range_button(14, "14d", cx))
                                            .child(range_button(30, "30d", cx)),
                                    )
                                    .child(dot_columns),
                            ),
                    )
                    .child(
                        div()
                            .w(px(240.))
                            .flex_shrink_0()
                            .flex()
                            .rounded(px(10.))
                            .bg(t.elevated)
                            .border_1()
                            .border_color(t.border_variant)
                            .overflow_hidden()
                            .child(div().w(px(3.)).flex_shrink_0().bg(t.text_muted))
                            .child(
                                div()
                                    .flex_1()
                                    .flex()
                                    .flex_col()
                                    .justify_between()
                                    .gap(px(8.))
                                    .p(px(12.))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(px(2.))
                                            .child(
                                                div()
                                                    .text_sm()
                                                    .font_weight(FontWeight::BOLD)
                                                    .child("Velocity"),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(t.text_muted)
                                                    .child(format!("{avg:.1} tasks / day avg")),
                                            ),
                                    )
                                    .child(velocity_sparkline)
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(t.text_muted)
                                            .child(format!("Last {range} days cadence")),
                                    ),
                            ),
                    ),
            )
            // Dot-matrix project breakdown + goals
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
                                                .w(px(120.))
                                                .truncate()
                                                .text_sm()
                                                .child(name.clone()),
                                        )
                                        .child(
                                            div().flex_1().child(dot_meter(
                                                *n as f32 / max_project as f32,
                                                16,
                                                c,
                                                t.border_variant,
                                            )),
                                        )
                                        .child(
                                            div()
                                                .w(px(24.))
                                                .flex()
                                                .justify_end()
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
